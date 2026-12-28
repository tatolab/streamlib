// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pin pictures leave the camera by, where a program picks a format and connects.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex};

use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormatAtARate, LONGEST_PICTURE_INTERVAL, SHORTEST_PICTURE_INTERVAL,
};
use windows::Win32::Foundation::{
    E_INVALIDARG, E_NOTIMPL, E_POINTER, E_UNEXPECTED, S_FALSE, S_OK, SIZE,
};
use windows::Win32::Media::DirectShow::{
    ALLOCATOR_PROPERTIES, AMPROPERTY_PIN_CATEGORY, E_PROP_ID_UNSUPPORTED, E_PROP_SET_UNSUPPORTED,
    IAMStreamConfig, IAMStreamConfig_Impl, IBaseFilter, IEnumMediaTypes, IMemAllocator,
    IMemInputPin, IPin, IPin_Impl, PIN_DIRECTION, PIN_INFO, PINDIR_OUTPUT, State_Stopped,
    VFW_E_ALREADY_CONNECTED, VFW_E_BUFFER_OVERFLOW, VFW_E_INVALIDMEDIATYPE,
    VFW_E_NO_ACCEPTABLE_TYPES, VFW_E_NOT_CONNECTED, VFW_E_NOT_STOPPED, VIDEO_STREAM_CONFIG_CAPS,
};
use windows::Win32::Media::KernelStreaming::{IKsPropertySet, IKsPropertySet_Impl};
use windows::Win32::Media::MediaFoundation::{
    AM_MEDIA_TYPE, AMPROPSETID_Pin, CLSID_MemoryAllocator, FORMAT_VideoInfo, PIN_CATEGORY_CAPTURE,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemAlloc};
use windows::core::{
    GUID, HRESULT, IUnknownImpl, Interface, OutRef, PWSTR, Ref, Result, Weak, implement,
};

use crate::camera_filter::copy_leaving_a_nul_at_the_end;
use crate::camera_state::{CameraState, ConnectionToTheReceivingPin};
use crate::com_boundary::{KeepsTheDllLoaded, locked, stopping_panics};
use crate::enumerators::MediaTypeWalk;
use crate::media_type::{
    allocated_media_type_to_give_away, format_named_in_full, leaves_open,
    lending_the_media_type_of, media_type_to_give_away,
};

/// The pin's name and its identifier alike.
pub(crate) const CAPTURE_PIN_NAME: &[u16] = &[
    b'C' as u16,
    b'a' as u16,
    b'p' as u16,
    b't' as u16,
    b'u' as u16,
    b'r' as u16,
    b'e' as u16,
];

/// `KSPROPERTY_SUPPORT_GET`.
const PROPERTY_CAN_BE_READ: u32 = 1;

/// How many pictures may be with the receiver at once, where it asks for no number.
const PICTURE_BUFFERS: i32 = 4;

#[implement(IPin, IAMStreamConfig, IKsPropertySet)]
pub(crate) struct CameraPin {
    /// The filter holds the pin, so the pin holds the filter weakly.
    filter: Weak<IBaseFilter>,
    state: Arc<Mutex<CameraState>>,
    _keeps_the_dll_loaded: KeepsTheDllLoaded,
}

impl CameraPin {
    pub(crate) fn of(filter: Weak<IBaseFilter>, state: Arc<Mutex<CameraState>>) -> Self {
        Self {
            filter,
            state,
            _keeps_the_dll_loaded: KeepsTheDllLoaded::new(),
        }
    }

    /// Refuse a change of connection while pictures are being handed on.
    fn refuse_unless_stopped(&self) -> Result<()> {
        if locked(&self.state).filter_state == State_Stopped {
            Ok(())
        } else {
            Err(VFW_E_NOT_STOPPED.into())
        }
    }

    /// The formats to try on a receiving pin when a program names `media_type`: the one it names in
    /// full, or each of the preferred ones it leaves open.
    ///
    /// # Safety
    ///
    /// `media_type` is null or points at a media type whose format block is `cbFormat` bytes.
    unsafe fn formats_to_try(&self, media_type: *const AM_MEDIA_TYPE) -> Vec<CameraFormatAtARate> {
        let state = locked(&self.state);
        // SAFETY: the caller's contract, here and below.
        if let Some(named) = unsafe { format_named_in_full(media_type, &state.formats_offered) } {
            return vec![named];
        }
        let mut formats = state.formats_to_connect_with();
        formats.retain(|&format| unsafe { leaves_open(media_type, format) });
        formats
    }
}

