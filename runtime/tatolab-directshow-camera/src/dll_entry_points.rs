// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The two functions COM calls in the DLL, and the class factory it gets from them.

use std::ffi::c_void;

use streamlib_windows_virtual_camera_contract::registration::TATO_STUDIO_CAMERA_CLASS_ID;
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, S_FALSE, S_OK,
};
use windows::Win32::Media::DirectShow::IBaseFilter;
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, Result, implement};

use crate::camera_filter::CameraFilter;
use crate::com_boundary::{
    KeepsTheDllLoaded, keep_the_dll_loaded, let_the_dll_be_unloaded, stopping_panics,
    the_dll_may_be_unloaded,
};

pub(crate) const CAMERA_CLASS: GUID = GUID::from_u128(TATO_STUDIO_CAMERA_CLASS_ID);

/// COM asks for the factory of a class this DLL is registered for.
///
/// # Safety
///
/// COM's contract: both identifiers point at a `GUID`, and `object` at a slot for a pointer.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    let answered = stopping_panics(|| {
        if class.is_null() || interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the caller's contract, with no null among them.
        unsafe {
            *object = std::ptr::null_mut();
            if *class != CAMERA_CLASS {
                return Err(CLASS_E_CLASSNOTAVAILABLE.into());
            }
            let factory: IClassFactory = CameraFilterFactory {
                _keeps_the_dll_loaded: KeepsTheDllLoaded::new(),
            }
            .into();
            factory.query(interface, object).ok()
        }
    });
    answered.into()
}

/// COM asks whether anything of the DLL is still in use.
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if the_dll_may_be_unloaded() {
        S_OK
    } else {
        S_FALSE
    }
}

#[implement(IClassFactory)]
struct CameraFilterFactory {
    _keeps_the_dll_loaded: KeepsTheDllLoaded,
}

impl IClassFactory_Impl for CameraFilterFactory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        stopping_panics(|| {
            if interface.is_null() || object.is_null() {
                return Err(E_POINTER.into());
            }
            // SAFETY: COM hands a slot for a pointer.
            unsafe { *object = std::ptr::null_mut() };
            if outer.is_some() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }
            let filter: IBaseFilter = CameraFilter::new().into();
            // SAFETY: COM hands an interface identifier and a slot for a pointer.
            unsafe { filter.query(interface, object) }.ok()
        })
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        if lock.as_bool() {
            keep_the_dll_loaded();
        } else {
            let_the_dll_be_unloaded();
        }
        Ok(())
    }
}
