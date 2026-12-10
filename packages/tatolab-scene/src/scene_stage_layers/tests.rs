// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashMap;
use std::path::Path;

use openusd::usd;

use super::{AddedLayer, AddedObject, DrivenPart, usda_of_the_added_objects};
use crate::scene_refusal::SceneRefusal;

/// The added layer holding `objects` and driving `parts` over a stage of `scene`, written in
/// `folder`.
fn added_over(
    scene: &str,
    objects: &[AddedObject],
    parts: &[DrivenPart],
    folder: &Path,
) -> Result<AddedLayer, SceneRefusal> {
    let root = folder.join("root.usda");
    std::fs::write(&root, scene).unwrap();
    let stage = usd::Stage::open(root.to_str().unwrap()).unwrap();
    usda_of_the_added_objects(objects, parts, &stage, folder, &mut HashMap::new())
}

fn added(objects: &[AddedObject], folder: &Path) -> Result<AddedLayer, SceneRefusal> {
    added_over("#usda 1.0\n", objects, &[], folder)
}

fn an_object_of(shape: &Path) -> AddedObject {
    AddedObject {
        name: "shape".to_owned(),
        shape: shape.to_path_buf(),
        placement: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        visible: true,
    }
}

#[test]
fn a_shape_that_is_missing_or_holds_an_at_sign_or_a_placement_not_finite_is_refused() {
    let folder = tempfile::tempdir().unwrap();
    let missing = added(
        &[an_object_of(&folder.path().join("gone.usda"))],
        folder.path(),
    );
    assert!(
        matches!(missing, Err(SceneRefusal::Missing { .. })),
        "{missing:?}"
    );

    let at_sign = folder.path().join("logo@2x.usda");
    std::fs::write(&at_sign, "#usda 1.0\n").unwrap();
    let refused = added(&[an_object_of(&at_sign)], folder.path());
    assert!(format!("{refused:?}").contains("`@`"), "{refused:?}");

    let plain = folder.path().join("logo.usda");
    std::fs::write(&plain, "#usda 1.0\n").unwrap();
    let mut not_finite = an_object_of(&plain);
    not_finite.placement[3][0] = f64::NAN;
    assert!(added(&[not_finite], folder.path()).is_err());
}

#[test]
fn a_relative_shape_is_named_by_its_whole_path() {
    let folder = tempfile::tempdir().unwrap();
    let shape = folder.path().join("logo.usda");
    std::fs::write(&shape, "#usda 1.0\n").unwrap();
    let usda = added(&[an_object_of(&shape)], folder.path()).unwrap().usda;
    let whole = std::fs::canonicalize(&shape).unwrap();
    assert!(usda.contains(&format!("@{}@", whole.display())), "{usda}");
}