/// Agree with the receiving pin on what pictures are passed in: its own allocator, or DirectShow's.
fn agree_on_an_allocator(
    picture_input: &IMemInputPin,
    format: CameraFormatAtARate,
) -> Result<IMemAllocator> {
    // SAFETY: both pins live for the calls, and every structure is a live local.
    unsafe {
        let asked_for = picture_input.GetAllocatorRequirements().unwrap_or_default();
        let wanted = ALLOCATOR_PROPERTIES {
            cBuffers: asked_for.cBuffers.clamp(PICTURE_BUFFERS, 32),
            cbBuffer: format.format.picture_bytes() as i32,
            cbAlign: asked_for.cbAlign.max(1),
            cbPrefix: asked_for.cbPrefix.max(0),
        };
        let allocator = picture_input
            .GetAllocator()
            .or_else(|_| CoCreateInstance(&CLSID_MemoryAllocator, None, CLSCTX_INPROC_SERVER))?;
        let agreed = allocator.SetProperties(&wanted)?;
        if agreed.cbBuffer < wanted.cbBuffer || agreed.cBuffers < 1 {
            return Err(VFW_E_BUFFER_OVERFLOW.into());
        }
        picture_input.NotifyAllocator(&allocator, false)?;
        Ok(allocator)
    }
}

impl IPin_Impl for CameraPin_Impl {
    fn Connect(
        &self,
        receiving_pin: Ref<'_, IPin>,
        media_type: *const AM_MEDIA_TYPE,
    ) -> Result<()> {
        stopping_panics(|| {
            let receiving_pin = receiving_pin.ok()?;
            self.refuse_unless_stopped()?;
            if locked(&self.state).connection.is_some() {
                return Err(VFW_E_ALREADY_CONNECTED.into());
            }
            let this_pin: IPin = self.to_interface();
            let picture_input: IMemInputPin = receiving_pin.cast()?;
            // SAFETY: DirectShow hands a media type, or null.
            for format in unsafe { self.formats_to_try(media_type) } {
                let accepted = lending_the_media_type_of(format, |media_type| {
                    // SAFETY: the media type lives for the call.
                    unsafe { receiving_pin.ReceiveConnection(&this_pin, media_type) }
                });
                if accepted.is_err() {
                    continue;
                }
                let picture_allocator = match agree_on_an_allocator(&picture_input, format) {
                    Ok(allocator) => allocator,
                    Err(refusal) => {
                        // SAFETY: undoes the connection just made.
                        let _ = unsafe { receiving_pin.Disconnect() };
                        return Err(refusal);
                    }
                };
                locked(&self.state).connection = Some(ConnectionToTheReceivingPin {
                    receiving_pin: receiving_pin.clone(),
                    picture_input,
                    picture_allocator,
                    format,
                });
                return Ok(());
            }
            Err(VFW_E_NO_ACCEPTABLE_TYPES.into())
        })
    }

    fn ReceiveConnection(&self, _: Ref<'_, IPin>, _: *const AM_MEDIA_TYPE) -> Result<()> {
        // Only a receiving pin takes a connection.
        Err(E_UNEXPECTED.into())
    }

    fn Disconnect(&self) -> Result<()> {
        stopping_panics(|| {
            self.refuse_unless_stopped()?;
            // The other pins are let go of with the lock already given back.
            let ended = locked(&self.state).connection.take();
            match ended {
                Some(_) => Ok(()),
                None => Err(S_FALSE.into()),
            }
        })
    }

    fn ConnectedTo(&self) -> Result<IPin> {
        locked(&self.state)
            .connection
            .as_ref()
            .map(|connection| connection.receiving_pin.clone())
            .ok_or_else(|| VFW_E_NOT_CONNECTED.into())
    }

    fn ConnectionMediaType(&self, media_type: *mut AM_MEDIA_TYPE) -> Result<()> {
        stopping_panics(|| {
            if media_type.is_null() {
                return Err(E_POINTER.into());
            }
            let format = locked(&self.state)
                .connection
                .as_ref()
                .map(|connection| connection.format);
            // SAFETY: DirectShow hands a slot for a media type, whose format block it frees.
            unsafe {
                match format {
                    Some(format) => {
                        media_type.write(media_type_to_give_away(format)?);
                        Ok(())
                    }
                    None => {
                        media_type.write(AM_MEDIA_TYPE::default());
                        Err(VFW_E_NOT_CONNECTED.into())
                    }
                }
            }
        })
    }

