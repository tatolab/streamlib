// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn workspace_whose_package_license_reads(package_license: &str) -> tempfile::TempDir {
    let workspace = tempfile::TempDir::new().unwrap();
    std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(workspace.path())
        .status()
        .unwrap();
    std::fs::create_dir_all(workspace.path().join("packages/a")).unwrap();
    std::fs::create_dir_all(workspace.path().join("sdk")).unwrap();
    std::fs::write(workspace.path().join("LICENSE"), "the license").unwrap();
    std::fs::write(workspace.path().join("packages/a/LICENSE"), package_license).unwrap();
    workspace
}

#[test]
fn a_copy_equal_to_the_original_passes() {
    run(workspace_whose_package_license_reads("the license").path()).unwrap();
}

#[test]
fn a_copy_that_differs_is_refused_naming_its_path() {
    let workspace = workspace_whose_package_license_reads("../../LICENSE");

    let gate_failure = run(workspace.path()).unwrap_err().to_string();

    assert!(
        gate_failure.contains("packages/a/LICENSE: differs from LICENSE"),
        "{gate_failure}"
    );
}

#[test]
fn only_a_packages_own_license_files_are_copies() {
    assert_eq!(original_copied_at("sdk/a/LICENSE"), Some("LICENSE"));
    assert_eq!(
        original_copied_at("sdk/a/THIRD-PARTY-NOTICES.md"),
        Some("THIRD-PARTY-NOTICES.md")
    );
    assert_eq!(
        original_copied_at("packages/a/THIRD-PARTY-NOTICES.md"),
        None
    );
    assert_eq!(original_copied_at("packages/a/vendor/LICENSE"), None);
}
