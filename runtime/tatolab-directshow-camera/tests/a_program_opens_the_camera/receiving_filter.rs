// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The smallest filter that takes a camera's pictures, as a calling app's own does.

use std::mem::ManuallyDrop;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormat, CameraFormatAtARate, PixelLayout, VIDEO_INFO_HEADER_BYTES,
};
use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
use windows::Win32::Media::DirectShow::{
    ALLOCATOR_PROPERTIES, FILTER_INFO, FILTER_STATE, IBaseFilter, IBaseFilter_Impl,
    IEnumMediaTypes, IEnumPins, IEnumPins_Impl, IFilterGraph, IMediaFilter_Impl, IMediaSample,
    IMemAllocator, IMemInputPin, IMemInputPin_Impl, IPin, IPin_Impl, PIN_DIRECTION, PIN_INFO,
    PINDIR_INPUT, State_Paused, State_Running, State_Stopped, VFW_E_NO_ALLOCATOR,
    VFW_E_NOT_CONNECTED, VFW_E_NOT_FOUND,
};
use windows::Win32::Media::IReferenceClock;
use windows::Win32::Media::MediaFoundation::AM_MEDIA_TYPE;
use windows::Win32::System::Com::IPersist_Impl;
use windows::core::{
    BOOL, ComObject, GUID, HRESULT, Interface, OutRef, PCWSTR, PWSTR, Ref, Result, implement,
};

#[derive(Debug, Clone)]
pub(crate) struct ReceivedPicture {
    pub(crate) format: CameraFormatAtARate,
    pub(crate) bytes: Vec<u8>,
    /// In the graph's time, or `None` for a picture stamped with none.
    pub(crate) starts_at: Option<i64>,
}

#[derive(Default)]
struct WhatCame {
    format: Mutex<Option<CameraFormatAtARate>>,
    pictures: Mutex<Vec<ReceivedPicture>>,
    a_picture_came: Condvar,
}

pub(crate) struct ReceivingFilter {
    pub(crate) filter: IBaseFilter,
    pub(crate) pin: IPin,
    what_came: Arc<WhatCame>,
}

impl ReceivingFilter {
    pub(crate) fn new() -> Self {
        Self::whose_allocator_is(None)
    }

    pub(crate) fn whose_allocator_is(allocator: Option<IMemAllocator>) -> Self {
        let what_came = Arc::new(WhatCame::default());
        let pin = ComObject::new(ReceivingPin {
            filter: Mutex::new(std::ptr::null_mut()),
            connected_to: Mutex::new(None),
            what_came: Arc::clone(&what_came),
            allocator,
        });
        let pin_interface: IPin = pin.to_interface();
        let filter: IBaseFilter = Receiver {
            pin: pin_interface.clone(),
            state: Mutex::new(State_Stopped),
            graph: Mutex::new(std::ptr::null_mut()),
            clock: Mutex::new(None),
        }
        .into();
        *pin.filter.lock().unwrap() = filter.as_raw();
        Self {
            filter,
            pin: pin_interface,
            what_came,
        }
    }

    pub(crate) fn wait_for_a_picture(
        &self,
        at_most: Duration,
        looks_right: impl Fn(&ReceivedPicture) -> bool,
    ) -> Option<ReceivedPicture> {
        let give_up_at = Instant::now() + at_most;
        let mut pictures = self.what_came.pictures.lock().unwrap();
        loop {
            if let Some(found) = pictures.drain(..).find(|picture| looks_right(picture)) {
                return Some(found);
            }
            let left = give_up_at.checked_duration_since(Instant::now())?;
            pictures = self
                .what_came
                .a_picture_came
                .wait_timeout(pictures, left)
                .unwrap()
                .0;
        }
    }

    pub(crate) fn forget_what_came(&self) {
        self.what_came.pictures.lock().unwrap().clear();
    }
}

#[implement(IBaseFilter)]
struct Receiver {
    pin: IPin,
    state: Mutex<FILTER_STATE>,
    graph: Mutex<*mut std::ffi::c_void>,
    clock: Mutex<Option<IReferenceClock>>,
}