    fn QueryPinInfo(&self, info: *mut PIN_INFO) -> Result<()> {
        stopping_panics(|| {
            if info.is_null() {
                return Err(E_POINTER.into());
            }
            let mut described = PIN_INFO {
                pFilter: ManuallyDrop::new(self.filter.upgrade()),
                dir: PINDIR_OUTPUT,
                ..Default::default()
            };
            copy_leaving_a_nul_at_the_end(CAPTURE_PIN_NAME, &mut described.achName);
            // SAFETY: DirectShow hands a slot for the description, which takes the reference to
            // the filter over.
            unsafe { info.write(described) };
            Ok(())
        })
    }

    fn QueryDirection(&self) -> Result<PIN_DIRECTION> {
        Ok(PINDIR_OUTPUT)
    }

    fn QueryId(&self) -> Result<PWSTR> {
        let units = CAPTURE_PIN_NAME.len();
        // SAFETY: the allocation holds the name and its nul, checked before they are written; the
        // caller frees it.
        unsafe {
            let id = CoTaskMemAlloc((units + 1) * size_of::<u16>()).cast::<u16>();
            if id.is_null() {
                return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
            }
            id.copy_from_nonoverlapping(CAPTURE_PIN_NAME.as_ptr(), units);
            id.add(units).write(0);
            Ok(PWSTR(id))
        }
    }

