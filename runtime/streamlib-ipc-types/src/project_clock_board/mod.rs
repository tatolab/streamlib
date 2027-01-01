// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2::prelude::*;

/// The key of an entry on a project's clock blackboard.
///
/// Pinned under its own iceoryx2 type name: the engine creates the board and
/// every helper of the project opens it, and both must present the same key type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, ZeroCopySend)]
#[type_name("ProjectClockBoardKey")]
#[repr(C)]
pub struct ProjectClockBoardKey {
    entry_index: u32,
}

impl ProjectClockBoardKey {
    /// The key of the board's entry holding the project clock.
    pub const PROJECT_CLOCK: Self = Self { entry_index: 0 };
    /// The key of the board's entry holding the project's render submissions.
    pub const RENDER_SUBMISSIONS: Self = Self { entry_index: 1 };
    /// The key of the board's entry holding whether the project is recorded.
    pub const PERFORMANCE_RECORDING: Self = Self { entry_index: 2 };
}

/// [`ProjectClockBoardEntry::mode`] for a project on the machine's monotonic clock.
pub const PROJECT_CLOCK_BOARD_MODE_REAL: u32 = 0;

/// [`ProjectClockBoardEntry::mode`] for a project whose time runs at a scale of
/// the machine's monotonic clock.
pub const PROJECT_CLOCK_BOARD_MODE_SCALED: u32 = 1;

/// [`ProjectClockBoardEntry::mode`] for a project whose time advances in steps.
pub const PROJECT_CLOCK_BOARD_MODE_STEPPED: u32 = 2;

/// [`ProjectClockBoardEntry::beat_source_kind`] for a beat its own timer drives, its clock naming
/// no source.
pub const PROJECT_BEAT_DRIVEN_BY_ITS_TIMER: u32 = 0;

/// [`ProjectClockBoardEntry::beat_source_kind`] for a beat its own timer drives until the source
/// its clock names delivers a frame: before the first, and after the source fell silent.
pub const PROJECT_BEAT_DRIVEN_BY_ITS_TIMER_UNTIL_ITS_SOURCE_DELIVERS: u32 = 1;

/// [`ProjectClockBoardEntry::beat_source_kind`] for a beat the frames of its source's device
/// drive, each frame one tick, which the engine publishes as it arrives.
pub const PROJECT_BEAT_DRIVEN_BY_DEVICE_FRAMES: u32 = 2;

/// [`ProjectClockBoardEntry::beat_source_kind`] for a beat the pictures a presenter shows drive,
/// each presentation one tick, published and counted as a device's frames are.
pub const PROJECT_BEAT_DRIVEN_BY_PRESENTATIONS: u32 = 3;

/// How many of the ticks it published last a board keeps beside the newest.
pub const RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD: usize = 8;

/// One tick of a project's beat on its clock board: its index and the pace time it falls at, in
/// nanoseconds. A place that holds no tick holds `i64::MIN` in both.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ZeroCopySend)]
#[type_name("ProjectClockBoardBeatTick")]
#[repr(C)]
pub struct ProjectClockBoardBeatTick {
    pub index: i64,
    pub pace_ns: i64,
}

impl ProjectClockBoardBeatTick {
    /// A place that holds no tick.
    pub const NONE: Self = Self {
        index: i64::MIN,
        pace_ns: i64::MIN,
    };
}

impl Default for ProjectClockBoardBeatTick {
    fn default() -> Self {
        Self::NONE
    }
}

