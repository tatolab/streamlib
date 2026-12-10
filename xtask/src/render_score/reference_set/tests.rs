// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const MANIFEST: &str = r#"{
  "shots": {"default": {}, "close": {}},
  "camera": {"prim": "/Set/Shot"},
  "clip": {
    "frames_per_second": 2,
    "seconds": 2,
    "start": {"translate": [0.0, 1.0, 4.0], "rotateXYZ": [-9.0, -4.0, 0.0]},
    "end": {"translate": [1.0, 1.0, 4.0], "rotateXYZ": [-9.0, 4.0, 0.0]}
  },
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

#[test]
fn the_clips_camera_eases_from_its_start_to_its_end_pose() {
    let manifest = manifest();
    let clip = manifest.clip.as_ref().unwrap();

    assert_eq!(clip.frame_count(), 5);
    assert_eq!(clip.pose_at(0), clip.start);
    assert_eq!(clip.pose_at(4), clip.end);
    // t = 1/4 eases to 1/16 * (3 - 1/2) = 0.15625.
    let quarter = clip.pose_at(1);
    assert!((quarter.translate[0] - 0.15625).abs() < 1e-12);
    assert!((quarter.rotate_xyz_degrees[1] - (-4.0 + 8.0 * 0.15625)).abs() < 1e-12);
    assert_eq!(clip.pose_at(2).translate, [0.5, 1.0, 4.0]);
}

#[test]
fn the_engines_a_manifest_left_out_are_read_with_their_reason() {
    assert!(manifest().not_rendered.is_empty());
    let alab: ReferenceSetManifest = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/reference_suite/alab.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(alab.not_rendered.contains_key(EEVEE_KIND));
    assert!(alab.find_still(EEVEE_KIND, "lab", 1280, 720).is_none());
    assert!(alab.find_still(CYCLES_KIND, "lab", 1280, 720).is_some());
}

const FOOTAGE_MANIFEST: &str = r#"{
  "shots": {"frame-0060": {}},
  "not_rendered": {"eevee": "footage is graded against the ACES reference alone"},
  "pictures": [
    {"file": "aces-frame-0060-1920x1080.png", "kind": "aces", "shot": "frame-0060", "width": 1920, "height": 1080, "sha256": "ee", "url": "unpublished: make it with scripts/render_slog3_reference.py"}
  ]
}"#;

#[test]
fn footage_names_no_camera_and_is_graded_against_the_aces_reference() {
    let footage: ReferenceSetManifest = serde_json::from_str(FOOTAGE_MANIFEST).unwrap();

    assert!(footage.camera.is_none());
    assert_eq!(footage.ceiling_kind(), ACES_REFERENCE_KIND);
    assert_eq!(manifest().ceiling_kind(), CYCLES_KIND);
}

#[test]
fn a_picture_published_nowhere_is_refused_saying_how_to_make_it() {
    let footage: ReferenceSetManifest = serde_json::from_str(FOOTAGE_MANIFEST).unwrap();
    let cache = tempfile::tempdir().unwrap();

    let refusal = footage.pictures[0]
        .local_copy_in(cache.path())
        .unwrap_err()
        .to_string();

    assert!(
        refusal.contains("published nowhere")
            && refusal.contains("make it with scripts/render_slog3_reference.py"),
        "{refusal}"
    );
}
