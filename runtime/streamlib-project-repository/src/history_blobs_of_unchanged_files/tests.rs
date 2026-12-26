// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