impl Receiver {
    fn become_(&self, state: FILTER_STATE) -> Result<()> {
        *self.state.lock().unwrap() = state;
        Ok(())
    }
}

impl IPersist_Impl for Receiver_Impl {
    fn GetClassID(&self) -> Result<GUID> {
        Ok(GUID::from_u128(0x5d4f_1c00))
    }
}

impl IMediaFilter_Impl for Receiver_Impl {
    fn Stop(&self) -> Result<()> {
        self.become_(State_Stopped)
    }
    fn Pause(&self) -> Result<()> {
        self.become_(State_Paused)
    }
    fn Run(&self, _: i64) -> Result<()> {
        self.become_(State_Running)
    }
    fn GetState(&self, _: u32) -> Result<FILTER_STATE> {
        Ok(*self.state.lock().unwrap())
    }
    fn SetSyncSource(&self, clock: Ref<'_, IReferenceClock>) -> Result<()> {
        *self.clock.lock().unwrap() = clock.cloned();
        Ok(())
    }
    fn GetSyncSource(&self) -> Result<IReferenceClock> {
        self.clock
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| E_POINTER.into())
    }
}

impl IBaseFilter_Impl for Receiver_Impl {
    fn EnumPins(&self) -> Result<IEnumPins> {
        Ok(OnePin {
            pin: self.pin.clone(),
            given: Mutex::new(false),
        }
        .into())
    }
    fn FindPin(&self, _: &PCWSTR) -> Result<IPin> {
        Err(VFW_E_NOT_FOUND.into())
    }
    fn QueryFilterInfo(&self, info: *mut FILTER_INFO) -> Result<()> {
        let graph = self.graph.lock().unwrap();
        let graph = unsafe { IFilterGraph::from_raw_borrowed(&graph) }.cloned();
        unsafe {
            info.write(FILTER_INFO {
                pGraph: ManuallyDrop::new(graph),
                ..Default::default()
            })
        };
        Ok(())
    }
    fn JoinFilterGraph(&self, graph: Ref<'_, IFilterGraph>, _: &PCWSTR) -> Result<()> {
        *self.graph.lock().unwrap() = graph
            .as_ref()
            .map_or(std::ptr::null_mut(), Interface::as_raw);
        Ok(())
    }
    fn QueryVendorInfo(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IEnumPins)]
struct OnePin {
    pin: IPin,
    given: Mutex<bool>,
}

