// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The cameras Windows lists, each named by its symbolic link.

use tatolab_module_sdk::ModuleHostWhyTheDeviceRefused;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFMediaSource, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, PWSTR};

use super::started_media_foundation::{StartedMediaFoundation, refused_by_windows};
use crate::camera_frame_publication::CameraCaptureRefusal;

/// A camera Windows lists.
#[derive(Debug, Clone)]
pub struct AttachedCamera {
    /// Its symbolic link, which stays the same while it is plugged into one port.
    pub device_id: String,
    pub device_name: String,
    activate: IMFActivate,
}

impl AttachedCamera {
    /// Open the camera's media source, which claims nothing of the camera yet.
    pub(super) fn open_its_media_source(&self) -> Result<IMFMediaSource, CameraCaptureRefusal> {
        // SAFETY: a live activation object.
        unsafe { self.activate.ActivateObject::<IMFMediaSource>() }
            .map_err(|refusal| refused_by_windows("open the camera", &self.device_name, &refusal))
    }
}

/// Every camera Windows lists, in its order.
pub fn list_attached_cameras() -> Result<Vec<AttachedCamera>, CameraCaptureRefusal> {
    let media_foundation = StartedMediaFoundation::reach()?;
    let listed = || -> windows::core::Result<Vec<IMFActivate>> {
        let video_capture_devices = media_foundation.create_attributes(1)?;
        // SAFETY: a live attribute store and two constants.
        unsafe {
            video_capture_devices.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
        }?;
        media_foundation.enumerate_device_sources(&video_capture_devices)
    };
    let activates = listed().map_err(|refusal| {
        CameraCaptureRefusal::by_the_camera(
            ModuleHostWhyTheDeviceRefused::ListNotRead,
            format!("Windows could not list the cameras: {refusal}"),
        )
    })?;
    Ok(activates
        .into_iter()
        .filter_map(|activate| {
            let device_id = string_attribute(
                &activate,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            )?;
            let device_name = string_attribute(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_else(|| device_id.clone());
            Some(AttachedCamera {
                device_id,
                device_name,
                activate,
            })
        })
        .collect())
}

/// The attached camera `device_id` names, or the first one listed when none is named.
pub fn the_attached_camera_named_or_the_first(
    device_id: Option<&str>,
) -> Result<AttachedCamera, CameraCaptureRefusal> {
    let attached = list_attached_cameras()?;
    let Some(device_id) = device_id else {
        return attached.into_iter().next().ok_or_else(|| {
            CameraCaptureRefusal::by_the_camera(
                ModuleHostWhyTheDeviceRefused::Missing,
                "no camera found: Windows lists none",
            )
        });
    };
    let others = attached
        .iter()
        .map(|camera| format!("{} ({})", camera.device_name, camera.device_id))
        .collect::<Vec<_>>()
        .join(", ");
    attached
        .into_iter()
        // Windows compares device paths without their case.
        .find(|camera| camera.device_id.eq_ignore_ascii_case(device_id))
        .ok_or_else(|| {
            let attached_now = if others.is_empty() {
                "no camera is attached".to_owned()
            } else {
                format!("attached cameras: {others}")
            };
            CameraCaptureRefusal::by_the_camera(
                ModuleHostWhyTheDeviceRefused::Missing,
                format!("camera '{device_id}' is not attached; {attached_now}"),
            )
        })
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
