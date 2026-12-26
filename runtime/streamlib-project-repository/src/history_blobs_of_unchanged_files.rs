// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blob a project's history holds for each large file, kept with what the filesystem says of
//! the file, as Git's index is, so a commit reads only the large files that changed since.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use git2::{Oid, Repository};
use serde::{Deserialize, Serialize};
use streamlib_runtime_client_contract::once_no_program_holds_it::{
    read_a_file_if_there_once_no_program_holds_it, read_a_file_once_no_program_holds_it,
};

use crate::project_repository::write_file_whole;
use crate::project_repository_refusal::ProjectRepositoryRefusal;

/// Where the blobs are kept, in the history's directory.
const BLOBS_OF_UNCHANGED_FILES_FILE: &str = "blobs-of-unchanged-files.json";

/// The file written, in the history's directory, to read the filesystem's own clock.
const FILESYSTEM_CLOCK_FILE: &str = "filesystem-clock";

/// The smallest file whose blob is kept: a smaller one is read again at no cost worth keeping.
const SMALLEST_FILE_KEPT_BYTE_LEN: u64 = 64 * 1024;

/// How long a file must have stood unchanged for its blob to be kept: a change within one tick
/// of a coarse filesystem clock, two seconds on FAT, leaves its times as they were.
const LONGEST_FILESYSTEM_CLOCK_TICK: Duration = Duration::from_secs(2);

/// What the filesystem says of a file, which a change of its bytes changes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileAsItStood {
    byte_len: u64,
    modified: SystemTime,
    /// Its inode and when that last changed, which no program sets, where there are inodes.
    inode: Option<(u64, i64, i64)>,
}

