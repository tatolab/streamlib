// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The camera as DirectShow's filter: its state, its one pin, and the graph it is in.

use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::{E_NOTIMPL, E_POINTER};
use windows::Win32::Media::DirectShow::{
    AM_FILTER_MISC_FLAGS_IS_SOURCE, FILTER_INFO, FILTER_STATE, IAMFilterMiscFlags,
    IAMFilterMiscFlags_Impl, IBaseFilter, IBaseFilter_Impl, IEnumPins, IFilterGraph,
    IMediaFilter_Impl, IPin, State_Paused, State_Running, State_Stopped, VFW_E_NO_CLOCK,
    VFW_E_NOT_FOUND,
};
use windows::Win32::Media::IReferenceClock;
use windows::Win32::System::Com::IPersist_Impl;
use windows::core::{GUID, IUnknownImpl, Interface, PCWSTR, PWSTR, Ref, Result, implement};

use crate::camera_pin::{CameraPin, capture_pin_name};
use crate::camera_state::CameraState;
use crate::com_boundary::{KeepsTheDllLoaded, locked, stopping_panics};
use crate::dll_entry_points::CAMERA_CLASS;
use crate::enumerators::PinWalk;
use crate::picture_stream::PictureStream;

#[implement(IBaseFilter, IAMFilterMiscFlags)]
pub(crate) struct CameraFilter {
    state: Arc<Mutex<CameraState>>,
    capture_pin: OnceLock<IPin>,
    /// Held through a whole change of state, so two at once neither start two streams on the one
    /// allocator nor have one stopped as the other counts on it. Never taken with `state` held.
    changes_of_state_take_turns: Mutex<()>,
    _keeps_the_dll_loaded: KeepsTheDllLoaded,
}

impl CameraFilter {
    pub(crate) fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(CameraState::of_a_camera_just_opened())),
            capture_pin: OnceLock::new(),
            changes_of_state_take_turns: Mutex::new(()),
            _keeps_the_dll_loaded: KeepsTheDllLoaded::new(),
        }
    }

    /// Have pictures handed on if the camera is stopped and connected.
    fn have_pictures_handed_on(&self) -> Result<()> {
        let connection = {
            let state = locked(&self.state);
            if state.picture_stream.is_some() {
                return Ok(());
            }
            state.connection.clone()
        };
        if let Some(connection) = connection {
            let picture_stream = PictureStream::start(connection)?;
            // Let go of with the lock given back, as dropping a stream waits for its thread.
            let replaced = locked(&self.state).picture_stream.replace(picture_stream);
            drop(replaced);
        }
        Ok(())
    }

    /// Stop the pictures; the lock is let go before the thread is waited for, which may be in a
    /// call of the receiver's that asks the pin something.
    fn have_no_more_pictures_handed_on(&self) {
        let picture_stream = locked(&self.state).picture_stream.take();
        if let Some(picture_stream) = picture_stream {
            picture_stream.stop();
        }
    }
}

impl Drop for CameraFilter {
    fn drop(&mut self) {
        let _ = stopping_panics(|| {
            self.have_no_more_pictures_handed_on();
            Ok(())
        });
    }
}

impl CameraFilter_Impl {
    fn capture_pin(&self) -> Result<IPin> {
        if let Some(pin) = self.capture_pin.get() {
            return Ok(pin.clone());
        }
        let this_filter: IBaseFilter = self.to_interface();
        let pin: IPin = CameraPin::of(this_filter.downgrade()?, Arc::clone(&self.state)).into();
        Ok(self.capture_pin.get_or_init(|| pin).clone())
    }
}

impl IPersist_Impl for CameraFilter_Impl {
    fn GetClassID(&self) -> Result<GUID> {
        Ok(CAMERA_CLASS)
    }
}

impl IMediaFilter_Impl for CameraFilter_Impl {
    fn Stop(&self) -> Result<()> {
        stopping_panics(|| {
            let _turn = locked(&self.changes_of_state_take_turns);
            self.have_no_more_pictures_handed_on();
            locked(&self.state).filter_state = State_Stopped;
            Ok(())
        })
    }

