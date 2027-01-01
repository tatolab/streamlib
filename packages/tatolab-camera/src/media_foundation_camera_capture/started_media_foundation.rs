// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Media Foundation's functions, looked up as the first camera is asked for: the N editions of
//! Windows ship without them, and a library linked against them would not load there.

use std::sync::OnceLock;

use tatolab_module_sdk::ModuleHostWhyTheDeviceRefused;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaSource, IMFMediaType, IMFSourceReader, MF_VERSION,
    MFSTARTUP_LITE,
};
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR, s, w};

use crate::camera_frame_publication::CameraCaptureRefusal;

type MfStartup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type MfCreateAttributes = unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT;
type MfCreateMediaType = unsafe extern "system" fn(*mut Option<IMFMediaType>) -> HRESULT;
type MfEnumDeviceSources = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    *mut *mut Option<IMFActivate>,
    *mut u32,
) -> HRESULT;
type MfCreateSourceReaderFromMediaSource = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    *mut core::ffi::c_void,
    *mut Option<IMFSourceReader>,
) -> HRESULT;

/// Media Foundation, started for the rest of the process.
#[derive(Debug, Clone, Copy)]
pub(super) struct StartedMediaFoundation {
    create_attributes: MfCreateAttributes,
    create_media_type: MfCreateMediaType,
    enumerate_device_sources: MfEnumDeviceSources,
    create_source_reader_from_media_source: MfCreateSourceReaderFromMediaSource,
}

impl StartedMediaFoundation {
    /// Media Foundation, started by the first call.
    pub(super) fn reach() -> Result<&'static Self, CameraCaptureRefusal> {
        static STARTED: OnceLock<Result<StartedMediaFoundation, String>> = OnceLock::new();
        STARTED
            .get_or_init(Self::start)
            .as_ref()
            .map_err(|words| CameraCaptureRefusal::new(words.clone()))
    }

    fn start() -> Result<Self, String> {
        let mfplat = system_library(w!("mfplat.dll"), "mfplat.dll")?;
        let mf = system_library(w!("mf.dll"), "mf.dll")?;
        let mfreadwrite = system_library(w!("mfreadwrite.dll"), "mfreadwrite.dll")?;
        // SAFETY: each name is looked up as the type its documentation gives it, and the libraries
        // are never unloaded.
        let (startup, started) = unsafe {
            (
                function_of::<MfStartup>(mfplat, s!("MFStartup"))?,
                Self {
                    create_attributes: function_of(mfplat, s!("MFCreateAttributes"))?,
                    create_media_type: function_of(mfplat, s!("MFCreateMediaType"))?,
                    enumerate_device_sources: function_of(mf, s!("MFEnumDeviceSources"))?,
                    create_source_reader_from_media_source: function_of(
                        mfreadwrite,
                        s!("MFCreateSourceReaderFromMediaSource"),
                    )?,
                },
            )
        };
        // SAFETY: no arguments to keep alive. The cookie is let go on purpose: it keeps the
        // process's multithreaded apartment, which a thread that called no `CoInitialize` is in,
        // for as long as the process runs.
        unsafe { CoIncrementMTAUsage() }
            .map_err(|refusal| format!("COM did not start: {refusal}"))?;
        // SAFETY: as documented. No shutdown is paired with it, since a capture's last callbacks
        // may still run as it closes.
        unsafe { startup(MF_VERSION, MFSTARTUP_LITE) }
            .ok()
            .map_err(|refusal| format!("Media Foundation did not start: {refusal}"))?;
        Ok(started)
    }

    /// An empty attribute store with room for `initial_size` attributes.
    pub(super) fn create_attributes(
        &self,
        initial_size: u32,
    ) -> windows::core::Result<IMFAttributes> {
        let mut attributes = None;
        // SAFETY: the slot outlives the call.
        unsafe { (self.create_attributes)(&mut attributes, initial_size) }.ok()?;
        attributes.ok_or_else(windows::core::Error::empty)
    }

    /// An empty media type.
    pub(super) fn create_media_type(&self) -> windows::core::Result<IMFMediaType> {
        let mut media_type = None;
        // SAFETY: as above.
        unsafe { (self.create_media_type)(&mut media_type) }.ok()?;
        media_type.ok_or_else(windows::core::Error::empty)
    }

    /// The devices `attributes` describes, in Windows' order.
    pub(super) fn enumerate_device_sources(
        &self,
        attributes: &IMFAttributes,
    ) -> windows::core::Result<Vec<IMFActivate>> {
        let mut activates = std::ptr::null_mut();
        let mut activate_count = 0;
        // SAFETY: the slots outlive the call, and `attributes` is a live interface.
        unsafe {
            (self.enumerate_device_sources)(
                attributes.as_raw(),
                &mut activates,
                &mut activate_count,
            )
        }
        .ok()?;
        if activates.is_null() {
            return Ok(Vec::new());
        }
        // SAFETY: Windows handed this process an array of `activate_count` interfaces, each taken
        // out once, and the memory they came in.
        unsafe {
            let devices = (0..activate_count as usize)
                .filter_map(|index| activates.add(index).read())
                .collect();
            CoTaskMemFree(Some(activates.cast()));
            Ok(devices)
        }
    }

    /// A source reader over `media_source`.
    pub(super) fn create_source_reader(
        &self,
        media_source: &IMFMediaSource,
        attributes: &IMFAttributes,
    ) -> windows::core::Result<IMFSourceReader> {
        let mut source_reader = None;
        // SAFETY: the slot outlives the call, and both arguments are live interfaces.
        unsafe {
            (self.create_source_reader_from_media_source)(
                media_source.as_raw(),
                attributes.as_raw(),
                &mut source_reader,
            )
        }
        .ok()?;
        source_reader.ok_or_else(windows::core::Error::empty)
    }
}

