// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn a_package(folder: &str, library_name: &str, module_name: &str) -> CrateManifest {
    CrateManifest {
        manifest_path: format!("packages/{folder}/Cargo.toml"),
        cargo_toml: format!(
            "[package]\nname = \"{folder}\"\n[lib]\nname = \"{library_name}\"\n\
             crate-type = [\"cdylib\", \"rlib\"]\n"
        ),
        pyproject_toml: Some(format!("[tool.maturin]\nmodule-name = \"{module_name}\"\n")),
    }
}

#[test]
fn packages_of_one_native_library_name_are_refused() {
    let scan = scan(&[
        a_package("scene", "_native", "tatolab.scene._native"),
        a_package("moq", "_native", "tatolab.moq._native"),
        a_package("h264", "_h264_native", "tatolab.h264._h264_native"),
    ])
    .unwrap();
    assert_eq!(scan.cdylib_manifests_scanned, 3);
    assert_eq!(scan.violations.len(), 1, "{:?}", scan.violations);
    assert!(
        scan.violations[0].contains("packages/scene/Cargo.toml and packages/moq/Cargo.toml"),
        "{:?}",
        scan.violations
    );
}

#[test]
fn a_module_imported_by_another_name_than_its_library_s_is_refused() {
    let scan = scan(&[a_package("scene", "_scene_native", "tatolab.scene._native")]).unwrap();
    assert_eq!(scan.violations.len(), 1, "{:?}", scan.violations);
    assert!(scan.violations[0].contains("`tatolab.scene._native`"));
}

#[test]
fn a_crate_that_builds_no_cdylib_is_not_named() {
    let rlib = "[package]\nname = \"a\"\n[lib]\nname = \"same\"\ncrate-type = [\"rlib\"]\n";
    let scan = scan(
        &["a/Cargo.toml", "b/Cargo.toml"].map(|manifest_path| CrateManifest {
            manifest_path: manifest_path.to_owned(),
            cargo_toml: rlib.to_owned(),
            pyproject_toml: None,
        }),
    )
    .unwrap();
    assert_eq!(scan.cdylib_manifests_scanned, 0);
    assert!(scan.violations.is_empty());
}

#[test]
fn a_cdylib_of_no_stated_name_takes_its_package_s() {
    let manifest: toml::Value =
        toml::from_str("[package]\nname = \"a-package\"\n[lib]\ncrate-type = [\"cdylib\"]\n")
            .unwrap();
    assert_eq!(cdylib_name_of(&manifest).as_deref(), Some("a_package"));
}
