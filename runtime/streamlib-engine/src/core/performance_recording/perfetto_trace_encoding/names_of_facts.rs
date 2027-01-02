// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::performance_recording::work_counted_in_a_pass::CountOfAPass;

/// The names of a run's facts, in Perfetto's query language read as `debug.<name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::core::performance_recording) enum FactName {
    Tick,
    TickCounts,
    BeatEpoch,
    ThreadProcessorTimeNs,
    Node,
    ProjectId,
    ProjectName,
    CompName,
    BeatFrames,
    BeatPerSeconds,
    GraphicsDevice,
    GraphicsDriver,
    RuntimeVersion,
    EventsRecorded,
    EventsLost,
    EndedBecause,
    GraphicsClockOffByAtMostNs,
    Submission,
    /// How long the call that handed a submission to the card took.
    TookNs,
    /// Of a request to the engine.
    Bytes,
    WaitedForItsTurnNs,
    AnsweredAfterNs,
    MovedByAtMostNs,
    /// Of a shader build that was under way as the recording began.
    BeganBeforeTheRecordingNs,
    /// On a shader build that was under way as the recording ended.
    Unfinished,
    Raised,
    ItsProcessDied,
    Channel,
    Input,
    Messages,
    Level,
    Target,
    Author,
    AuthorKind,
    CoreItBeganOn,
    CoreItEndedOn,
    ThreadsOnCores,
    CountsGraphicsWork,
    /// What a pass on the graphics card drew, as a JSON array of the names its node calls it by.
    WhatItDraws,
    /// Of the work of a pass on the graphics card.
    Counted(CountOfAPass),
}

impl FactName {
    pub(in crate::core::performance_recording) fn words(self) -> &'static str {
        match self {
            Self::Tick => "tick",
            Self::TickCounts => "tick_counts",
            Self::BeatEpoch => "beat_epoch",
            Self::ThreadProcessorTimeNs => "thread_processor_time_ns",
            Self::Node => "node",
            Self::ProjectId => "project_id",
            Self::ProjectName => "project_name",
            Self::CompName => "comp_name",
            Self::BeatFrames => "beat_frames",
            Self::BeatPerSeconds => "beat_per_seconds",
            Self::GraphicsDevice => "graphics_device",
            Self::GraphicsDriver => "graphics_driver",
            Self::RuntimeVersion => "runtime_version",
            Self::EventsRecorded => "events_recorded",
            Self::EventsLost => "events_lost",
            Self::EndedBecause => "ended_because",
            Self::GraphicsClockOffByAtMostNs => "graphics_clock_off_by_at_most_ns",
            Self::Submission => "submission",
            Self::TookNs => "took_ns",
            Self::Bytes => "bytes",
            Self::WaitedForItsTurnNs => "waited_for_its_turn_ns",
            Self::AnsweredAfterNs => "answered_after_ns",
            Self::MovedByAtMostNs => "moved_by_at_most_ns",
            Self::BeganBeforeTheRecordingNs => "began_before_the_recording_ns",
            Self::Unfinished => "unfinished",
            Self::Raised => "raised",
            Self::ItsProcessDied => "its_process_died",
            Self::Channel => "channel",
            Self::Input => "input",
            Self::Messages => "messages",
            Self::Level => "level",
            Self::Target => "target",
            Self::Author => "author",
            Self::AuthorKind => "author_kind",
            Self::CoreItBeganOn => "core_it_began_on",
            Self::CoreItEndedOn => "core_it_ended_on",
            Self::ThreadsOnCores => "threads_on_cores",
            Self::CountsGraphicsWork => "counts_graphics_work",
            Self::WhatItDraws => "what_it_draws",
            Self::Counted(count) => count.words(),
        }
    }
}
