// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The recordings being read, held in memory from one reading to the next and let go once none
//! is read for a while.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::recording_read_into_memory::RecordingInMemory;
use crate::core::Result;

/// The most held at once: one, and one it is compared with.
const MOST_HELD: usize = 2;
/// How long one nobody reads is held.
const HELD_UNREAD_FOR: Duration = Duration::from_secs(60);

/// The recording once it is read, for whoever waits for it.
type RecordingOnceRead = Arc<Mutex<Option<Arc<RecordingInMemory>>>>;

#[derive(Debug)]
struct RecordingHeld {
    recording_id: String,
    recording: RecordingOnceRead,
    last_read_at: Instant,
}

/// Recordings read into memory, by id.
#[derive(Debug)]
pub(super) struct RecordingsHeldInMemory {
    held: Arc<Mutex<Vec<RecordingHeld>>>,
    held_unread_for: Duration,
}

impl Default for RecordingsHeldInMemory {
    fn default() -> Self {
        Self {
            held: Arc::default(),
            held_unread_for: HELD_UNREAD_FOR,
        }
    }
}

impl RecordingsHeldInMemory {
    /// The recording `recording_id`, through `read_it` when it is not held. Another that asks for
    /// it as it is read waits, and its file is read once.
    pub(super) fn held_or_read(
        &self,
        recording_id: &str,
        read_it: impl FnOnce() -> Result<RecordingInMemory>,
    ) -> Result<Arc<RecordingInMemory>> {
        let once_read = self.place_of(recording_id);
        let mut recording = once_read.lock();
        if let Some(recording) = &*recording {
            return Ok(Arc::clone(recording));
        }
        match read_it() {
            Ok(read) => Ok(Arc::clone(recording.insert(Arc::new(read)))),
            Err(refusal) => {
                self.held
                    .lock()
                    .retain(|one| !Arc::ptr_eq(&one.recording, &once_read));
                Err(refusal)
            }
        }
    }

    /// Where the recording `recording_id` is held, or is to be once it is read.
    fn place_of(&self, recording_id: &str) -> RecordingOnceRead {
        let mut held = self.held.lock();
        if let Some(one) = held.iter_mut().find(|one| one.recording_id == recording_id) {
            one.last_read_at = Instant::now();
            return Arc::clone(&one.recording);
        }
        if held.is_empty() {
            let_go_of_those_unread_for(self.held_unread_for, Arc::downgrade(&self.held));
        }
        if held.len() == MOST_HELD {
            held.sort_by_key(|one| one.last_read_at);
            held.remove(0);
        }
        let recording = RecordingOnceRead::default();
        held.push(RecordingHeld {
            recording_id: recording_id.to_owned(),
            recording: Arc::clone(&recording),
            last_read_at: Instant::now(),
        });
        recording
    }
}

/// Let go of each of those `held` once it is not read for `held_unread_for`, on a thread that ends
/// with the last of them.
fn let_go_of_those_unread_for(held_unread_for: Duration, held: Weak<Mutex<Vec<RecordingHeld>>>) {
    let spawned = std::thread::Builder::new()
        .name("recordings-held".to_owned())
        .spawn(move || {
            loop {
                std::thread::sleep(held_unread_for);
                let Some(held) = held.upgrade() else { return };
                let mut held = held.lock();
                held.retain(|one| one.last_read_at.elapsed() < held_unread_for);
                if held.is_empty() {
                    return;
                }
            }
        });
    if let Err(failure) = spawned {
        tracing::warn!("The recordings read stay in memory: {failure}");
    }
}

#[cfg(test)]
mod tests;
