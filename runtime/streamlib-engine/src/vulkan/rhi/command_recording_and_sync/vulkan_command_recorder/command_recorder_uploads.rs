// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many bytes a recorder's recordings copy from memory the processor writes into the card's own.

use super::*;
use streamlib_runtime_client_contract::local_api_wire_contract::WorkOfAGraphicsPass;

/// The bytes a recorder's recordings upload, in all and up to each mark.
#[derive(Debug, Default)]
pub(super) struct BytesUploadedByARecorder {
    by_the_recording: u64,
    /// Up to the recording's last mark.
    up_to_the_last_mark: u64,
    /// Between each mark of the recording and the one before it.
    before_each_mark: Vec<u64>,
    /// The same of the latest submission the queue accepted.
    before_each_mark_of_the_latest_submission: Vec<u64>,
}

impl BytesUploadedByARecorder {
    pub(super) fn begin_a_recording(&mut self) {
        self.by_the_recording = 0;
        self.up_to_the_last_mark = 0;
        self.before_each_mark.clear();
    }

    pub(super) fn upload(&mut self, bytes: u64) {
        self.by_the_recording += bytes;
    }

    pub(super) fn by_the_recording(&self) -> u64 {
        self.by_the_recording
    }

    /// Called as a mark is written into the recording.
    pub(super) fn mark(&mut self) {
        self.before_each_mark
            .push(self.by_the_recording - self.up_to_the_last_mark);
        self.up_to_the_last_mark = self.by_the_recording;
    }

    /// Called once the queue has accepted the recording.
    pub(super) fn note_the_submission(&mut self) {
        std::mem::swap(
            &mut self.before_each_mark_of_the_latest_submission,
            &mut self.before_each_mark,
        );
    }
}

impl RhiCommandRecorderInner {
    /// What each pass of the latest submission did, in the order marked: what it uploaded, and what
    /// the GPU counted in it where it counts. Empty where neither says anything.
    pub(crate) fn work_of_each_pass_of_the_latest_submission(&self) -> Vec<WorkOfAGraphicsPass> {
        let mut works = self.work_counted_in_the_latest_submission();
        let uploaded = &self
            .bytes_uploaded
            .before_each_mark_of_the_latest_submission;
        if uploaded.iter().any(|bytes| *bytes > 0) {
            works.resize(uploaded.len().max(works.len()), Default::default());
            for (work, bytes) in works.iter_mut().zip(uploaded) {
                work.bytes_uploaded = (*bytes > 0).then_some(*bytes);
            }
        }
        works
    }
}