    fn QueryAccept(&self, media_type: *const AM_MEDIA_TYPE) -> HRESULT {
        let accepted = stopping_panics(|| {
            let state = locked(&self.state);
            // SAFETY: DirectShow hands a media type.
            let named = unsafe { format_named_in_full(media_type, &state.formats_offered) };
            // A connected receiver may not change the format under way.
            Ok(match (&state.connection, named) {
                (Some(connection), Some(named)) => named.format == connection.format.format,
                (None, Some(_)) => true,
                (_, None) => false,
            })
        });
        if accepted.unwrap_or(false) {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn EnumMediaTypes(&self) -> Result<IEnumMediaTypes> {
        stopping_panics(|| {
            let formats = locked(&self.state).formats_to_connect_with();
            Ok(MediaTypeWalk::over(formats).into())
        })
    }

    fn QueryInternalConnections(&self, _: OutRef<'_, IPin>, _: *mut u32) -> Result<()> {
        // Every output pin is then taken to depend on every input pin, of which there is none.
        Err(E_NOTIMPL.into())
    }

    fn EndOfStream(&self) -> Result<()> {
        // Only a receiving pin is told of a stream's end or its flushing.
        Err(E_UNEXPECTED.into())
    }

    fn BeginFlush(&self) -> Result<()> {
        Err(E_UNEXPECTED.into())
    }

    fn EndFlush(&self) -> Result<()> {
        Err(E_UNEXPECTED.into())
    }

    fn NewSegment(&self, _: i64, _: i64, _: f64) -> Result<()> {
        Ok(())
    }
}

impl IAMStreamConfig_Impl for CameraPin_Impl {
    fn SetFormat(&self, media_type: *const AM_MEDIA_TYPE) -> Result<()> {
        stopping_panics(|| {
            let (receiving_pin, graph) = {
                let mut state = locked(&self.state);
                // SAFETY: the program hands a media type.
                let asked_for = unsafe { format_named_in_full(media_type, &state.formats_offered) }
                    .ok_or(VFW_E_INVALIDMEDIATYPE)?;
                match &state.connection {
                    Some(connection) if connection.format == asked_for => return Ok(()),
                    Some(_) if state.filter_state != State_Stopped => {
                        return Err(VFW_E_NOT_STOPPED.into());
                    }
                    Some(connection) => {
                        let receiving_pin = connection.receiving_pin.clone();
                        (receiving_pin, state.graph().ok_or(E_UNEXPECTED)?)
                    }
                    None => {
                        state.format_asked_for = Some(asked_for);
                        return Ok(());
                    }
                }
            };
            // SAFETY: both filters are in the graph, and the media type is the program's.
            unsafe {
                if receiving_pin.QueryAccept(media_type) != S_OK {
                    return Err(VFW_E_INVALIDMEDIATYPE.into());
                }
                let mut state = locked(&self.state);
                state.format_asked_for = format_named_in_full(media_type, &state.formats_offered);
                drop(state);
                let this_pin: IPin = self.to_interface();
                graph.Reconnect(&this_pin)
            }
        })
    }

    fn GetFormat(&self) -> Result<*mut AM_MEDIA_TYPE> {
        stopping_panics(|| {
            let format = locked(&self.state).current_format();
            allocated_media_type_to_give_away(format.ok_or(E_UNEXPECTED)?)
        })
    }

    fn GetNumberOfCapabilities(&self, count: *mut i32, capability_bytes: *mut i32) -> Result<()> {
        stopping_panics(|| {
            if count.is_null() || capability_bytes.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: the program hands two slots.
            unsafe {
                *count = locked(&self.state).formats_offered.len() as i32;
                *capability_bytes = size_of::<VIDEO_STREAM_CONFIG_CAPS>() as i32;
            }
            Ok(())
        })
    }

    fn GetStreamCaps(
        &self,
        index: i32,
        media_type: *mut *mut AM_MEDIA_TYPE,
        capability: *mut u8,
    ) -> Result<()> {
        stopping_panics(|| {
            if media_type.is_null() || capability.is_null() {
                return Err(E_POINTER.into());
            }
            let index = usize::try_from(index).map_err(|_| E_INVALIDARG)?;
            let offered = locked(&self.state).formats_offered.get(index).copied();
            let Some(format) = offered else {
                return Err(S_FALSE.into());
            };
            let at = |picture_interval| CameraFormatAtARate {
                format,
                picture_interval,
            };
            let size = SIZE {
                cx: format.width as i32,
                cy: format.height as i32,
            };
            let described = VIDEO_STREAM_CONFIG_CAPS {
                guid: FORMAT_VideoInfo,
                InputSize: size,
                MinCroppingSize: size,
                MaxCroppingSize: size,
                CropGranularityX: size.cx,
                CropGranularityY: size.cy,
                MinOutputSize: size,
                MaxOutputSize: size,
                MinFrameInterval: SHORTEST_PICTURE_INTERVAL,
                MaxFrameInterval: LONGEST_PICTURE_INTERVAL,
                MinBitsPerSecond: at(LONGEST_PICTURE_INTERVAL).bits_per_second() as i32,
                MaxBitsPerSecond: i32::try_from(at(SHORTEST_PICTURE_INTERVAL).bits_per_second())
                    .unwrap_or(i32::MAX),
                ..Default::default()
            };
            let given = allocated_media_type_to_give_away(at(
                streamlib_windows_virtual_camera_contract::camera_format::DEFAULT_PICTURE_INTERVAL,
            ))?;
            // SAFETY: the program hands a slot for the media type, which it frees, and a buffer as
            // long as `GetNumberOfCapabilities` said, of any alignment.
            unsafe {
                *media_type = given;
                capability
                    .cast::<VIDEO_STREAM_CONFIG_CAPS>()
                    .write_unaligned(described);
            }
            Ok(())
        })
    }
}

/// Refuse every property but the pin's category, which is how a program finds the capture pin.
///
/// # Safety
///
/// `property_set` is null or points at a `GUID`.
unsafe fn refuse_all_but_the_pin_category(property_set: *const GUID, property: u32) -> Result<()> {
    // SAFETY: the caller's contract.
    if unsafe { property_set.as_ref() } != Some(&AMPROPSETID_Pin) {
        Err(E_PROP_SET_UNSUPPORTED.into())
    } else if property != AMPROPERTY_PIN_CATEGORY.0 as u32 {
        Err(E_PROP_ID_UNSUPPORTED.into())
    } else {
        Ok(())
    }
}

impl IKsPropertySet_Impl for CameraPin_Impl {
    fn Set(
        &self,
        _: *const GUID,
        _: u32,
        _: *const c_void,
        _: u32,
        _: *const c_void,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Get(
        &self,
        property_set: *const GUID,
        property: u32,
        _: *const c_void,
        _: u32,
        value: *mut c_void,
        value_bytes: u32,
        bytes_returned: *mut u32,
    ) -> Result<()> {
        stopping_panics(|| {
            // SAFETY: the program hands an identifier, a buffer as long as it says or null, and a
            // slot for the length or null.
            unsafe {
                refuse_all_but_the_pin_category(property_set, property)?;
                if value.is_null() && bytes_returned.is_null() {
                    return Err(E_POINTER.into());
                }
                if let Some(bytes_returned) = bytes_returned.as_mut() {
                    *bytes_returned = size_of::<GUID>() as u32;
                }
                if value.is_null() {
                    return Ok(());
                }
                if (value_bytes as usize) < size_of::<GUID>() {
                    return Err(E_UNEXPECTED.into());
                }
                value.cast::<GUID>().write_unaligned(PIN_CATEGORY_CAPTURE);
            }
            Ok(())
        })
    }

    fn QuerySupported(&self, property_set: *const GUID, property: u32) -> Result<u32> {
        stopping_panics(|| {
            // SAFETY: the program hands an identifier.
            unsafe { refuse_all_but_the_pin_category(property_set, property)? };
            Ok(PROPERTY_CAN_BE_READ)
        })
    }
}
