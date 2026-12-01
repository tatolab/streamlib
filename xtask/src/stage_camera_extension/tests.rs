// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_bundle_version_is_the_runtimes() {
    let info_plist = camera_extension_info_plist_for(
        "<key>CFBundleVersion</key><string>@RUNTIME_VERSION@</string>",
        "0.68.83",
    )
    .unwrap();
    assert_eq!(
        info_plist,
        "<key>CFBundleVersion</key><string>0.68.83</string>"
    );
}

#[test]
fn an_info_plist_without_the_placeholder_is_refused() {
    assert!(camera_extension_info_plist_for("<plist/>", "0.68.83").is_err());
}

#[test]
fn the_extension_is_compiled_for_apple_silicon_at_the_runtimes_floor() {
    let arguments = camera_extension_swiftc_arguments(
        Path::new("/w/main.swift"),
        Path::new("/u/MacOS/com.tatolab.runtime.camera"),
        "26.0",
    );
    assert_eq!(
        &arguments[..4],
        ["swiftc", "-O", "-target", "arm64-apple-macos26.0"]
    );
    assert!(
        arguments
            .windows(2)
            .any(|pair| pair == ["-framework", "CoreMediaIO"])
    );
    assert!(arguments.contains(&"/w/main.swift".to_string()));
}
