// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_scope::{BuildFailure, DeviceRefusal, WhyTheDeviceRefused};

use super::why_the_build_failed;
use crate::core::error::Error;

/// Mental-revert: a refusal worded as a returned error would show the node's generic build
/// failure in place of its device's own kind.
#[test]
fn a_build_its_device_refused_fails_as_that_refusal_and_any_other_error_as_its_words() {
    let refused = DeviceRefusal::new(WhyTheDeviceRefused::Busy, "the camera is in use");
    assert_eq!(
        why_the_build_failed(Error::DeviceRefused(refused.clone())),
        BuildFailure::DeviceRefused(refused)
    );
    assert_eq!(
        why_the_build_failed(Error::Runtime("no frame".to_owned())),
        BuildFailure::Returned(Error::Runtime("no frame".to_owned()).to_string())
    );
    assert_eq!(
        why_the_build_failed("a gain below zero".to_owned()),
        BuildFailure::Returned("a gain below zero".to_owned())
    );
}
