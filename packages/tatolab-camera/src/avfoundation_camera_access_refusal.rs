// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Why macOS camera access refuses a capture, worded for the person who can change it.

use objc2_av_foundation::AVAuthorizationStatus;
use tatolab_module_sdk::ModuleHostWhyTheDeviceRefused;

use crate::camera_frame_publication::CameraCaptureRefusal;

/// Why camera access refuses this capture, naming what to change.
pub(crate) fn camera_access_refusal(status: AVAuthorizationStatus) -> CameraCaptureRefusal {
    let launched_by =
        "the application that launched the runtime, such as your terminal, never Python";
    // Not yet asked is no refusal of the camera's: asking may still allow it.
    let why_the_camera_refused = (status != AVAuthorizationStatus::NotDetermined)
        .then_some(ModuleHostWhyTheDeviceRefused::NotPermitted);
    let words = match status {
        AVAuthorizationStatus::Denied => format!(
            "Camera access is denied for {launched_by}. Turn it on in System Settings › Privacy \
             & Security › Camera and run again. An application macOS never lets ask, such as a \
             command-line tool built without the camera entitlement, is denied with no prompt \
             and appears in no list: launch the runtime from Terminal or another application \
             that can ask."
        ),
        AVAuthorizationStatus::NotDetermined => format!(
            "Camera access has not been asked for yet. The runtime opened this project on its \
             own as it started, and asks for the camera only when you open a project yourself: \
             close this project and open it again, and macOS will ask whether {launched_by} may \
             use the camera."
        ),
        _ => format!(
            "Camera access is restricted on this Mac — a device-management profile or Screen \
             Time forbids it — so {launched_by} cannot be allowed the camera here."
        ),
    };
    CameraCaptureRefusal {
        words,
        why_the_camera_refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_camera_never_asked_for_says_to_close_and_open_the_project() {
        let refusal = camera_access_refusal(AVAuthorizationStatus::NotDetermined);

        assert!(
            refusal
                .words
                .contains("close this project and open it again"),
            "{}",
            refusal.words
        );
        assert!(!refusal.words.contains("restart"), "{}", refusal.words);
        assert!(refusal.why_the_camera_refused.is_none());
    }
}
