// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a take's bytes go.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

/// A file being written from its start to its end, except for the few bytes that change once.
pub trait TakeStorage {
    /// Write `bytes` at `offset`, all of them or an error.
    fn write_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()>;

    /// Drop everything from `length` on.
    fn cut_to(&mut self, length: u64) -> io::Result<()>;

    /// Return once what is written would survive a power cut.
    fn sync(&mut self) -> io::Result<()>;

    /// Remove the file itself, which stands at `path`.
    fn remove(self, path: &Path) -> io::Result<()>;
}

impl TakeStorage for File {
    fn write_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.write_all(bytes)
    }

    fn cut_to(&mut self, length: u64) -> io::Result<()> {
        self.set_len(length)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }

    fn remove(self, path: &Path) -> io::Result<()> {
        drop(self);
        std::fs::remove_file(path)
    }
}
