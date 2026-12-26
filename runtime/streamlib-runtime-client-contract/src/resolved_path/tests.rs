// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

#[test]
fn a_folder_with_a_space_and_an_accent_resolves_to_a_spelling_every_program_takes() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let folder = temporary_directory
        .path()
        .join("Été 2026")
        .join("my project");
    create_an_owner_only_directory_and_its_missing_parents(&folder).unwrap();

    let resolved = resolve_every_link_in(folder.join("..").join("my project")).unwrap();

    assert!(resolved.is_dir());
    assert!(resolved.ends_with(Path::new("Été 2026").join("my project")));
    assert!(
        !resolved.to_string_lossy().starts_with(r"\\?\"),
        "{}",
        resolved.display()
    );
}

#[test]
fn a_path_nothing_is_at_does_not_resolve() {
    let temporary_directory = tempfile::tempdir().unwrap();

    assert_eq!(
        resolve_every_link_in(temporary_directory.path().join("absent"))
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound
    );
}

#[test]
fn a_path_on_a_share_is_spelled_as_a_person_types_it() {
    assert_eq!(
        the_ordinary_spelling_on_a_share(r"\\?\UNC\nas\shows\lens").as_deref(),
        Some(r"\\nas\shows\lens")
    );
}

#[test]
fn a_path_the_ordinary_spelling_cannot_name_keeps_its_own() {
    let too_long = format!(r"\\?\UNC\nas\shows\{}", "a".repeat(250));
    for path in [
        r"\\?\UNC\nas\shows\ends with a dot.",
        r"\\?\C:\lens",
        r"C:\lens",
        "/home/ada/lens",
        too_long.as_str(),
    ] {
        assert_eq!(the_ordinary_spelling_on_a_share(path), None, "{path}");
    }
}
