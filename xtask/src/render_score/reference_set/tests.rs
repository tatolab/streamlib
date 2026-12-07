// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const MANIFEST: &str = r#"{
  "shots": {"default": {}, "close": {}},
  "clip": {"frames_per_second": 60},
  "pictures": [
    {"file": "cycles-default-1280x720.png", "kind": "cycles", "shot": "default", "width": 1280, "height": 720, "sha256": "aa", "url": "https://example.invalid/a"},
    {"file": "cycles-default-1920x1080.png", "kind": "cycles", "shot": "default", "width": 1920, "height": 1080, "sha256": "bb", "url": "https://example.invalid/b"},
    {"file": "eevee-clip-0001-1280x720.png", "kind": "eevee", "shot": "clip", "frame": 1, "width": 1280, "height": 720, "sha256": "cc", "url": "https://example.invalid/c"},
    {"file": "eevee-clip-0000-1280x720.png", "kind": "eevee", "shot": "clip", "frame": 0, "width": 1280, "height": 720, "sha256": "dd", "url": "https://example.invalid/d"}
  ]
}"#;

fn manifest() -> ReferenceSetManifest {
    serde_json::from_str(MANIFEST).unwrap()
}

#[test]
fn shots_keep_the_manifests_order() {
    assert_eq!(
        manifest().still_shot_names().collect::<Vec<_>>(),
        ["default", "close"]
    );
}

#[test]
fn a_still_is_found_by_kind_shot_and_extent() {
    let manifest = manifest();

    assert_eq!(
        manifest
            .still(CYCLES_KIND, "default", 1920, 1080)
            .unwrap()
            .sha256,
        "bb"
    );
    assert!(manifest.still(EEVEE_KIND, "default", 1280, 720).is_err());
    assert!(manifest.still(CYCLES_KIND, "close", 1280, 720).is_err());
}

#[test]
fn the_clips_frames_come_in_frame_order() {
    let frames: Vec<Option<u32>> = manifest()
        .moving_clip_frames(EEVEE_KIND, 1280, 720)
        .iter()
        .map(|picture| picture.frame)
        .collect();

    assert_eq!(frames, [Some(0), Some(1)]);
}

#[test]
fn a_cached_picture_with_the_manifests_hash_is_used_without_a_download() {
    let cache = tempfile::tempdir().unwrap();
    std::fs::write(cache.path().join("cached.png"), b"picture bytes").unwrap();
    let picture = ReferencePicture {
        file: "cached.png".to_owned(),
        kind: CYCLES_KIND.to_owned(),
        shot: "default".to_owned(),
        width: 1,
        height: 1,
        sha256: sha256_hex(b"picture bytes"),
        url: "https://example.invalid/never-fetched".to_owned(),
        frame: None,
    };

    assert_eq!(
        picture.local_copy_in(cache.path()).unwrap(),
        cache.path().join("cached.png")
    );
}

#[test]
fn the_sha256_is_lowercase_hex() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}
