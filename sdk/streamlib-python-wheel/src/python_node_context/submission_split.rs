// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long one submission a helper sent the engine took, a pass list's or a
//! frame program's frame, split as the engine's reply or answer says, and when
//! it left and came back.

/// How long the engine took on one submission this helper sent it, a pass
/// list or a frame program's frame, as its reply or answer says, and when it
/// left and came back, in milliseconds: the engine's decode, resolution and
/// CPU time up to the submission, its wait on the GPU and its whole handling.
/// A time the engine leaves out is `None`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct SubmissionSplit {
    pub(crate) cpu_ms_through_the_submit: Option<f64>,
    pub(crate) gpu_wait_ms: Option<f64>,
    pub(crate) binding_resolution_ms: Option<f64>,
    pub(crate) parent_decode_ms: Option<f64>,
    pub(crate) parent_handled_ms: Option<f64>,
    /// When the submission left and its answer came back; `None` for one
    /// that never left.
    pub(crate) exchanged: Option<Exchanged>,
}

/// When a submission left for the engine and its answer came back: as this
/// helper's `Instant`, for how long it took to build, and in nanoseconds on
/// the engine's monotonic clock, which its round trip is read on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Exchanged {
    pub(crate) sent_at: std::time::Instant,
    pub(crate) sent_ns: u64,
    pub(crate) returned_ns: u64,
}

impl Exchanged {
    /// A submission leaving now, whose answer `exchange` waits for, and when
    /// it left and came back; `exchange`'s refusal as it is where it refuses.
    pub(crate) fn around<Answer, Refusal>(
        exchange: impl FnOnce() -> Result<Answer, Refusal>,
    ) -> Result<(Answer, Self), Refusal> {
        let sent_at = std::time::Instant::now();
        let sent_ns = crate::python_logging::monotonic_clock_now_ns();
        let answer = exchange()?;
        let returned_ns = crate::python_logging::monotonic_clock_now_ns();
        Ok((
            answer,
            Self {
                sent_at,
                sent_ns,
                returned_ns,
            },
        ))
    }
}

impl SubmissionSplit {
    /// The split of a submission with nothing to run, which never reaches the
    /// engine: no time anywhere.
    pub(super) fn of_nothing_sent() -> Self {
        Self {
            cpu_ms_through_the_submit: Some(0.0),
            gpu_wait_ms: Some(0.0),
            binding_resolution_ms: Some(0.0),
            parent_decode_ms: Some(0.0),
            parent_handled_ms: Some(0.0),
            exchanged: None,
        }
    }

    /// The round trip, on the engine's monotonic clock; none for a
    /// submission that never left.
    fn round_trip_ms(&self) -> f64 {
        self.exchanged.map_or(0.0, |exchanged| {
            milliseconds(exchanged.returned_ns.saturating_sub(exchanged.sent_ns))
        })
    }

    /// The round trip less the engine's handling: both sides' encoding, the
    /// socket or shared memory each way, the engine's parse, and the
    /// hand-offs between threads, GIL waits among them.
    pub(crate) fn wire_ms(&self) -> Option<f64> {
        Some(self.round_trip_ms() - self.parent_handled_ms?)
    }

    /// The engine's handling less its typed decode, resolution, CPU time
    /// through the submit and wait on the GPU: dispatching the op and what it
    /// does after the wait.
    pub(crate) fn parent_other_ms(&self) -> Option<f64> {
        Some(
            self.parent_handled_ms?
                - self.parent_decode_ms?
                - self.binding_resolution_ms?
                - self.cpu_ms_through_the_submit?
                - self.gpu_wait_ms?,
        )
    }

    /// How long the submission took to build, from `entered_at` to its
    /// leaving for the engine, or until now for one that never left.
    pub(crate) fn building_ms_from(&self, entered_at: std::time::Instant) -> f64 {
        let built_at = self
            .exchanged
            .map_or_else(std::time::Instant::now, |exchanged| exchanged.sent_at);
        milliseconds_between(entered_at, built_at)
    }

    /// When the submission left, on the engine's monotonic clock.
    pub(crate) fn sent_ns(&self) -> Option<u64> {
        Some(self.exchanged?.sent_ns)
    }

    /// When its answer came back, on the clock `sent_ns` reads.
    pub(crate) fn returned_ns(&self) -> Option<u64> {
        Some(self.exchanged?.returned_ns)
    }
}

/// The milliseconds from `earlier` to `later`.
fn milliseconds_between(earlier: std::time::Instant, later: std::time::Instant) -> f64 {
    later.saturating_duration_since(earlier).as_secs_f64() * 1000.0
}

/// `nanoseconds` in milliseconds.
pub(crate) fn milliseconds(nanoseconds: u64) -> f64 {
    nanoseconds as f64 / 1_000_000.0
}
