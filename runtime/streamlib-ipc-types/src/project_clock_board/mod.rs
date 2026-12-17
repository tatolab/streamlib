// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use iceoryx2::prelude::*;

/// The key of the one entry on a project's clock blackboard.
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
    /// The key of the board's one entry, the project clock.
    pub const PROJECT_CLOCK: Self = Self { entry_index: 0 };
}

/// [`ProjectClockBoardEntry::mode`] for a project on the machine's monotonic clock.
pub const PROJECT_CLOCK_BOARD_MODE_REAL: u32 = 0;

/// [`ProjectClockBoardEntry::mode`] for a project whose time runs at a scale of
/// the machine's monotonic clock.
pub const PROJECT_CLOCK_BOARD_MODE_SCALED: u32 = 1;

/// [`ProjectClockBoardEntry::mode`] for a project whose time advances in steps.
pub const PROJECT_CLOCK_BOARD_MODE_STEPPED: u32 = 2;

/// A project's clock as its engine last wrote it, copied whole by every reader.
///
/// The clock's pace time is `base_ns + scale × (machine monotonic now − anchor_ns)` when
/// scaled, `base_ns + step_index × step_ns` when stepped, and the machine's monotonic now when
/// real; all are in the machine's monotonic epoch, and every node's scheduling runs on it.
/// Project time is `held_at_project_ns` while `time_is_held`, and the pace time less
/// `project_ns_behind_the_pace` otherwise. The two `f64` fields travel as their IEEE-754 bits.
///
/// The project's beat is `beat_frames` ticks every `beat_per_seconds` seconds of pace time,
/// counted from pace time zero; both are zero on an entry that names none, read as 60/1.
///
/// Within the open step, a continuous node at depth `d` among the continuous nodes of the
/// project's graph runs once `wave_open` is at least `d`, so upstream nodes run before the nodes
/// they feed. Opening a step sets it to zero.
///
/// Pinned under a type name of its own that no build before the waves used, so a helper and an
/// engine that disagree about those bytes are refused the board rather than share it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ZeroCopySend)]
#[type_name("ProjectClockBoardEntryWithItsWaves")]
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
    /// Project time while it is held, in nanoseconds; zero unless held.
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
    /// Always zero; keeps the entry a multiple of 8 bytes.
    pub reserved: u32,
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

#[cfg(test)]
mod tests;
