// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A count of notes a thread waits on: each note raises it and wakes every waiter, and a waiter
//! wakes once the count passes the one it last saw.

use std::time::Duration;

use parking_lot::{Condvar, Mutex};

/// A count of notes, and the waiters woken by each.
#[derive(Debug, Default)]
pub(crate) struct NotesCountedForWaiters {
    notes: Mutex<u64>,
    a_note_arrived: Condvar,
}

impl NotesCountedForWaiters {
    /// Count one more note and wake every waiter.
    pub(crate) fn note(&self) {
        *self.notes.lock() += 1;
        self.a_note_arrived.notify_all();
    }

    /// How many notes there have been.
    pub(crate) fn notes(&self) -> u64 {
        *self.notes.lock()
    }

    /// How many notes there have been, once there are more than `notes_seen` or `longest_wait`
    /// passed.
    pub(crate) fn wait_for_a_note_after(&self, notes_seen: u64, longest_wait: Duration) -> u64 {
        let mut notes = self.notes.lock();
        if *notes <= notes_seen {
            let _ = self.a_note_arrived.wait_while_for(
                &mut notes,
                |notes| *notes <= notes_seen,
                longest_wait,
            );
        }
        *notes
    }
}
