// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the source reader hands over from Media Foundation's own threads, taken by the capture
//! thread.

use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Media::MediaFoundation::{
    IMFMediaEvent, IMFSample, IMFSourceReaderCallback, IMFSourceReaderCallback_Impl,
};
use windows::core::{HRESULT, Ref, implement};

use crate::capture_timestamp::monotonic_now_ns;

/// One answer to a sample asked for.
pub(super) struct SampleAnswer {
    /// Whether the camera still serves; a failure ends its stream.
    pub(super) status: HRESULT,
    /// `MF_SOURCE_READERF_*` bits.
    pub(super) stream_flags: u32,
    /// The frame, none in an answer that only tells of a gap or a change.
    pub(super) sample: Option<IMFSample>,
    pub(super) arrival_ns: i64,
}

// SAFETY: Media Foundation's samples are free-threaded, and this hands its one reference over.
unsafe impl Send for SampleAnswer {}

#[implement(IMFSourceReaderCallback)]
struct SampleAnswersSentToTheCaptureThread {
    answers: Sender<SampleAnswer>,
}

/// The callback a source reader answers on, and where its answers arrive.
pub(super) fn sample_answers() -> (IMFSourceReaderCallback, Receiver<SampleAnswer>) {
    let (answers, arriving_answers) = channel();
    (
        SampleAnswersSentToTheCaptureThread { answers }.into(),
        arriving_answers,
    )
}

impl IMFSourceReaderCallback_Impl for SampleAnswersSentToTheCaptureThread_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream_index: u32,
        stream_flags: u32,
        _timestamp: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        // A capture that closed takes no more answers.
        let _ = self.answers.send(SampleAnswer {
            status,
            stream_flags,
            sample: sample.cloned(),
            arrival_ns: monotonic_now_ns(),
        });
        Ok(())
    }

    fn OnFlush(&self, _stream_index: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnEvent(&self, _stream_index: u32, _event: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}