impl FileAsItStood {
    fn of(file: &Path) -> std::io::Result<Self> {
        let metadata = std::fs::metadata(file)?;
        #[cfg(unix)]
        let inode = {
            use std::os::unix::fs::MetadataExt;
            Some((metadata.ino(), metadata.ctime(), metadata.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let inode = None;
        Ok(Self {
            byte_len: metadata.len(),
            modified: metadata.modified()?,
            inode,
        })
    }

    /// Whether the last change of the file is long enough before `now` that another would show.
    fn had_settled_by(&self, now: SystemTime) -> bool {
        let settled = |changed: SystemTime| {
            now.duration_since(changed)
                .is_ok_and(|stood| stood > LONGEST_FILESYSTEM_CLOCK_TICK)
        };
        let inode_changed = self.inode.map(|(_, seconds, _)| {
            SystemTime::UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).unwrap_or(0))
        });
        settled(self.modified) && inode_changed.is_none_or(settled)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BlobKept {
    stood: FileAsItStood,
    blob: String,
}

type BlobsByProjectPath = BTreeMap<String, BlobKept>;

/// The blobs kept in one history, read from its directory at the first commit that asks.
pub(crate) struct HistoryBlobsOfUnchangedFiles {
    kept_in: PathBuf,
    clock_file: PathBuf,
    kept: RefCell<Option<BlobsByProjectPath>>,
}

impl HistoryBlobsOfUnchangedFiles {
    pub(crate) fn of_the_history_in(history_directory: &Path) -> Self {
        Self {
            kept_in: history_directory.join(BLOBS_OF_UNCHANGED_FILES_FILE),
            clock_file: history_directory.join(FILESYSTEM_CLOCK_FILE),
            kept: RefCell::default(),
        }
    }

    /// The blob `repository` holds of each of `files`, a file on disk by its project-relative
    /// path, writing one for each file that has changed or is new to it.
    pub(crate) fn blobs_of(
        &self,
        repository: &Repository,
        files: &BTreeMap<&str, &Path>,
    ) -> Result<BTreeMap<String, Oid>, ProjectRepositoryRefusal> {
        // Read before any file is looked at, so a change while they are read shows.
        let now = self.the_filesystems_time_now()?;
        self.blobs_looked_for_at(now, repository, files)
    }

    /// The time the filesystem would give a file changed now, which its files' times compare to.
    fn the_filesystems_time_now(&self) -> std::io::Result<SystemTime> {
        std::fs::write(&self.clock_file, b"now")?;
        std::fs::metadata(&self.clock_file)?.modified()
    }

    fn blobs_looked_for_at(
        &self,
        now: SystemTime,
        repository: &Repository,
        files: &BTreeMap<&str, &Path>,
    ) -> Result<BTreeMap<String, Oid>, ProjectRepositoryRefusal> {
        let mut kept = self.kept.borrow_mut();
        let kept = kept.get_or_insert_with(|| self.read_what_was_kept());
        let object_database = repository.odb()?;
        let mut kept_now = BlobsByProjectPath::new();
        let mut blobs = BTreeMap::new();
        for (path, file) in files {
            let stood = FileAsItStood::of(file).ok();
            let held = kept
                .get(*path)
                .filter(|held| Some(&held.stood) == stood.as_ref())
                .and_then(|held| Oid::from_str(&held.blob).ok())
                .filter(|blob| object_database.exists(*blob));
            let blob = match held {
                Some(blob) => blob,
                None => repository.blob(&read_a_file_once_no_program_holds_it(file)?)?,
            };
            if let Some(stood) = stood
                && stood.byte_len >= SMALLEST_FILE_KEPT_BYTE_LEN
                && stood.had_settled_by(now)
                && FileAsItStood::of(file).is_ok_and(|stands| stands == stood)
            {
                let blob = blob.to_string();
                kept_now.insert((*path).to_owned(), BlobKept { stood, blob });
            }
            blobs.insert((*path).to_owned(), blob);
        }
        if *kept != kept_now {
            self.keep(&kept_now);
            *kept = kept_now;
        }
        Ok(blobs)
    }

    fn read_what_was_kept(&self) -> BlobsByProjectPath {
        let bytes = match read_a_file_if_there_once_no_program_holds_it(&self.kept_in) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return BlobsByProjectPath::new(),
            Err(not_read) => {
                self.warn_every_file_is_read_again(&not_read);
                return BlobsByProjectPath::new();
            }
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|not_parsed| {
            self.warn_every_file_is_read_again(&not_parsed);
            BlobsByProjectPath::new()
        })
    }

    /// Write `kept` for the next time the project opens; the commit stands without it.
    fn keep(&self, kept: &BlobsByProjectPath) {
        let written = serde_json::to_vec(kept)
            .map_err(ProjectRepositoryRefusal::from)
            .and_then(|bytes| write_file_whole(&self.kept_in, &bytes));
        if let Err(not_written) = written {
            self.warn_every_file_is_read_again(&not_written);
        }
    }

    fn warn_every_file_is_read_again(&self, why: &dyn std::fmt::Display) {
        tracing::warn!(
            kept_in = %self.kept_in.display(),
            %why,
            "the blobs of the project's unchanged files are not kept, so a commit after it opens reads every file"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LARGE: usize = SMALLEST_FILE_KEPT_BYTE_LEN as usize;

    struct AProjectsHistory {
        folder: tempfile::TempDir,
        repository: Repository,
    }

    impl AProjectsHistory {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let repository = Repository::init_bare(folder.path().join("history.git")).unwrap();
            Self { folder, repository }
        }

        fn write(&self, bytes: &[u8]) -> PathBuf {
            let file = self.folder.path().join("wall.png");
            std::fs::write(&file, bytes).unwrap();
            file
        }

        fn blobs_kept(&self) -> HistoryBlobsOfUnchangedFiles {
            HistoryBlobsOfUnchangedFiles::of_the_history_in(self.repository.path())
        }

        /// The blob of the file, looked for once its last change has settled.
        fn blob_of(&self, blobs: &HistoryBlobsOfUnchangedFiles, file: &Path) -> Oid {
            blobs
                .blobs_looked_for_at(
                    std::fs::metadata(file).unwrap().modified().unwrap()
                        + 10 * LONGEST_FILESYSTEM_CLOCK_TICK,
                    &self.repository,
                    &BTreeMap::from([("wall.png", file)]),
                )
                .unwrap()["wall.png"]
        }

        /// Name `blob` as the one kept for the file, which only a commit that reads the file
        /// again would put right.
        fn mark_the_blob_kept(&self, blobs: &HistoryBlobsOfUnchangedFiles, blob: Oid) {
            let mut kept = blobs.kept.borrow_mut();
            let kept = kept.as_mut().unwrap();
            kept.get_mut("wall.png").unwrap().blob = blob.to_string();
            blobs.keep(kept);
        }
    }

    #[test]
    fn a_large_file_unchanged_is_read_once_even_after_the_history_opens_again() {
        let history = AProjectsHistory::new();
        let file = history.write(&vec![1; LARGE]);
        let marker = history.repository.blob(b"marker").unwrap();
        let blobs = history.blobs_kept();

        let read = history.blob_of(&blobs, &file);
        assert_eq!(
            history.repository.find_blob(read).unwrap().content(),
            vec![1; LARGE]
        );
        history.mark_the_blob_kept(&blobs, marker);

        assert_eq!(history.blob_of(&blobs, &file), marker);
        assert_eq!(history.blob_of(&history.blobs_kept(), &file), marker);
    }

    #[test]
    fn a_file_rewritten_at_the_same_length_is_read_again() {
        let history = AProjectsHistory::new();
        let blobs = history.blobs_kept();
        let first = history.blob_of(&blobs, &history.write(&vec![1; LARGE]));
        std::thread::sleep(Duration::from_millis(20));

        let second = history.blob_of(&blobs, &history.write(&vec![2; LARGE]));

        assert_ne!(first, second);
        assert_eq!(
            history.repository.find_blob(second).unwrap().content(),
            vec![2; LARGE]
        );
    }

    #[test]
    fn a_file_just_written_or_small_keeps_no_blob() {
        let history = AProjectsHistory::new();
        let blobs = history.blobs_kept();
        let file = history.write(&vec![1; LARGE]);

        blobs
            .blobs_of(
                &history.repository,
                &BTreeMap::from([("wall.png", file.as_path())]),
            )
            .unwrap();
        assert_eq!(blobs.kept.borrow().as_ref(), Some(&BTreeMap::new()));

        history.blob_of(&blobs, &history.write(b"small"));
        assert_eq!(blobs.kept.borrow().as_ref(), Some(&BTreeMap::new()));
    }

    #[test]
    fn a_blob_the_history_lost_or_an_unreadable_list_reads_the_file_again() {
        let history = AProjectsHistory::new();
        let file = history.write(&vec![1; LARGE]);
        let blobs = history.blobs_kept();
        let read = history.blob_of(&blobs, &file);

        history.mark_the_blob_kept(&blobs, Oid::from_str(&"a".repeat(40)).unwrap());
        assert_eq!(history.blob_of(&blobs, &file), read);

        std::fs::write(&blobs.kept_in, b"{").unwrap();
        assert_eq!(history.blob_of(&history.blobs_kept(), &file), read);
    }
}
