// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each module archive an import names by its `https://` URL, such as
//! `https://get.tatolab.com/modules/tatolab-camera-0.72.13.zip`, fetched into the runtime's
//! cache once and read from there after: a module's archive is published once per version, so
//! the URL names its bytes.

use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};
use streamlib_runtime_client_contract::tatolab_state_directory::TatolabStateDirectory;

/// How long one fetch of a module archive may take before it is refused.
const MODULE_ARCHIVE_FETCH_TIME_LIMIT: Duration = Duration::from_secs(120);

/// The most bytes a module archive may hold; a fetch answering more is refused as it reads.
const MODULE_ARCHIVE_BYTE_LIMIT: u64 = 1 << 30;

/// The `.zip` on this machine the module archive at `url` is kept at, fetched first when the
/// runtime's cache does not hold it yet; why not, in words, when it could not be.
pub(crate) fn the_module_archive_kept_for(url: &str) -> Result<PathBuf, String> {
    let cache_directory = TatolabStateDirectory::resolve()
        .map_err(|refusal| {
            format!("the runtime's state directory could not be resolved: {refusal}")
        })?
        .module_archives_cache_directory();
    the_module_archive_kept_in(
        &cache_directory,
        url,
        MODULE_ARCHIVE_BYTE_LIMIT,
        fetch_the_bytes_at,
    )
}

/// The `.zip` in `cache_directory` the module archive at `url` is kept at. When it is not there
/// yet, `fetch` writes its bytes into a file beside it, refused past `byte_limit`, and they are
/// kept only once they read as a `.zip`, so a fetch cut short, too long or answering something
/// else, such as a maintenance page, leaves nothing behind and the next import fetches again.
fn the_module_archive_kept_in(
    cache_directory: &Path,
    url: &str,
    byte_limit: u64,
    fetch: impl FnOnce(&str, &mut dyn Write) -> Result<(), String>,
) -> Result<PathBuf, String> {
    let kept_at = cache_directory.join(the_file_name_an_archive_is_kept_under(url)?);
    if kept_at.is_file() {
        return Ok(kept_at);
    }
    std::fs::create_dir_all(cache_directory)
        .map_err(|why| format!("{} could not be made: {why}", cache_directory.display()))?;
    let being_written = tempfile::NamedTempFile::new_in(cache_directory).map_err(|why| {
        format!(
            "a file in {} could not be made: {why}",
            cache_directory.display()
        )
    })?;
    let mut bounded = BoundedWriter {
        file: being_written.as_file(),
        byte_limit,
        bytes_left: byte_limit,
    };
    fetch(url, &mut bounded)?;
    let mut written = being_written.as_file();
    written
        .seek(SeekFrom::Start(0))
        .map_err(|why| format!("{} could not be read back: {why}", kept_at.display()))?;
    let archive = zip::ZipArchive::new(written)
        .map_err(|why| format!("the server answered something that is no .zip: {why}"))?;
    if !holds_a_project_file(&archive) {
        return Err(format!(
            "the server answered a .zip holding no {PROJECT_FILE_NAME} at its root or in its one \
             top folder"
        ));
    }
    being_written
        .persist(&kept_at)
        .map_err(|why| format!("{} could not be kept: {}", kept_at.display(), why.error))?;
    Ok(kept_at)
}

/// The project file a module archive holds, at its root or in its one top folder.
const PROJECT_FILE_NAME: &str = "tatolab-project.json";

/// Whether `archive` holds a project file at its root or one folder down, as an import of it
/// reads one; an archive holding none is never kept, so a corrected one is fetched next time.
fn holds_a_project_file<R: std::io::Read + Seek>(archive: &zip::ZipArchive<R>) -> bool {
    archive.file_names().any(|name| {
        let mut parts = name.trim_start_matches("./").split('/');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(file), None, None) => file == PROJECT_FILE_NAME,
            (Some(_), Some(file), None) => file == PROJECT_FILE_NAME,
            _ => false,
        }
    })
}

/// A file written no further than `bytes_left` more bytes, refusing the write that would pass it.
struct BoundedWriter<'file> {
    file: &'file std::fs::File,
    byte_limit: u64,
    bytes_left: u64,
}

impl Write for BoundedWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() as u64 > self.bytes_left {
            return Err(std::io::Error::other(format!(
                "the archive holds more than {} bytes",
                self.byte_limit
            )));
        }
        let written = self.file.write(bytes)?;
        self.bytes_left -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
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

/// The bytes the server answers `url` with, over HTTPS alone, redirects included, written into
/// `into` as they arrive; refused unless it answers them with success.
fn fetch_the_bytes_at(url: &str, into: &mut dyn Write) -> Result<(), String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(MODULE_ARCHIVE_FETCH_TIME_LIMIT)
        .https_only(true)
        .build()
        .map_err(|why| format!("no HTTPS client could be made: {why}"))?;
    let mut response = client.get(url).send().map_err(|why| why.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("the server answered {status}"));
    }
    std::io::copy(&mut response, into)
        .map(|_| ())
        .map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let cache = tempfile::tempdir().unwrap();
        let zip = a_zip();
        let kept_at =
            the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |url, into| {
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
        let cache = tempfile::tempdir().unwrap();
        let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 1 << 20, |_, _| {
            Err("the server answered 404 Not Found".to_owned())
        })
        .unwrap_err();
        assert_eq!(refusal, "the server answered 404 Not Found");
        assert_eq!(std::fs::read_dir(cache.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_answer_that_is_no_zip_is_never_kept_so_the_next_import_fetches_again() {
        let cache = tempfile::tempdir().unwrap();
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
        let cache = tempfile::tempdir().unwrap();
        let refusal = the_module_archive_kept_in(cache.path(), ARCHIVE_URL, 8, |_, into| {
            into.write_all(&[0; 9]).map_err(|why| why.to_string())
        })
        .unwrap_err();
        assert_eq!(refusal, "the archive holds more than 8 bytes");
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
            let refusal = the_module_archive_kept_in(cache.path(), url, 1 << 20, |_, _| {
                panic!("nothing is fetched for {url}")
            })
            .unwrap_err();
            assert_eq!(refusal, format!("{url} names no .zip"));
        }
    }
}