impl IEnumPins_Impl for OnePin_Impl {
    fn Next(&self, asked: u32, pins: *mut Option<IPin>, given_count: *mut u32) -> HRESULT {
        let mut given = self.given.lock().unwrap();
        let gives_it = asked > 0 && !*given;
        if gives_it {
            unsafe { pins.write(Some(self.pin.clone())) };
            *given = true;
        }
        if let Some(given_count) = unsafe { given_count.as_mut() } {
            *given_count = u32::from(gives_it);
        }
        if gives_it && asked == 1 {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Skip(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Reset(&self) -> Result<()> {
        *self.given.lock().unwrap() = false;
        Ok(())
    }
    fn Clone(&self) -> Result<IEnumPins> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IPin, IMemInputPin)]
struct ReceivingPin {
    filter: Mutex<*mut std::ffi::c_void>,
    connected_to: Mutex<Option<IPin>>,
    what_came: Arc<WhatCame>,
    allocator: Option<IMemAllocator>,
}

impl IPin_Impl for ReceivingPin_Impl {
    fn Connect(&self, _: Ref<'_, IPin>, _: *const AM_MEDIA_TYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ReceiveConnection(
        &self,
        camera_pin: Ref<'_, IPin>,
        media_type: *const AM_MEDIA_TYPE,
    ) -> Result<()> {
        let camera_pin = camera_pin.ok()?;
        // A receiver's own checks call the camera's pin back as it is being connected.
        let mut info = PIN_INFO::default();
        let header: [u8; VIDEO_INFO_HEADER_BYTES] = unsafe {
            camera_pin.QueryPinInfo(&mut info)?;
            assert!(camera_pin.ConnectedTo().is_err());
            (*media_type)
                .pbFormat
                .cast::<[u8; VIDEO_INFO_HEADER_BYTES]>()
                .read()
        };
        drop(ManuallyDrop::into_inner(info.pFilter));
        let word = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let format = CameraFormat {
            pixel_layout: PixelLayout::of_four_character_code(word(64)).unwrap(),
            width: word(52),
            height: word(56),
        };
        *self.what_came.format.lock().unwrap() =
            CameraFormatAtARate::of_video_info_header(&header, &[format]);
        *self.connected_to.lock().unwrap() = Some(camera_pin.clone());
        Ok(())
    }
    fn Disconnect(&self) -> Result<()> {
        let ended = self.connected_to.lock().unwrap().take();
        drop(ended);
        Ok(())
    }
    fn ConnectedTo(&self) -> Result<IPin> {
        self.connected_to
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| VFW_E_NOT_CONNECTED.into())
    }
    fn ConnectionMediaType(&self, _: *mut AM_MEDIA_TYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn QueryPinInfo(&self, info: *mut PIN_INFO) -> Result<()> {
        let filter = self.filter.lock().unwrap();
        let filter = unsafe { IBaseFilter::from_raw_borrowed(&filter) }.cloned();
        unsafe {
            info.write(PIN_INFO {
                pFilter: ManuallyDrop::new(filter),
                dir: PINDIR_INPUT,
                ..Default::default()
            })
        };
        Ok(())
    }
    fn QueryDirection(&self) -> Result<PIN_DIRECTION> {
        Ok(PINDIR_INPUT)
    }
    fn QueryId(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn QueryAccept(&self, _: *const AM_MEDIA_TYPE) -> HRESULT {
        S_OK
    }
    fn EnumMediaTypes(&self) -> Result<IEnumMediaTypes> {
        Err(E_NOTIMPL.into())
    }
    fn QueryInternalConnections(&self, _: OutRef<'_, IPin>, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EndOfStream(&self) -> Result<()> {
        Ok(())
    }
    fn BeginFlush(&self) -> Result<()> {
        Ok(())
    }
    fn EndFlush(&self) -> Result<()> {
        Ok(())
    }
    fn NewSegment(&self, _: i64, _: i64, _: f64) -> Result<()> {
        Ok(())
    }
}

impl IMemInputPin_Impl for ReceivingPin_Impl {
    fn GetAllocator(&self) -> Result<IMemAllocator> {
        self.allocator
            .clone()
            .ok_or_else(|| VFW_E_NO_ALLOCATOR.into())
    }
    fn NotifyAllocator(&self, _: Ref<'_, IMemAllocator>, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn GetAllocatorRequirements(&self) -> Result<ALLOCATOR_PROPERTIES> {
        Err(E_NOTIMPL.into())
    }
    fn Receive(&self, sample: Ref<'_, IMediaSample>) -> Result<()> {
        let sample = sample.ok()?;
        let (mut from, mut until) = (0, 0);
        let picture = unsafe {
            ReceivedPicture {
                format: self.what_came.format.lock().unwrap().unwrap(),
                bytes: std::slice::from_raw_parts(
                    sample.GetPointer()?,
                    sample.GetActualDataLength() as usize,
                )
                .to_vec(),
                starts_at: sample.GetTime(&mut from, &mut until).ok().map(|()| from),
            }
        };
        self.what_came.pictures.lock().unwrap().push(picture);
        self.what_came.a_picture_came.notify_all();
        Ok(())
    }
    fn ReceiveMultiple(&self, _: *const Option<IMediaSample>, _: i32) -> Result<i32> {
        Err(E_NOTIMPL.into())
    }
    fn ReceiveCanBlock(&self) -> Result<()> {
        Ok(())
    }
}
