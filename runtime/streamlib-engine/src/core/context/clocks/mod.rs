// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The audio clock, the project clock and the rule a capture stamps its frames under.

pub(super) mod audio_clock;
mod notes_counted_for_waiters;
pub(super) mod project_beat_driven_by_its_source;
pub(super) mod project_clock;
pub(super) mod video_capture_instant_resolver;
