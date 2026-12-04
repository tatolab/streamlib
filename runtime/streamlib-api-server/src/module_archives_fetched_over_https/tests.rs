// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

const ARCHIVE_URL: &str = "https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip";

fn a_zip() -> Vec<u8> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(&mut bytes);
    writer
        .start_file(
            "tatolab-project.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    writer.write_all(b"{}").unwrap();
    writer.finish().unwrap();
    bytes.into_inner()
}

#[test]
fn an_archive_is_fetched_once_and_read_from_the_cache_after() {
    let cache = a_temporary_directory_at_owner_only_mode().unwrap();
    let zip = a_zip();
    let kept_at = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |url, into| {
        assert_eq!(url, ARCHIVE_URL);
        into.write_all(&zip).map_err(|why| why.to_string())
    })
    .unwrap();
    assert_eq!(std::fs::read(&kept_at).unwrap(), zip);
    assert!(
        kept_at
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .ends_with("-tatolab-camera-0.72.13.zip")
    );

    let kept_again = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |_, _| {
        panic!("a kept archive is never fetched again")
    })
    .unwrap();
    assert_eq!(kept_again, kept_at);
}

#[test]
fn a_refused_fetch_keeps_nothing_and_says_why() {
    let cache = a_temporary_directory_at_owner_only_mode().unwrap();
    let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |_, _| {
        Err("the server answered 404 Not Found".to_owned())
    })
    .unwrap_err();
    assert_eq!(refusal, "the server answered 404 Not Found");
    assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
}

#[test]
fn an_answer_that_is_no_zip_is_never_kept_so_the_next_import_fetches_again() {
    let cache = a_temporary_directory_at_owner_only_mode().unwrap();
    let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |_, into| {
        into.write_all(b"<html>down for maintenance</html>")
            .map_err(|why| why.to_string())
    })
    .unwrap_err();
    assert!(
        refusal.starts_with("the server answered something that is no .zip"),
        "{refusal}"
    );
    assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);

    let mut no_project = std::io::Cursor::new(Vec::new());
    let mut writer = zip::ZipWriter::new(&mut no_project);
    writer
        .start_file("README.md", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"not a module").unwrap();
    writer.finish().unwrap();
    let no_project = no_project.into_inner();
    let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |_, into| {
        into.write_all(&no_project).map_err(|why| why.to_string())
    })
    .unwrap_err();
    assert_eq!(
        refusal,
        "the server answered a .zip holding no tatolab-project.json at its root or in its one top folder"
    );
    assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);

    let zip = a_zip();
    let kept_at = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |_, into| {
        into.write_all(&zip).map_err(|why| why.to_string())
    })
    .unwrap();
    assert_eq!(std::fs::read(kept_at).unwrap(), zip);
}

#[test]
fn an_answer_past_the_byte_limit_is_refused_as_it_is_read_and_kept_nowhere() {
    let cache = a_temporary_directory_at_owner_only_mode().unwrap();
    let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 8, |_, into| {
        into.write_all(&[0; 9]).map_err(|why| why.to_string())
    })
    .unwrap_err();
    assert_eq!(refusal, "the archive holds more than 8 bytes");
    assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
}

#[test]
fn a_url_naming_no_zip_is_refused_before_anything_is_fetched() {
    let cache = a_temporary_directory_at_owner_only_mode().unwrap();
    for url in [
        "https://get.tatolab.com/modules/",
        "https://get.tatolab.com/modules/x.tar.gz",
        "https://get.tatolab.com/a%2F..%2Fb.zip",
    ] {
        let refusal = the_module_archive_kept_in(cache.path(), url, 1 << 20, |_, _| {
            panic!("nothing is fetched for {url}")
        })
        .unwrap_err();
        assert_eq!(refusal, format!("{url} names no .zip"));
    }
}
