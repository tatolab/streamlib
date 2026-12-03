// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ways a running capture session ends while its camera is still open: a runtime error the
//! session reports, or the camera disconnecting. Either ends the capture's value, as its camera
//! gone, so the node shows the camera missing and the runtime opens it again.

use std::ptr::NonNull;
use std::sync::Arc;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_av_foundation::{
    AVCaptureDevice, AVCaptureDeviceWasDisconnectedNotification, AVCaptureSession,
    AVCaptureSessionRuntimeErrorNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNotificationName, NSObjectProtocol,
};
use tatolab_module_sdk::{
    ModuleHostDeviceStoppedServing, ModuleHostEndOfADevicesValue, ModuleHostWhyTheDeviceRefused,
};

use crate::camera_frame_publication::CAMERA_SOURCE;

/// End the capture's value, as its camera gone, when the session reports a runtime error or the
/// camera disconnects.
pub(super) fn observe_the_ways_a_session_ends(
    session: &AVCaptureSession,
    device: &AVCaptureDevice,
    end_of_its_value: &Arc<ModuleHostEndOfADevicesValue>,
) -> Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>> {
    let notification_center = NSNotificationCenter::defaultCenter();
    let observe = |name: &NSNotificationName, object: &AnyObject, what_happened: &'static str| {
        let end_of_its_value = Arc::clone(end_of_its_value);
        let on_notification = block2::RcBlock::new(move |notification: NonNull<NSNotification>| {
            // SAFETY: NSNotificationCenter hands the block a live notification.
            let notification = unsafe { notification.as_ref() };
            let detail = notification
                .userInfo()
                .map(|user_info| user_info.description().to_string())
                .unwrap_or_default();
            end_of_its_value.ended_by_its_device(
                CAMERA_SOURCE,
                &ModuleHostDeviceStoppedServing {
                    why: ModuleHostWhyTheDeviceRefused::Missing,
                    words: format!("{what_happened} {detail}"),
                },
            );
        });
        // SAFETY: the observer is removed before the objects it watches are released, when the
        // session stops.
        unsafe {
            notification_center.addObserverForName_object_queue_usingBlock(
                Some(name),
                Some(object),
                None,
                &on_notification,
            )
        }
    };
    // SAFETY: AVFoundation-exported notification names.
    let (runtime_error, disconnected) = unsafe {
        (
            AVCaptureSessionRuntimeErrorNotification,
            AVCaptureDeviceWasDisconnectedNotification,
        )
    };
    vec![
        observe(
            runtime_error,
            session.as_ref(),
            "the capture session stopped on a runtime error",
        ),
        observe(disconnected, device.as_ref(), "the camera was disconnected"),
    ]
}
