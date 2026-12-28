// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The lists DirectShow walks: the filter's one pin, and the formats a pin takes.

use std::sync::atomic::{AtomicUsize, Ordering};

use streamlib_windows_virtual_camera_contract::camera_format::CameraFormatAtARate;
use windows::Win32::Foundation::{E_POINTER, S_FALSE, S_OK};
use windows::Win32::Media::DirectShow::{
    IEnumMediaTypes, IEnumMediaTypes_Impl, IEnumPins, IEnumPins_Impl, IPin,
};
use windows::Win32::Media::MediaFoundation::AM_MEDIA_TYPE;
use windows::core::{HRESULT, Result, implement};

use crate::com_boundary::{KeepsTheDllLoaded, stopping_panics};
use crate::media_type::allocated_media_type_to_give_away;

/// Where a walk through `length` items stands.
struct Walk {
    next: AtomicUsize,
    length: usize,
}

impl Walk {
    fn from(next: usize, length: usize) -> Self {
        Self {
            next: AtomicUsize::new(next),
            length,
        }
    }

    fn position(&self) -> usize {
        self.next.load(Ordering::SeqCst).min(self.length)
    }

    /// `IEnumXxxx::Next`: `give(item, slot)` writes each item stepped over into its slot. An item
    /// that cannot be given ends the walk before it, and refuses the call where it is the first.
    fn give_the_next(
        &self,
        asked: u32,
        given_count: *mut u32,
        mut give: impl FnMut(usize, usize) -> Result<()>,
    ) -> Result<HRESULT> {
        let from = self.position();
        let to = from.saturating_add(asked as usize).min(self.length);
        let mut given = 0;
        let mut refusal = None;
        for item in from..to {
            if let Err(refused) = give(item, given) {
                refusal = Some(refused);
                break;
            }
            given += 1;
        }
        self.next.store(from + given, Ordering::SeqCst);
        // SAFETY: DirectShow hands a slot for the count, or null.
        if let Some(given_count) = unsafe { given_count.as_mut() } {
            *given_count = given as u32;
        }
        match refusal {
            Some(refusal) if given == 0 => Err(refusal),
            _ if given == asked as usize => Ok(S_OK),
            _ => Ok(S_FALSE),
        }
    }

    fn skip(&self, asked: u32) -> Result<()> {
        let from = self.position();
        let to = from.saturating_add(asked as usize).min(self.length);
        self.next.store(to, Ordering::SeqCst);
        if to - from == asked as usize {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }
}

/// A walk's answer as the `HRESULT` its method returns.
fn answer_of(walked: Result<HRESULT>) -> HRESULT {
    walked.unwrap_or_else(|refusal| refusal.code())
}

#[implement(IEnumPins)]
pub(crate) struct PinWalk {
    pin: IPin,
    walk: Walk,
    _keeps_the_dll_loaded: KeepsTheDllLoaded,
}

impl PinWalk {
    pub(crate) fn over(pin: IPin) -> Self {
        Self::standing_at(pin, 0)
    }

    fn standing_at(pin: IPin, position: usize) -> Self {
        Self {
            pin,
            walk: Walk::from(position, 1),
            _keeps_the_dll_loaded: KeepsTheDllLoaded::new(),
        }
    }
}

impl IEnumPins_Impl for PinWalk_Impl {
    fn Next(&self, asked: u32, pins: *mut Option<IPin>, given_count: *mut u32) -> HRESULT {
        answer_of(stopping_panics(|| {
            if pins.is_null() {
                return Err(E_POINTER.into());
            }
            self.walk.give_the_next(asked, given_count, |_, slot| {
                // SAFETY: DirectShow hands `asked` slots, none holding a pin yet.
                unsafe { pins.add(slot).write(Some(self.pin.clone())) };
                Ok(())
            })
        }))
    }

    fn Skip(&self, asked: u32) -> Result<()> {
        stopping_panics(|| self.walk.skip(asked))
    }

    fn Reset(&self) -> Result<()> {
        self.walk.next.store(0, Ordering::SeqCst);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumPins> {
        stopping_panics(|| Ok(PinWalk::standing_at(self.pin.clone(), self.walk.position()).into()))
    }
}

#[implement(IEnumMediaTypes)]
pub(crate) struct MediaTypeWalk {
    formats: Vec<CameraFormatAtARate>,
    walk: Walk,
    _keeps_the_dll_loaded: KeepsTheDllLoaded,
}

impl MediaTypeWalk {
    pub(crate) fn over(formats: Vec<CameraFormatAtARate>) -> Self {
        Self::standing_at(formats, 0)
    }

    fn standing_at(formats: Vec<CameraFormatAtARate>, position: usize) -> Self {
        Self {
            walk: Walk::from(position, formats.len()),
            formats,
            _keeps_the_dll_loaded: KeepsTheDllLoaded::new(),
        }
    }
}

impl IEnumMediaTypes_Impl for MediaTypeWalk_Impl {
    fn Next(
        &self,
        asked: u32,
        media_types: *mut *mut AM_MEDIA_TYPE,
        given_count: *mut u32,
    ) -> HRESULT {
        answer_of(stopping_panics(|| {
            if media_types.is_null() {
                return Err(E_POINTER.into());
            }
            self.walk.give_the_next(asked, given_count, |item, slot| {
                let media_type = allocated_media_type_to_give_away(self.formats[item])?;
                // SAFETY: DirectShow hands `asked` slots for pointers.
                unsafe { media_types.add(slot).write(media_type) };
                Ok(())
            })
        }))
    }

    fn Skip(&self, asked: u32) -> Result<()> {
        stopping_panics(|| self.walk.skip(asked))
    }

    fn Reset(&self) -> Result<()> {
        self.walk.next.store(0, Ordering::SeqCst);
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumMediaTypes> {
        stopping_panics(|| {
            Ok(MediaTypeWalk::standing_at(self.formats.clone(), self.walk.position()).into())
        })
    }
}
