// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn the_bundle_version_takes_the_placeholders_place() {
    let info_plist = camera_extension_info_plist_for(
        "<key>CFBundleVersion</key><string>@CAMERA_EXTENSION_VERSION@</string>",
        "1.0.42",
    )
    .unwrap();
    assert_eq!(
        info_plist,
        "<key>CFBundleVersion</key><string>1.0.42</string>"
    );
}

#[test]
fn an_info_plist_without_the_placeholder_is_refused() {
    assert!(camera_extension_info_plist_for("<plist/>", "1.0.42").is_err());
}

#[test]
fn the_version_stays_while_the_sources_stay() {
    assert_eq!(
        camera_extension_version_of(b"swift", b"plist"),
        camera_extension_version_of(b"swift", b"plist")
    );
}

#[test]
fn the_version_changes_with_either_source() {
    let version = camera_extension_version_of(b"swift", b"plist");
    assert_ne!(version, camera_extension_version_of(b"swift!", b"plist"));
    assert_ne!(version, camera_extension_version_of(b"swift", b"plist!"));
    assert_ne!(
        camera_extension_version_of(b"ab", b"c"),
        camera_extension_version_of(b"a", b"bc")
    );
}

#[test]
fn the_version_is_three_numbers_as_macos_expects() {
    let version = camera_extension_version_of(b"swift", b"plist");
    let parts: Vec<&str> = version.split('.').collect();
    assert_eq!(parts.len(), 3);
    assert!(parts.iter().all(|part| part.parse::<u32>().is_ok()));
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
