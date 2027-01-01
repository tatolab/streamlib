// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blocks of textures compressed before, a file each in one folder, named by what was
//! compressed and how. A folder that cannot be read or written only costs the time to compress.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use sha2::{Digest as _, Sha256};

/// How the blocks are made and laid out: a change of either makes files of other names.
const MADE_AS: &[u8] = b"bc7 very fast, intel_tex_2 0.5.0, whole chain, 1";

/// The most bytes the folder holds once the textures of a drawing are in it.
const MOST_BYTES: u64 = 4 << 30;

/// The bytes of a file's name, and of the same digest at its start.
const DIGEST_BYTES: usize = 32;

/// What names the blocks of one texture.
pub(super) type Name = [u8; DIGEST_BYTES];

/// The name of the blocks of a `width` x `height` texture of `texels`.
pub(super) fn name_of(width: u32, height: u32, texels: &[u8]) -> Name {
    Sha256::new()
        .chain_update(MADE_AS)
        .chain_update(width.to_le_bytes())
        .chain_update(height.to_le_bytes())
        .chain_update(texels)
        .finalize()
        .into()
}

/// The folder compressed textures are kept in.
pub(super) struct KeptOnDisk {
    folder: PathBuf,
    most_bytes: u64,
}

impl KeptOnDisk {
    pub(super) fn in_the_folder(folder: &Path) -> Self {
        Self::holding_at_most(folder, MOST_BYTES)
    }

    pub(super) fn holding_at_most(folder: &Path, most_bytes: u64) -> Self {
        Self {
            folder: folder.to_owned(),
            most_bytes,
        }
    }

    /// The `byte_count` bytes kept under `name`, noting they were read now; `None` where there are
    /// none, or a file that was not written whole.
    pub(super) fn read(&self, name: &Name, byte_count: usize) -> Option<Vec<u8>> {
        let path = self.path_of(name);
        let mut held = std::fs::read(&path).ok()?;
        if held.len() != DIGEST_BYTES + byte_count || !held.starts_with(name) {
            return None;
        }
        // Only for reading, a file's times cannot be set on Windows.
        if let Ok(file) = std::fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        held.drain(..DIGEST_BYTES);
        Some(held)
    }

    /// Keep `bytes` under `name`, whole or not at all.
    pub(super) fn write(&self, name: &Name, bytes: &[u8]) {
        // Two threads, or two runtimes, may be writing the same texture.
        static WRITTEN: AtomicU64 = AtomicU64::new(0);
        let written_to = self.folder.join(format!(
            "writing-{}-{}",
            std::process::id(),
            WRITTEN.fetch_add(1, Ordering::Relaxed)
        ));
        let written = std::fs::create_dir_all(&self.folder)
            .and_then(|()| std::fs::File::create(&written_to))
            .and_then(|mut file| {
                file.write_all(name)?;
                file.write_all(bytes)
            })
            .and_then(|()| std::fs::rename(&written_to, self.path_of(name)));
        if written.is_err() {
            let _ = std::fs::remove_file(&written_to);
        }
    }

    /// Remove the files read longest ago until the folder holds no more than it may.
    pub(super) fn let_go_of_the_longest_unread(&self) {
        let Ok(entries) = std::fs::read_dir(&self.folder) else {
            return;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let about = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
                Some((about.modified().ok()?, about.len(), entry.path()))
            })
            .collect();
        files.sort();
        let mut held: u64 = files.iter().map(|(_, byte_count, _)| byte_count).sum();
        for (_, byte_count, path) in files {
            if held <= self.most_bytes {
                return;
            }
            if std::fs::remove_file(path).is_ok() {
                held -= byte_count;
            }
        }
    }

    fn path_of(&self, name: &Name) -> PathBuf {
        self.folder.join(format!("{}.bc7", hex_of(name)))
    }
}

fn hex_of(name: &Name) -> String {
    name.iter().map(|byte| format!("{byte:02x}")).collect()
}
