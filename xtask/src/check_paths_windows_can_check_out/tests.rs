// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn refusals_of(repository_paths: &[&str]) -> Vec<String> {
    let repository_paths: Vec<String> = repository_paths.iter().map(|&path| path.into()).collect();
    refusals_of_repository_paths(&repository_paths)
}

#[test]
fn a_path_at_the_limit_passes_and_one_over_it_is_refused() {
    let at_the_limit = "a".repeat(LONGEST_REPOSITORY_PATH_IN_UTF_16_UNITS);
    assert_eq!(refusals_of(&[&at_the_limit]), Vec::<String>::new());

    let over_the_limit = format!("{at_the_limit}a");
    let refusals = refusals_of(&[&over_the_limit]);
    assert_eq!(refusals.len(), 1);
    assert!(refusals[0].contains("161 characters"), "{refusals:?}");
}

#[test]
fn a_name_windows_cannot_hold_is_refused_wherever_it_sits_in_the_path() {
    for refused in [
        "src/aux.rs",
        "NUL/a.txt",
        "docs/com1",
        "docs/com¹.txt",
        "docs/conin$",
        "a/what?.md",
        "a:b/c",
        "a/ends in a dot.",
        "a /b",
        "tab\there",
    ] {
        assert_eq!(refusals_of(&[refused]).len(), 1, "{refused}");
    }
}

#[test]
fn a_name_that_only_resembles_a_reserved_one_passes() {
    let paths = [
        "src/auxiliary.rs",
        "console/a",
        "com10",
        "delete\u{7f}",
        ".github/a.b.yml",
    ];
    assert_eq!(refusals_of(&paths), Vec::<String>::new());
}

#[test]
fn files_and_directories_differing_only_in_case_are_refused() {
    assert_eq!(refusals_of(&["a/Read.md", "a/read.md"]).len(), 1);
    assert_eq!(refusals_of(&["Assets/a.png", "assets/b.png"]).len(), 1);
    assert_eq!(refusals_of(&["assets/a.png", "assets/b.png"]).len(), 0);
}

#[test]
fn a_directory_differing_only_in_case_is_refused_once_however_many_files_it_holds() {
    let refusals = refusals_of(&["Assets/a.png", "assets/b.png", "assets/c.png"]);
    assert_eq!(refusals, ["assets: differs from `Assets` only in case"]);
}

#[cfg(unix)]
#[test]
fn a_tracked_symlink_is_refused_naming_its_path() {
    let workspace = tempfile::TempDir::new().unwrap();
    std::fs::write(workspace.path().join("LICENSE"), "the license").unwrap();
    std::os::unix::fs::symlink("LICENSE", workspace.path().join("LINKED")).unwrap();
    crate::make_a_git_repository_for_a_test(workspace.path());
    let staged = std::process::Command::new("git")
        .args(["add", "--all"])
        .current_dir(workspace.path())
        .status()
        .unwrap();
    assert!(staged.success());

    let gate_failure = run(workspace.path()).unwrap_err().to_string();

    assert!(
        gate_failure.contains("LINKED: is a symlink"),
        "{gate_failure}"
    );
    assert!(gate_failure.contains("1 violation"), "{gate_failure}");
}
