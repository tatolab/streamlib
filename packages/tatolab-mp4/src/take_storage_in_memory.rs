// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Storage a test fills, blocks and reads back.

use std::io;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};

use crate::take_storage::TakeStorage;

#[derive(Clone, Default)]
pub struct TakeStorageInMemory {
    shared: Arc<(Mutex<Held>, Condvar)>,
}

#[derive(Default)]
struct Held {
    bytes: Vec<u8>,
    bytes_at_each_sync: Vec<Vec<u8>>,
    holds_at_most: Option<usize>,
    blocked: bool,
    removed: bool,
}

impl TakeStorageInMemory {
    pub fn holding_at_most(bytes: usize) -> Self {
        let storage = Self::default();
        storage.shared.0.lock().unwrap().holds_at_most = Some(bytes);
        storage
    }

    pub fn bytes(&self) -> Vec<u8> {
        self.shared.0.lock().unwrap().bytes.clone()
    }

    /// The whole file as it stood at each sync, which is what a power cut leaves.
    pub fn bytes_at_each_sync(&self) -> Vec<Vec<u8>> {
        self.shared.0.lock().unwrap().bytes_at_each_sync.clone()
    }

    pub fn is_removed(&self) -> bool {
        self.shared.0.lock().unwrap().removed
    }

    pub fn block(&self, blocked: bool) {
        self.shared.0.lock().unwrap().blocked = blocked;
        self.shared.1.notify_all();
    }
}

impl TakeStorage for TakeStorageInMemory {
    fn write_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let held = self.shared.0.lock().unwrap();
        let mut held = self.shared.1.wait_while(held, |held| held.blocked).unwrap();
        let offset = offset as usize;
        let room = held
            .holds_at_most
            .map_or(bytes.len(), |most| most.saturating_sub(offset));
        let taken = &bytes[..bytes.len().min(room)];
        let end = offset + taken.len();
        if held.bytes.len() < end {
            held.bytes.resize(end, 0);
        }
        held.bytes[offset..end].copy_from_slice(taken);
        if taken.len() < bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "no space left on device",
            ));
        }
        Ok(())
    }

    fn cut_to(&mut self, length: u64) -> io::Result<()> {
        self.shared
            .0
            .lock()
            .unwrap()
            .bytes
            .truncate(length as usize);
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        let mut held = self.shared.0.lock().unwrap();
        let bytes = held.bytes.clone();
        held.bytes_at_each_sync.push(bytes);
        Ok(())
    }

    fn remove(self, _path: &Path) -> io::Result<()> {
        self.shared.0.lock().unwrap().removed = true;
        Ok(())
    }
}
