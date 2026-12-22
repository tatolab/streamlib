// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether macOS lets a capture use the camera: asking the user without waiting on them, and
//! starting the capture's session, or ending its value, once they answer.

use std::sync::{Arc, Mutex, Weak};

use objc2::runtime::Bool;
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeVideo};
use tatolab_module_sdk::{
    ModuleHost, ModuleHostDeviceStoppedServing, ModuleHostLogLevel, ModuleHostWhyTheDeviceRefused,
};

use super::AvFoundationCaptureSessionControl;
use crate::avfoundation_camera_access_refusal::camera_access_refusal;
use crate::camera_frame_publication::{CAMERA_LOG_TARGET, CAMERA_SOURCE, CameraCaptureRefusal};

/// The capture-device access policy the host states under this key in its
/// capabilities.
const CAPTURE_DEVICE_ACCESS_PROMPTING_CAPABILITY: &str = "capture_device_access_prompting";
/// The policy value that lets this node ask the user for camera access.
const CAPTURE_DEVICE_ACCESS_MAY_ASK_THE_USER: &str = "may_ask_the_user";

/// How the host lets this node treat a camera nobody has answered for yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CameraAccessPrompting {
    /// Someone loaded or started the project, so macOS may ask the user.
    MayAskTheUser,
    /// The runtime re-loaded the project on its own, so nobody is asked out of
    /// nowhere.
    RefuseWhatWasNeverAskedFor,
}

impl CameraAccessPrompting {
    /// The policy the host's capabilities state; one that states none, or one
    /// this module does not know, never asks.
    pub(super) fn stated_by(module_host: &ModuleHost) -> Self {
        let stated =
            serde_json::from_str::<serde_json::Value>(module_host.host_capabilities_json())
                .ok()
                .and_then(|capabilities| {
                    capabilities
                        .get(CAPTURE_DEVICE_ACCESS_PROMPTING_CAPABILITY)
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                });
        match stated.as_deref() {
            Some(CAPTURE_DEVICE_ACCESS_MAY_ASK_THE_USER) => Self::MayAskTheUser,
            _ => Self::RefuseWhatWasNeverAskedFor,
        }
    }
}

/// Where camera access stands for one capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CameraAccess {
    Granted,
    /// macOS is asking the user; a started capture's session starts once they
    /// allow it.
    AwaitingTheUsersAnswer,
}

/// Make sure camera access has been requested, never waiting on the user: a
/// request still with the user answers only when they do, so the session
/// starts from the answer, whenever it arrives. A refusal already on record
/// is refused here, and so is an access never asked for when the host may not
/// ask.
pub(super) fn authorize_the_camera_without_waiting_for_the_user(
    module_host: &ModuleHost,
    camera_access_prompting: CameraAccessPrompting,
    capture_session_control: Weak<Mutex<AvFoundationCaptureSessionControl>>,
) -> Result<CameraAccess, CameraCaptureRefusal> {
    // SAFETY: `AVMediaTypeVideo` is an AVFoundation-exported constant.
    let Some(video) = (unsafe { AVMediaTypeVideo }) else {
        return Err(camera_access_refusal(AVAuthorizationStatus::Restricted));
    };
    // SAFETY: a status read, callable from any thread.
    let status = unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) };
    match status {
        AVAuthorizationStatus::Authorized => Ok(CameraAccess::Granted),
        AVAuthorizationStatus::NotDetermined
            if camera_access_prompting == CameraAccessPrompting::MayAskTheUser =>
        {
            module_host.log(
                ModuleHostLogLevel::Info,
                CAMERA_LOG_TARGET,
                "Camera access requested: macOS is asking whether the application that \
                 launched the runtime may use the camera. Frames start as soon as you allow it.",
            );
            let answering_module_host = module_host.clone();
            let answer_reaches = Mutex::new(Some(capture_session_control));
            let completion_handler = block2::RcBlock::new(move |granted: Bool| {
                let Some(capture_session_control) =
                    answer_reaches.lock().ok().and_then(|mut weak| weak.take())
                else {
                    return;
                };
                the_users_camera_answer_arrived(
                    &answering_module_host,
                    &capture_session_control,
                    granted.as_bool(),
                );
            });
            // SAFETY: documented not to block while the user is asked, and to
            // run the handler once on an arbitrary queue, which it is `Send` for.
            unsafe {
                AVCaptureDevice::requestAccessForMediaType_completionHandler(
                    video,
                    &completion_handler,
                )
            };
            Ok(CameraAccess::AwaitingTheUsersAnswer)
        }
        refused => Err(camera_access_refusal(refused)),
    }
}

/// Record a grant and start the session if the capture was started and has
/// not stopped meanwhile; a denial ends the capture's value as not permitted,
/// naming what to change, so the runtime opens the camera again until access
/// is allowed.
fn the_users_camera_answer_arrived(
    module_host: &ModuleHost,
    capture_session_control: &Weak<Mutex<AvFoundationCaptureSessionControl>>,
    granted: bool,
) {
    let reached = capture_session_control.upgrade();
    let Some(mut control) = reached.as_ref().and_then(|control| control.lock().ok()) else {
        if !granted {
            module_host.log(
                ModuleHostLogLevel::Error,
                CAMERA_LOG_TARGET,
                &camera_access_refusal(AVAuthorizationStatus::Denied).words,
            );
        }
        return;
    };
    if !granted {
        let end_of_its_value = Arc::clone(&control.end_of_its_value);
        drop(control);
        end_of_its_value.ended_by_its_device(
            CAMERA_SOURCE,
            &ModuleHostDeviceStoppedServing {
                why: ModuleHostWhyTheDeviceRefused::NotPermitted,
                words: camera_access_refusal(AVAuthorizationStatus::Denied).words,
            },
        );
        return;
    }
    module_host.log(
        ModuleHostLogLevel::Info,
        CAMERA_LOG_TARGET,
        "camera access allowed",
    );
    control.camera_access = CameraAccess::Granted;
    if let Err(start_refusal) = control.configure_and_start_the_session() {
        module_host.log(
            ModuleHostLogLevel::Error,
            CAMERA_LOG_TARGET,
            &format!("the camera could not start: {start_refusal}"),
        );
    }
}
