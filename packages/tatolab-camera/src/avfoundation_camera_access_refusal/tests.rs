// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
