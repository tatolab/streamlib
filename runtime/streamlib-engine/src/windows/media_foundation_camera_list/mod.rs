// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The video device seam on Windows: the cameras Media Foundation lists. A camera is captured by
//! `CameraSource`, from `tatolab-camera`, and not through the seam.

#[cfg(test)]
mod tests;

use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_VERSION, MFSTARTUP_LITE,
};
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{GUID, HRESULT, Interface, PCSTR, PCWSTR, PWSTR, s, w};

use std::sync::OnceLock;

use crate::core::context::{
    VideoCaptureDevice, VideoCaptureStream, VideoDeviceBackend, VideoDeviceStreamRequest,
};
use crate::core::{Error, Result};

/// A backend that lists the cameras Windows has and opens none.
pub(crate) struct MediaFoundationCameraList;

impl VideoDeviceBackend for MediaFoundationCameraList {
    fn backend_name(&self) -> &'static str {
        "media-foundation"
    }

    fn list_capture_devices(&self) -> Result<Vec<VideoCaptureDevice>> {
        let media_foundation = StartedMediaFoundation::reach()?;
        media_foundation
            .list_video_capture_devices()
            .map_err(|refusal| {
                Error::Runtime(format!("Windows could not list the cameras: {refusal}"))
            })
    }

    fn open_capture_stream(
        &self,
        request: &VideoDeviceStreamRequest,
    ) -> Result<Box<dyn VideoCaptureStream>> {
        let camera = request.device_id.as_deref().unwrap_or("the first camera");
        Err(Error::NotSupported(format!(
            "the engine opens no camera itself on Windows, so '{camera}' was not opened: capture \
             it with CameraSource, from the tatolab-camera module"
        )))
    }
}

type MfStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type MfCreateAttributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type MfEnumDeviceSources = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    *mut *mut Option<IMFActivate>,
    *mut u32,
) -> HRESULT;

/// Media Foundation, started for the rest of the process, its functions looked up as the first
/// list is asked for: the N editions of Windows ship without it, and a runtime linked against it
/// would not start there.
#[derive(Debug, Clone, Copy)]
struct StartedMediaFoundation {
    create_attributes: MfCreateAttributes,
    enumerate_device_sources: MfEnumDeviceSources,
}

impl StartedMediaFoundation {
    fn reach() -> Result<&'static Self> {
        static STARTED: OnceLock<std::result::Result<StartedMediaFoundation, String>> =
            OnceLock::new();
        STARTED
            .get_or_init(Self::start)
            .as_ref()
            .map_err(|words| Error::NotSupported(words.clone()))
    }

    fn start() -> std::result::Result<Self, String> {
        // SAFETY: each name is looked up as the type its documentation gives it, and the libraries
        // are never unloaded.
        let (startup, started) = unsafe {
            (
                system_function::<MfStartup>(w!("mfplat.dll"), s!("MFStartup"))?,
                Self {
                    create_attributes: system_function(w!("mfplat.dll"), s!("MFCreateAttributes"))?,
                    enumerate_device_sources: system_function(
                        w!("mf.dll"),
                        s!("MFEnumDeviceSources"),
                    )?,
                },
            )
        };
        // SAFETY: no arguments to keep alive. The cookie is let go on purpose: it keeps the
        // process's multithreaded apartment for as long as the process runs.
        unsafe { CoIncrementMTAUsage() }
            // SAFETY: as documented, once for the process.
            .and_then(|_cookie| unsafe { startup(MF_VERSION, MFSTARTUP_LITE) }.ok())
            .map_err(|refusal| format!("Media Foundation did not start: {refusal}"))?;
        Ok(started)
    }

    fn list_video_capture_devices(&self) -> windows::core::Result<Vec<VideoCaptureDevice>> {
        let mut attributes = None;
        // SAFETY: the slot outlives the call.
        unsafe { (self.create_attributes)(&mut attributes, 1) }.ok()?;
        let video_capture_devices = attributes.ok_or_else(windows::core::Error::empty)?;
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut activate_count = 0;
        // SAFETY: a live attribute store, two constants and slots that outlive the calls.
        unsafe {
            video_capture_devices.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )?;
            (self.enumerate_device_sources)(
                video_capture_devices.as_raw(),
                &mut activates,
                &mut activate_count,
            )
            .ok()?;
        }
        if activates.is_null() {
            return Ok(Vec::new());
        }
        // SAFETY: Windows handed this process an array of `activate_count` interfaces, each taken
        // out once, and the memory they came in.
        unsafe {
            let devices = (0..activate_count as usize)
                .filter_map(|index| activates.add(index).read())
                .filter_map(|activate| video_capture_device_of(&activate))
                .collect();
            CoTaskMemFree(Some(activates.cast()));
            Ok(devices)
        }
    }
}

fn video_capture_device_of(activate: &IMFActivate) -> Option<VideoCaptureDevice> {
    let id = string_attribute(
        activate,
        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    )?;
    let name = string_attribute(activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
        .unwrap_or_else(|| id.clone());
    Some(VideoCaptureDevice { id, name })
}

fn string_attribute(activate: &IMFActivate, key: &GUID) -> Option<String> {
    let mut text = PWSTR::null();
    let mut length = 0;
    // SAFETY: the slots outlive the call; the string is read before it is freed, once.
    unsafe {
        activate
            .GetAllocatedString(key, &mut text, &mut length)
            .ok()?;
        let read = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        read
    }
}

/// The function a library in Windows' own directory exports as `function_name`.
///
/// # Safety
///
/// `Function` must be the function pointer type of that export.
unsafe fn system_function<Function: Copy>(
    library_name: PCWSTR,
    function_name: PCSTR,
) -> std::result::Result<Function, String> {
    const { assert!(size_of::<Function>() == size_of::<unsafe extern "system" fn()>()) };
    // SAFETY: null-terminated literals throughout.
    unsafe {
        let library = LoadLibraryExW(library_name, None, LOAD_LIBRARY_SEARCH_SYSTEM32).map_err(
            |refusal| {
                format!(
                    "this Windows has no Media Foundation, which cameras are read through ({}: \
                     {refusal}). An N edition of Windows gets it from Settings > Apps > Optional \
                     features > Add a feature > Media Feature Pack",
                    library_name.display()
                )
            },
        )?;
        let export = GetProcAddress(library, function_name).ok_or_else(|| {
            format!(
                "this Windows' Media Foundation lacks {}",
                function_name.display()
            )
        })?;
        // Both are function pointers of one size, and the caller vouches for the type.
        Ok(std::mem::transmute_copy(&export))
    }
}
