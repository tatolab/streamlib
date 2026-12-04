// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each module archive an import names by its `https://` URL, such as
//! `https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip`, fetched into the runtime's
//! cache once and read from there after: a module's archive is published once per version, so
//! the URL names its bytes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use streamlib_runtime_client_contract::tatolab_state_directory::TatolabStateDirectory;

/// How long one fetch of a module archive may take before it is refused.
const MODULE_ARCHIVE_FETCH_TIME_LIMIT: Duration = Duration::from_secs(120);

/// The `.zip` on this machine the module archive at `url` is kept at, fetched first when the
/// runtime's cache does not hold it yet; why not, in words, when it could not be.
pub(crate) fn the_module_archive_kept_for(url: &str) -> Result<PathBuf, String> {
    let cache_directory = TatolabStateDirectory::resolve()
        .map_err(|refusal| {
            format!("the runtime's state directory could not be resolved: {refusal}")
        })?
        .module_archives_cache_directory();
    the_module_archive_kept_in(&cache_directory, url, fetch_the_bytes_at)
}

/// The `.zip` in `cache_directory` the module archive at `url` is kept at, its bytes fetched by
/// `fetch` when it is not there yet and written whole before they are kept, so a fetch cut short
/// leaves nothing behind.
fn the_module_archive_kept_in(
    cache_directory: &Path,
    url: &str,
    fetch: impl FnOnce(&str) -> Result<Vec<u8>, String>,
) -> Result<PathBuf, String> {
    let kept_at = cache_directory.join(the_file_name_an_archive_is_kept_under(url)?);
    if kept_at.is_file() {
        return Ok(kept_at);
    }
    let bytes = fetch(url)?;
    std::fs::create_dir_all(cache_directory)
        .map_err(|why| format!("{} could not be made: {why}", cache_directory.display()))?;
    let mut being_written = tempfile::NamedTempFile::new_in(cache_directory).map_err(|why| {
        format!(
            "a file in {} could not be made: {why}",
            cache_directory.display()
        )
    })?;
    being_written
        .write_all(&bytes)
        .map_err(|why| format!("{} could not be written: {why}", kept_at.display()))?;
    being_written
        .persist(&kept_at)
        .map_err(|why| format!("{} could not be kept: {}", kept_at.display(), why.error))?;
    Ok(kept_at)
}

/// The file name the archive at `url` is kept under: its URL's own file name, behind the start
/// of the URL's SHA-256, so two hosts' archives of one name never meet.
fn the_file_name_an_archive_is_kept_under(url: &str) -> Result<String, String> {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let file_name = without_query.rsplit('/').next().unwrap_or("");
    if !file_name.ends_with(".zip")
        || file_name.len() <= ".zip".len()
        || !file_name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "._+-".contains(character))
    {
        return Err(format!("{url} names no .zip"));
    }
    let url_sha256 = Sha256::digest(url.as_bytes());
    let url_sha256_start: String = url_sha256[..6]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(format!("{url_sha256_start}-{file_name}"))
}

/// The bytes the server answers `url` with, refused unless it answers them with success.
fn fetch_the_bytes_at(url: &str) -> Result<Vec<u8>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(MODULE_ARCHIVE_FETCH_TIME_LIMIT)
        .build()
        .map_err(|why| format!("no HTTPS client could be made: {why}"))?;
    let response = client.get(url).send().map_err(|why| why.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the server answered {status}"));
    }
    response
        .bytes()
        .map(|bytes| bytes.to_vec())
        .map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ARCHIVE_URL: &str = "https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip";

    #[test]
    fn an_archive_is_fetched_once_and_read_from_the_cache_after() {
        let cache = tempfile::tempdir().unwrap();
        let kept_at = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, |url| {
            assert_eq!(url, ARCHIVE_URL);
            Ok(b"zip bytes".to_vec())
        })
        .unwrap();
        assert_eq!(std::fs::read(&kept_at).unwrap(), b"zip bytes");
        assert!(
            kept_at
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .ends_with("-tatolab-camera-0.72.13.zip")
        );

        let kept_again = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, |_| {
            panic!("a kept archive is never fetched again")
        })
        .unwrap();
        assert_eq!(kept_again, kept_at);
    }

    #[test]
    fn a_refused_fetch_keeps_nothing_and_says_why() {
        let cache = tempfile::tempdir().unwrap();
        let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, |_| {
            Err("the server answered 404 Not Found".to_owned())
        })
        .unwrap_err();
        assert_eq!(refusal, "the server answered 404 Not Found");
        assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_url_naming_no_zip_is_refused_before_anything_is_fetched() {
        let cache = tempfile::tempdir().unwrap();
        for url in [
            "https://get.tatolab.com/modules/",
            "https://get.tatolab.com/modules/x.tar.gz",
            "https://get.tatolab.com/a%2F..%2Fb.zip",
        ] {
            let refusal = the_module_archive_kept_in(cache.path(), url, |_| {
                panic!("nothing is fetched for {url}")
            })
            .unwrap_err();
            assert_eq!(refusal, format!("{url} names no .zip"));
        }
    }
}
