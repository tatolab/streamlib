// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The recordings being read, held in memory from one reading to the next and let go once none
//! is read for a while.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::recording_read_into_memory::RecordingInMemory;

/// The most held at once: one, and one it is compared with.
const MOST_HELD: usize = 2;
/// How long one nobody reads is held.
const HELD_UNREAD_FOR: Duration = Duration::from_secs(60);

#[derive(Debug)]
struct RecordingHeld {
    recording_id: String,
    recording: Arc<RecordingInMemory>,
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
    /// The recording `recording_id`, through `read_it` when it is not held. Others wait while it
    /// is read, so two askers of one read its file once.
    pub(super) fn held_or_read<Refusal>(
        &self,
        recording_id: &str,
        read_it: impl FnOnce() -> Result<RecordingInMemory, Refusal>,
    ) -> Result<Arc<RecordingInMemory>, Refusal> {
        let mut held = self.held.lock();
        if let Some(one) = held.iter_mut().find(|one| one.recording_id == recording_id) {
            one.last_read_at = Instant::now();
            return Ok(Arc::clone(&one.recording));
        }
        let recording = Arc::new(read_it()?);
        if held.is_empty() {
            let_go_of_those_unread_for(self.held_unread_for, Arc::downgrade(&self.held));
        }
        if held.len() == MOST_HELD {
            held.sort_by_key(|one| one.last_read_at);
            held.remove(0);
        }
        held.push(RecordingHeld {
            recording_id: recording_id.to_owned(),
            recording: Arc::clone(&recording),
            last_read_at: Instant::now(),
        });
        Ok(recording)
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
