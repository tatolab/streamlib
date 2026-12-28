// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A Scene node's stage opens from a scratch folder reached through a link, as a macOS
//! temporary folder under `/var`, which is a link to `/private/var`, is.

use _native::scene_stage::SceneStage;

const A_BOX_USDA: &str =
    "#usda 1.0\ndef Xform \"World\"\n{\n    def Cube \"Box\"\n    {\n    }\n}\n";

#[test]
fn a_stage_opens_from_a_scratch_folder_reached_through_a_link() {
    let folder = tempfile::tempdir().unwrap();
    let real = folder.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let linked = folder.path().join("linked");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    #[cfg(windows)]
    junction::create(&real, &linked).unwrap();
    let scene = real.join("box.usda");
    std::fs::write(&scene, A_BOX_USDA).unwrap();

    let stage = SceneStage::open(&scene, "", &linked.join("scratch"));

    assert!(stage.is_ok(), "{:?}", stage.err());
}