fn system_library(wide_name: PCWSTR, name: &str) -> Result<HMODULE, String> {
    // SAFETY: a null-terminated literal, looked for in Windows' own directory alone.
    unsafe { LoadLibraryExW(wide_name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|refusal| {
        format!(
            "this Windows has no Media Foundation, which cameras are read through ({name}: \
             {refusal}). An N edition of Windows gets it from Settings > Apps > Optional features \
             > Add a feature > Media Feature Pack"
        )
    })
}

/// The function `library` exports as `name`.
///
/// # Safety
///
/// `Function` must be the function pointer type of that export.
unsafe fn function_of<Function: Copy>(library: HMODULE, name: PCSTR) -> Result<Function, String> {
    const { assert!(size_of::<Function>() == size_of::<unsafe extern "system" fn()>()) };
    // SAFETY: a live library and a null-terminated literal.
    let export = unsafe { GetProcAddress(library, name) }.ok_or_else(|| {
        // SAFETY: as above.
        let name = unsafe { name.display() };
        format!("this Windows' Media Foundation lacks {name}")
    })?;
    // SAFETY: both are function pointers of one size, and the caller vouches for the type.
    Ok(unsafe { std::mem::transmute_copy(&export) })
}

/// What Windows refused, `attempted` of the camera called `camera_name`, as the camera's own
/// refusal where the code says it is missing, busy or blocked.
pub(super) fn refused_by_windows(
    attempted: &str,
    camera_name: &str,
    refusal: &windows::core::Error,
) -> CameraCaptureRefusal {
    let why = why_the_camera_refused(refusal.code());
    let what_to_do = match why {
        Some(ModuleHostWhyTheDeviceRefused::NotPermitted) => {
            ". Windows' privacy settings block it: allow desktop apps to use the camera in \
             Settings > Privacy > Camera"
        }
        Some(ModuleHostWhyTheDeviceRefused::Busy) => ". Another project or program is using it",
        Some(ModuleHostWhyTheDeviceRefused::Missing) => ". It was unplugged or switched off",
        Some(ModuleHostWhyTheDeviceRefused::ListNotRead) | None => "",
    };
    let words = format!("Windows could not {attempted} '{camera_name}': {refusal}{what_to_do}");
    match why {
        Some(why) => CameraCaptureRefusal::by_the_camera(why, words),
        None => CameraCaptureRefusal::new(words),
    }
}

/// Why the camera itself refused, where `code` names a reason: missing, busy or not permitted.
pub(super) fn why_the_camera_refused(code: HRESULT) -> Option<ModuleHostWhyTheDeviceRefused> {
    use windows::Win32::Foundation::{
        E_ACCESSDENIED, ERROR_BUSY, ERROR_DEVICE_NOT_CONNECTED, ERROR_DEVICE_REMOVED,
        ERROR_FILE_NOT_FOUND, ERROR_GEN_FAILURE, ERROR_NO_SUCH_DEVICE, ERROR_NO_SYSTEM_RESOURCES,
        ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION,
    };
    use windows::Win32::Media::MediaFoundation::{
        MF_E_HW_MFT_FAILED_START_STREAMING, MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED,
        MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED,
    };
    if code == E_ACCESSDENIED {
        return Some(ModuleHostWhyTheDeviceRefused::NotPermitted);
    }
    // A camera another program streams from refuses to start with either of the last two.
    if code == MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED
        || code == MF_E_HW_MFT_FAILED_START_STREAMING
        || [
            ERROR_BUSY,
            ERROR_SHARING_VIOLATION,
            ERROR_NO_SYSTEM_RESOURCES,
        ]
        .iter()
        .any(|busy| code == busy.to_hresult())
    {
        return Some(ModuleHostWhyTheDeviceRefused::Busy);
    }
    (code == MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED
        || [
            ERROR_DEVICE_NOT_CONNECTED,
            ERROR_DEVICE_REMOVED,
            ERROR_FILE_NOT_FOUND,
            ERROR_GEN_FAILURE,
            ERROR_NO_SUCH_DEVICE,
            ERROR_PATH_NOT_FOUND,
        ]
        .iter()
        .any(|missing| code == missing.to_hresult()))
    .then_some(ModuleHostWhyTheDeviceRefused::Missing)
}