/// A project's clock as its engine last wrote it, copied whole by every reader.
///
/// The clock's pace time is `base_ns + scale × (machine monotonic now − anchor_ns)` when
/// scaled, `base_ns + step_index × step_ns` when stepped, and the machine's monotonic now when
/// real; all are in the machine's monotonic epoch, and every node's scheduling runs on it.
/// Project time is `held_at_project_ns` while `time_is_held`, and the pace time less
/// `project_ns_behind_the_pace` otherwise. The two `f64` fields travel as their IEEE-754 bits.
///
/// The project's beat is `beat_frames` ticks every `beat_per_seconds` seconds of pace time,
/// counted from tick `beat_anchor_tick_index` at pace time `beat_anchor_pace_ns`, zero and zero
/// from the project's start; both rate fields are zero on an entry that names none, read as 60/1.
/// While `beat_source_kind` is [`PROJECT_BEAT_DRIVEN_BY_DEVICE_FRAMES`] or
/// [`PROJECT_BEAT_DRIVEN_BY_PRESENTATIONS`], the beat's ticks are the
/// frames its source delivers instead: the frame of device sequence
/// `beat_anchor_device_frame_sequence + k` is tick `beat_anchor_tick_index + k`, and
/// `newest_beat_tick` is the newest tick published, the ones before it in `recent_beat_ticks`,
/// newest first. `beat_source_epoch`
/// rises each time what drives the beat, or where it is counted from, changes.
///
/// Within the open step, a continuous node at depth `d` among the continuous nodes of the
/// project's graph runs once `wave_open` is at least `d`, so upstream nodes run before the nodes
/// they feed. Opening a step sets it to zero.
///
/// Pinned under a type name of its own that no build before the beat source used, so a helper and an
/// engine that disagree about those bytes are refused the board rather than share it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ProjectClockBoardEntryWithItsBeatSource")]
#[repr(C)]
pub struct ProjectClockBoardEntry {
    /// One of the `PROJECT_CLOCK_BOARD_MODE_*` values.
    pub mode: u32,
    /// One once a stepped clock opened its first step, zero before and unless stepped.
    pub a_step_is_open: u32,
    /// The step open now; zero unless a step is open.
    pub step_index: u64,
    /// Project nanoseconds per step; zero unless the clock steps.
    pub step_ns: u64,
    /// Project time at the anchor, in nanoseconds.
    pub base_ns: i64,
    /// The machine monotonic reading `base_ns` was taken at, in nanoseconds.
    pub anchor_ns: i64,
    /// Project seconds per machine second, as `f64::to_bits`.
    pub scale_f64_bits: u64,
    /// Steps paced to this multiple of real time, as `f64::to_bits`; zero when unpaced.
    pub pace_f64_bits: u64,
    /// Project time while it is held, in nanoseconds; afterwards where it last was, zero before
    /// any hold.
    pub held_at_project_ns: i64,
    /// How far project time runs behind the pace time: the pace time that passed while comp
    /// time was held, in nanoseconds.
    pub project_ns_behind_the_pace: i64,
    /// One while project time is held, zero otherwise.
    pub time_is_held: u32,
    /// One while the engine is about to replace this entry with one taken at a machine time it
    /// reads after marking it, zero otherwise; a reader waits for the replacement rather than
    /// read a machine time against this entry that the replacement may already lie behind.
    pub about_to_be_replaced: u32,
    /// Ticks of the project's beat every `beat_per_seconds` seconds.
    pub beat_frames: u32,
    /// Seconds `beat_frames` ticks take.
    pub beat_per_seconds: u32,
    /// The deepest continuous nodes that may run in the open step; zero unless a step is open.
    pub wave_open: u32,
    /// What drives the beat: one of the `PROJECT_BEAT_DRIVEN_BY_*` values.
    pub beat_source_kind: u32,
    /// Raised each time what drives the beat, or where its ticks are counted from, changes.
    pub beat_source_epoch: u64,
    /// The tick the beat's ticks are counted from.
    pub beat_anchor_tick_index: i64,
    /// The pace time the beat's timer puts that tick at, in nanoseconds.
    pub beat_anchor_pace_ns: i64,
    /// The device sequence of the source's frame that is the anchor's tick, while device frames
    /// drive the beat; zero otherwise.
    pub beat_anchor_device_frame_sequence: u64,
    /// The newest tick of a device frame published, at its frame's capture; meaningful while
    /// device frames drive the beat.
    pub newest_beat_tick: ProjectClockBoardBeatTick,
    /// Ticks the source's device skipped, by gaps in its frames' sequence, since the project began.
    pub beat_ticks_the_source_skipped: u64,
    /// How many times the source fell silent and the beat's timer took over.
    pub beat_source_fallbacks: u64,
    /// The ticks published before the newest, newest first.
    pub recent_beat_ticks: [ProjectClockBoardBeatTick; RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD],
}

impl ProjectClockBoardEntry {
    /// Whether project time is held.
    pub fn project_time_is_held(&self) -> bool {
        self.time_is_held != 0
    }

    /// Whether the engine is about to replace this entry.
    pub fn is_about_to_be_replaced(&self) -> bool {
        self.about_to_be_replaced != 0
    }
}

/// The GPU submissions of a project's renders, the frame program ticks its nodes run, as its
/// engine last wrote them, copied whole by every reader; all zero before the first. Every time
/// is a reading of the machine's monotonic clock, in nanoseconds.
///
/// A node that also runs work on the GPU outside the engine's queues reads it to run that work
/// while the GPU is free of the renders: from `gpu_free_of_the_renders_at_machine_ns` until about
/// `newest_submitted_at_machine_ns + newest_render_cadence_ns`, when the next is due.
///
/// Pinned under a type name of its own, so a helper and an engine that disagree about its bytes
/// are refused the entry rather than share it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ProjectRenderSubmissionsBoardEntry")]
#[repr(C)]
pub struct ProjectRenderSubmissionsBoardEntry {
    /// How many render submissions the engine published.
    pub submissions_published: u64,
    /// When the newest went to the GPU's queue.
    pub newest_submitted_at_machine_ns: i64,
    /// How long after the same render's submission before it the newest went; zero for a
    /// render's first.
    pub newest_render_cadence_ns: i64,
    /// How long the GPU is expected to take on the newest: the GPU's time on the latest
    /// submission of the same render whose times came back, zero before any did.
    pub newest_gpu_execution_ns: i64,
    /// When the GPU is expected to have finished every render submission published: each
    /// taking its expected time from when it went to the queue, or from when the one before it
    /// was expected to finish where that is later.
    pub gpu_free_of_the_renders_at_machine_ns: i64,
    /// The frames of the newest's render still on the GPU when it went, the newest included.
    pub frames_in_flight_at_the_newest: u32,
    /// Zero; keeps the entry free of padding.
    pub reserved: u32,
}

/// Whether a performance recording of the project is under way, as its engine last wrote it.
///
/// Pinned under a type name of its own, so a helper and an engine that disagree about its bytes
/// are refused the entry rather than share it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ProjectPerformanceRecordingBoardEntry")]
#[repr(C)]
pub struct ProjectPerformanceRecordingBoardEntry {
    /// One while the project is recorded, zero otherwise.
    pub a_recording_is_under_way: u32,
}

#[cfg(test)]
mod tests;