    fn Pause(&self) -> Result<()> {
        stopping_panics(|| {
            let _turn = locked(&self.changes_of_state_take_turns);
            self.have_pictures_handed_on()?;
            let mut state = locked(&self.state);
            let earlier_stream_time = state.picture_stream.as_ref().map(PictureStream::pause);
            state.filter_state = State_Paused;
            drop(state);
            drop(earlier_stream_time);
            Ok(())
        })
    }

    fn Run(&self, started_at: i64) -> Result<()> {
        stopping_panics(|| {
            let _turn = locked(&self.changes_of_state_take_turns);
            self.have_pictures_handed_on()?;
            let mut state = locked(&self.state);
            let earlier_stream_time = state.picture_stream.as_ref().map(|picture_stream| {
                picture_stream.run(state.reference_clock.clone(), started_at)
            });
            state.filter_state = State_Running;
            drop(state);
            drop(earlier_stream_time);
            Ok(())
        })
    }

    fn GetState(&self, _milliseconds_to_wait: u32) -> Result<FILTER_STATE> {
        stopping_panics(|| Ok(locked(&self.state).filter_state))
    }

    fn SetSyncSource(&self, reference_clock: Ref<'_, IReferenceClock>) -> Result<()> {
        stopping_panics(|| {
            let earlier_clock = std::mem::replace(
                &mut locked(&self.state).reference_clock,
                reference_clock.cloned(),
            );
            drop(earlier_clock);
            Ok(())
        })
    }

    fn GetSyncSource(&self) -> Result<IReferenceClock> {
        stopping_panics(|| {
            locked(&self.state)
                .reference_clock
                .clone()
                .ok_or_else(|| VFW_E_NO_CLOCK.into())
        })
    }
}

impl IBaseFilter_Impl for CameraFilter_Impl {
    fn EnumPins(&self) -> Result<IEnumPins> {
        stopping_panics(|| Ok(PinWalk::over(self.capture_pin()?).into()))
    }

    fn FindPin(&self, id: &PCWSTR) -> Result<IPin> {
        stopping_panics(|| {
            // SAFETY: DirectShow hands a null-terminated name, or null.
            if id.is_null() || unsafe { id.as_wide() } != capture_pin_name() {
                return Err(VFW_E_NOT_FOUND.into());
            }
            self.capture_pin()
        })
    }

    fn QueryFilterInfo(&self, info: *mut FILTER_INFO) -> Result<()> {
        stopping_panics(|| {
            if info.is_null() {
                return Err(E_POINTER.into());
            }
            let state = locked(&self.state);
            let mut described = FILTER_INFO {
                pGraph: ManuallyDrop::new(state.graph()),
                ..Default::default()
            };
            copy_leaving_a_nul_at_the_end(&state.name_in_the_graph, &mut described.achName);
            // SAFETY: DirectShow hands a slot for the description, which takes the reference to
            // the graph over.
            unsafe { info.write(described) };
            Ok(())
        })
    }

    fn JoinFilterGraph(&self, graph: Ref<'_, IFilterGraph>, name: &PCWSTR) -> Result<()> {
        stopping_panics(|| {
            let mut state = locked(&self.state);
            state.join_the_graph(graph.as_ref());
            state.name_in_the_graph = if name.is_null() {
                Vec::new()
            } else {
                // SAFETY: DirectShow hands a null-terminated name.
                unsafe { name.as_wide() }.to_vec()
            };
            Ok(())
        })
    }

    fn QueryVendorInfo(&self) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
}

impl IAMFilterMiscFlags_Impl for CameraFilter_Impl {
    fn GetMiscFlags(&self) -> u32 {
        AM_FILTER_MISC_FLAGS_IS_SOURCE.0 as u32
    }
}

/// Copy as much of `text` into `field`, zeroed, as leaves its last place a nul.
pub(crate) fn copy_leaving_a_nul_at_the_end(text: &[u16], field: &mut [u16]) {
    let places = field.len().saturating_sub(1);
    for (place, unit) in field[..places].iter_mut().zip(text) {
        *place = *unit;
    }
}
