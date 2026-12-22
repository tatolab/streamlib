// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What drives a project's beat on its real clock: the beat's own timer, or the frames the device
//! of the node its clock names delivers, each frame one tick. A clock may name a presenter
//! instead: each picture it shows is then a frame, its place among the presenter's in the place
//! of the device's sequence and the time it was shown in the place of the capture.
//!
//! A timer's ticks are a pure function of pace time and the anchor they are counted from, so every
//! node reads them itself and no thread publishes each one. A device frame's tick is counted from
//! its device sequence: the frame of sequence `anchor_sequence + k` is tick `anchor_tick + k`, so
//! a frame the device drops is a tick skipped, and the beat follows the device's own rate with no
//! drift against it.
//!
//! The node writing a frame decides its tick, with the clock held, before it writes: it counts
//! the tick from the anchor, or anchors the beat past the newest tick its timer reached and the
//! newest a frame was written on, so a frame is never written on a tick already run or written,
//! as when the device starts its sequence again. The engine publishes each frame's tick as it is
//! written. When the source falls silent the timer takes over, counted on from the tick after the
//! source's last, and the next frame anchors the beat on the source again. Tick indices only ever
//! rise.
//!
//! The beat as it is driven is read off the project's clock board once, into
//! [`ProjectBeatAsItIsDriven`], and written back onto it whole; only the board holds its raw kind.

use streamlib_ipc_types::{
    PROJECT_BEAT_DRIVEN_BY_DEVICE_FRAMES, PROJECT_BEAT_DRIVEN_BY_ITS_TIMER,
    PROJECT_BEAT_DRIVEN_BY_ITS_TIMER_UNTIL_ITS_SOURCE_DELIVERS,
    PROJECT_BEAT_DRIVEN_BY_PRESENTATIONS, ProjectClockBoardBeatTick, ProjectClockBoardEntry,
    RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD,
};
use streamlib_node_schema::cast_exposed_name_to_url_safe;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    AnchoredProjectBeat, ProjectBeat, ProjectBeatAnchor, ProjectBeatTick, ProjectClockSpec,
    ticks_passed_over_between,
};

use super::project_clock::beat_of_a_published_clock;

#[cfg(test)]
mod tests;

/// How many ticks of the beat's period, or of the longest recent interval between two of the
/// source's frames when that is longer, the source may deliver nothing before the beat's timer
/// takes over.
pub const PERIODS_A_SILENT_BEAT_SOURCE_IS_WAITED_FOR: i64 = 4;

/// How many of the intervals between the source's latest frames the silence bound looks at.
pub(crate) const DEVICE_FRAME_INTERVALS_THE_SILENCE_BOUND_LOOKS_AT: usize = 8;

/// No tick, where a place holds none.
const NO_TICK: ProjectBeatTick = ProjectBeatTick {
    index: i64::MIN,
    pace_ns: i64::MIN,
};

/// Which of the ways the beat was driven, counted up each time what drives it, or where its ticks
/// are counted from, changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct ProjectBeatEpoch(pub u64);

impl ProjectBeatEpoch {
    /// The epoch after this one.
    pub fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// The frame of a source's device a beat's ticks are counted from: frame
/// `device_frame_sequence + k` is tick `tick.index + k`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFrameAnchor {
    /// The anchor frame's tick, at the frame's capture.
    pub tick: ProjectBeatTick,
    /// The anchor frame's place in its device's sequence.
    pub device_frame_sequence: u64,
}

/// What the frames of a beat's source are, which decides what the time between two of them says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramesOfABeatSource {
    /// Frames a node's device captured at the beat's own rate, their capture times jittering
    /// about it.
    CapturedByADevice,
    /// Pictures a presenter showed at its display's own rate, whatever rate the beat names, each
    /// at a refresh of the display.
    ShownByAPresenter,
}

/// What drives a project's beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrivenBy {
    /// Its own timer, counted from `anchor`; `waits_for_its_source` while the clock names a source
    /// that has not delivered, or has fallen silent.
    ItsTimer {
        anchor: ProjectBeatAnchor,
        waits_for_its_source: bool,
    },
    /// The frames of its source's device, `frames` saying what they are, counted from `anchor`:
    /// `newest` is the newest tick published, `recent` the ones before it, newest first,
    /// `i64::MIN` where none is.
    DeviceFrames {
        frames: FramesOfABeatSource,
        anchor: DeviceFrameAnchor,
        newest: ProjectBeatTick,
        recent: [ProjectBeatTick; RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD],
    },
}

/// What a wait for a tick of a device frame found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeatTickPublishedAfter {
    /// The newest tick published, later than the one waited after.
    Published(ProjectBeatTick),
    /// None later was published in the wait.
    NoneYet,
    /// Device frames no longer drive the beat.
    DeviceFramesNoLongerDriveTheBeat,
}

/// The project's beat as what drives it now drives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectBeatAsItIsDriven {
    /// Raised each time `driven_by`, or where it counts ticks from, changes.
    pub epoch: ProjectBeatEpoch,
    /// The beat's rate: the timer's, and the rate a source's frames are expected at.
    pub beat: ProjectBeat,
    /// What drives it.
    pub driven_by: DrivenBy,
}

impl ProjectBeatAsItIsDriven {
    /// Its own timer at `beat`, counted from pace time zero: a beat no source ever drove.
    pub fn by_its_timer_from_pace_time_zero(beat: ProjectBeat) -> Self {
        Self {
            epoch: ProjectBeatEpoch::default(),
            beat,
            driven_by: DrivenBy::ItsTimer {
                anchor: ProjectBeatAnchor::PACE_TIME_ZERO,
                waits_for_its_source: false,
            },
        }
    }

    /// The beat a project clock board carries.
    pub fn read_off_the_board(published: &ProjectClockBoardEntry) -> Self {
        let tick = |board_tick: ProjectClockBoardBeatTick| ProjectBeatTick {
            index: board_tick.index,
            pace_ns: board_tick.pace_ns,
        };
        let frames_driving_it = match published.beat_source_kind {
            PROJECT_BEAT_DRIVEN_BY_DEVICE_FRAMES => Some(FramesOfABeatSource::CapturedByADevice),
            PROJECT_BEAT_DRIVEN_BY_PRESENTATIONS => Some(FramesOfABeatSource::ShownByAPresenter),
            _ => None,
        };
        let driven_by = if let Some(frames) = frames_driving_it {
            DrivenBy::DeviceFrames {
                frames,
                anchor: DeviceFrameAnchor {
                    tick: ProjectBeatTick {
                        index: published.beat_anchor_tick_index,
                        pace_ns: published.beat_anchor_pace_ns,
                    },
                    device_frame_sequence: published.beat_anchor_device_frame_sequence,
                },
                newest: tick(published.newest_beat_tick),
                recent: published.recent_beat_ticks.map(tick),
            }
        } else {
            DrivenBy::ItsTimer {
                anchor: ProjectBeatAnchor {
                    tick_index: published.beat_anchor_tick_index,
                    pace_ns: published.beat_anchor_pace_ns,
                },
                waits_for_its_source: published.beat_source_kind
                    == PROJECT_BEAT_DRIVEN_BY_ITS_TIMER_UNTIL_ITS_SOURCE_DELIVERS,
            }
        };
        Self {
            epoch: ProjectBeatEpoch(published.beat_source_epoch),
            beat: beat_of_a_published_clock(published),
            driven_by,
        }
    }

    /// `published` carrying this beat in place of the one it carried, its rate left as it is.
    pub fn written_onto_the_board(
        &self,
        published: ProjectClockBoardEntry,
    ) -> ProjectClockBoardEntry {
        let board_tick = |tick: ProjectBeatTick| ProjectClockBoardBeatTick {
            index: tick.index,
            pace_ns: tick.pace_ns,
        };
        let with_its_epoch = ProjectClockBoardEntry {
            beat_source_epoch: self.epoch.0,
            ..published
        };
        match self.driven_by {
            DrivenBy::ItsTimer {
                anchor,
                waits_for_its_source,
            } => ProjectClockBoardEntry {
                beat_source_kind: if waits_for_its_source {
                    PROJECT_BEAT_DRIVEN_BY_ITS_TIMER_UNTIL_ITS_SOURCE_DELIVERS
                } else {
                    PROJECT_BEAT_DRIVEN_BY_ITS_TIMER
                },
                beat_anchor_tick_index: anchor.tick_index,
                beat_anchor_pace_ns: anchor.pace_ns,
                beat_anchor_device_frame_sequence: 0,
                recent_beat_ticks: [ProjectClockBoardBeatTick::NONE;
                    RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD],
                ..with_its_epoch
            },
            DrivenBy::DeviceFrames {
                frames,
                anchor,
                newest,
                recent,
            } => ProjectClockBoardEntry {
                beat_source_kind: match frames {
                    FramesOfABeatSource::CapturedByADevice => PROJECT_BEAT_DRIVEN_BY_DEVICE_FRAMES,
                    FramesOfABeatSource::ShownByAPresenter => PROJECT_BEAT_DRIVEN_BY_PRESENTATIONS,
                },
                beat_anchor_tick_index: anchor.tick.index,
                beat_anchor_pace_ns: anchor.tick.pace_ns,
                beat_anchor_device_frame_sequence: anchor.device_frame_sequence,
                newest_beat_tick: board_tick(newest),
                recent_beat_ticks: recent.map(board_tick),
                ..with_its_epoch
            },
        }
    }

    /// The newest tick a device frame brought, once it is later than `after`.
    pub fn beat_tick_published_after(&self, after: Option<i64>) -> BeatTickPublishedAfter {
        match self.driven_by {
            DrivenBy::DeviceFrames { newest, .. }
                if after.is_none_or(|after| newest.index > after) =>
            {
                BeatTickPublishedAfter::Published(newest)
            }
            DrivenBy::DeviceFrames { .. } => BeatTickPublishedAfter::NoneYet,
            DrivenBy::ItsTimer { .. } => BeatTickPublishedAfter::DeviceFramesNoLongerDriveTheBeat,
        }
    }

    /// Whether it names a source whose device frames drive it: they drive it now, or its timer
    /// waits for them.
    pub fn names_a_beat_source(&self) -> bool {
        match self.driven_by {
            DrivenBy::DeviceFrames { .. } => true,
            DrivenBy::ItsTimer {
                waits_for_its_source,
                ..
            } => waits_for_its_source,
        }
    }

    /// Whether the frames of its source drive it.
    pub fn is_driven_by_device_frames(&self) -> bool {
        matches!(self.driven_by, DrivenBy::DeviceFrames { .. })
    }

    /// What the frames driving it are; `None` while its timer drives it.
    pub fn frames_driving_it(&self) -> Option<FramesOfABeatSource> {
        match self.driven_by {
            DrivenBy::DeviceFrames { frames, .. } => Some(frames),
            DrivenBy::ItsTimer { .. } => None,
        }
    }

    /// The beat counted from where it is counted from now: the timer's anchor, or the anchor frame
    /// of its source's device, its later ticks placed by the beat's rate.
    pub fn anchored_beat(&self) -> AnchoredProjectBeat {
        AnchoredProjectBeat {
            beat: self.beat,
            anchor: match self.driven_by {
                DrivenBy::ItsTimer { anchor, .. } => anchor,
                DrivenBy::DeviceFrames { anchor, .. } => ProjectBeatAnchor {
                    tick_index: anchor.tick.index,
                    pace_ns: anchor.tick.pace_ns,
                },
            },
        }
    }

    /// The newest tick of the beat by pace time `pace_now_ns`: the timer's, or the newest a device
    /// frame brought.
    pub fn current_tick_index(&self, pace_now_ns: i64) -> i64 {
        match self.driven_by {
            DrivenBy::ItsTimer { .. } => self.anchored_beat().tick_at(pace_now_ns).index,
            DrivenBy::DeviceFrames { newest, .. } => newest.index,
        }
    }

    /// The pace time tick `index` falls at: on the timer, where it counts it; on device frames,
    /// the capture of the frame published as it, or, for a tick older than the ones kept, the
    /// newest's less the beat's period for each tick between.
    pub fn pace_ns_of_tick(&self, index: i64) -> i64 {
        match self.driven_by {
            DrivenBy::ItsTimer { .. } => self.anchored_beat().pace_ns_of_tick(index),
            DrivenBy::DeviceFrames { newest, recent, .. } => std::iter::once(&newest)
                .chain(recent.iter())
                .find(|tick| tick.index == index)
                .map_or_else(
                    || {
                        newest.pace_ns.saturating_sub(
                            newest
                                .index
                                .saturating_sub(index)
                                .saturating_mul(self.beat.period_ns_rounded()),
                        )
                    },
                    |tick| tick.pace_ns,
                ),
        }
    }

    /// This beat driven from `anchor` on by a source's frames, captured by a device or shown by a
    /// presenter as `frames` says, a new epoch. Ticks published already are kept, so a frame
    /// written before the anchor is still published; from the timer, the newest tick is the one
    /// before the anchor's, where the timer stood.
    pub fn anchored_on_a_device_frame(
        &self,
        frames: FramesOfABeatSource,
        anchor: DeviceFrameAnchor,
    ) -> Self {
        let (newest, recent) = match self.driven_by {
            DrivenBy::DeviceFrames { newest, recent, .. } => (newest, recent),
            DrivenBy::ItsTimer { .. } => {
                let index = anchor.tick.index.saturating_sub(1);
                (
                    ProjectBeatTick {
                        index,
                        pace_ns: self.anchored_beat().pace_ns_of_tick(index),
                    },
                    [NO_TICK; RECENT_BEAT_TICKS_ON_A_PROJECT_CLOCK_BOARD],
                )
            }
        };
        Self {
            epoch: self.epoch.next(),
            beat: self.beat,
            driven_by: DrivenBy::DeviceFrames {
                frames,
                anchor,
                newest,
                recent,
            },
        }
    }

    /// This beat with `tick`, a frame's, the newest published; `None` unless device frames drive
    /// it and `tick` is newer than the newest published.
    pub fn with_the_tick_of_a_device_frame_published(&self, tick: ProjectBeatTick) -> Option<Self> {
        let DrivenBy::DeviceFrames {
            frames,
            anchor,
            newest,
            mut recent,
        } = self.driven_by
        else {
            return None;
        };
        if tick.index <= newest.index {
            return None;
        }
        recent.rotate_right(1);
        recent[0] = newest;
        Some(Self {
            driven_by: DrivenBy::DeviceFrames {
                frames,
                anchor,
                newest: tick,
                recent,
            },
            ..*self
        })
    }

    /// This beat, whose source fell silent, with its timer driving it from pace time
    /// `pace_now_ns` on, counted from the tick after the newest frame published or
    /// `newest_written`, whichever is later, a new epoch; `None` unless device frames drive it.
    pub fn handed_to_its_timer_after_its_source_fell_silent(
        &self,
        newest_written: Option<ProjectBeatTick>,
        pace_now_ns: i64,
    ) -> Option<Self> {
        let DrivenBy::DeviceFrames { newest, .. } = self.driven_by else {
            return None;
        };
        let last = newest_written
            .filter(|written| written.index > newest.index)
            .unwrap_or(newest);
        Some(Self {
            epoch: self.epoch.next(),
            beat: self.beat,
            driven_by: DrivenBy::ItsTimer {
                anchor: ProjectBeatAnchor {
                    tick_index: last.index.saturating_add(1),
                    pace_ns: pace_now_ns.max(last.pace_ns.saturating_add(1)),
                },
                waits_for_its_source: true,
            },
        })
    }
}

/// `published`, the clock `spec` names as it starts, with what drives its beat: its timer from
/// pace time zero, waiting for the source the spec names, if it names one.
pub(crate) fn published_with_what_drives_its_beat(
    published: ProjectClockBoardEntry,
    spec: &ProjectClockSpec,
) -> ProjectClockBoardEntry {
    ProjectBeatAsItIsDriven {
        epoch: ProjectBeatEpoch::default(),
        beat: beat_of_a_published_clock(&published),
        driven_by: DrivenBy::ItsTimer {
            anchor: ProjectBeatAnchor::PACE_TIME_ZERO,
            waits_for_its_source: spec.beat_source().is_some(),
        },
    }
    .written_onto_the_board(published)
}

/// The name a clock gives its beat source, cast as links cast node names, to compare with each
/// node's name in turn.
pub struct BeatSourceNameCast {
    cast: Option<String>,
}

impl BeatSourceNameCast {
    /// The cast of `node_name`, the node name a clock's beat source gives.
    pub fn of(node_name: &str) -> Self {
        Self {
            cast: cast_exposed_name_to_url_safe(node_name)
                .ok()
                .map(std::borrow::Cow::into_owned),
        }
    }

    /// Whether it names the node shown as `display_name`.
    pub fn names_the_node(&self, display_name: &str) -> bool {
        self.cast.as_deref().is_some_and(|cast| {
            cast_exposed_name_to_url_safe(display_name)
                .is_ok_and(|display_cast| display_cast == cast)
        })
    }
}

/// One frame a beat source's device delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFrameOfABeatSource {
    /// Its place in the device's sequence of frames, counting the frames the device dropped.
    pub sequence: u64,
    /// When it was captured, on the project's pace time, in nanoseconds.
    pub capture_pace_ns: i64,
}

/// The tick a device frame is written on, and how it was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceFrameTick {
    /// Counted from the beat's anchor by the frame's device sequence.
    CountedFromItsAnchor(ProjectBeatTick),
    /// The frame anchors the beat: device frames drive it from this frame on.
    AnchorsTheBeat(DeviceFrameAnchor),
}

impl DeviceFrameTick {
    /// The tick the frame is written on.
    pub fn tick(&self) -> ProjectBeatTick {
        match self {
            Self::CountedFromItsAnchor(tick) => *tick,
            Self::AnchorsTheBeat(anchor) => anchor.tick,
        }
    }
}

/// Whose device's frames the anchor a frame's tick may be counted from was set by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhoseFramesTheAnchorCounts {
    /// The device of the frame's own node, whose sequence goes on from it.
    TheFramesOwnDevice,
    /// Another node's device, whose sequence says nothing of this frame's.
    AnotherDevice,
}

/// The tick `frame` is written on, the beat driven as `driven` at pace time `pace_now_ns`, the
/// newest frame written on `newest_written`, the anchor counting `whose_frames` frames: counted
/// from the anchor while device frames drive the beat, the anchor counts the frame's own device's
/// frames, and that tick is later than every tick written or published; otherwise anchoring the
/// beat past them, and past the newest tick the timer has reached. A tick's pace time is its
/// frame's capture, kept after the newest written.
pub fn the_tick_a_device_frame_is_written_on(
    driven: &ProjectBeatAsItIsDriven,
    newest_written: Option<ProjectBeatTick>,
    frame: DeviceFrameOfABeatSource,
    whose_frames: WhoseFramesTheAnchorCounts,
    pace_now_ns: i64,
) -> DeviceFrameTick {
    let pace_ns = newest_written.map_or(frame.capture_pace_ns, |written| {
        frame.capture_pace_ns.max(written.pace_ns.saturating_add(1))
    });
    let after_every_tick_written =
        newest_written.map_or(i64::MIN, |written| written.index.saturating_add(1));
    let anchor_at = |index: i64| {
        DeviceFrameTick::AnchorsTheBeat(DeviceFrameAnchor {
            tick: ProjectBeatTick { index, pace_ns },
            device_frame_sequence: frame.sequence,
        })
    };
    match driven.driven_by {
        DrivenBy::DeviceFrames { anchor, newest, .. } => {
            let earliest = after_every_tick_written.max(newest.index.saturating_add(1));
            let counted = (whose_frames == WhoseFramesTheAnchorCounts::TheFramesOwnDevice)
                .then_some(frame.sequence)
                .and_then(|sequence| sequence.checked_sub(anchor.device_frame_sequence))
                .and_then(|frames_after_the_anchor| i64::try_from(frames_after_the_anchor).ok())
                .map(|frames_after_the_anchor| {
                    anchor.tick.index.saturating_add(frames_after_the_anchor)
                });
            match counted {
                Some(index) if index >= earliest => {
                    DeviceFrameTick::CountedFromItsAnchor(ProjectBeatTick { index, pace_ns })
                }
                _ => anchor_at(earliest),
            }
        }
        DrivenBy::ItsTimer { .. } => anchor_at(
            after_every_tick_written.max(driven.current_tick_index(pace_now_ns).saturating_add(1)),
        ),
    }
}

/// The ticks a run on `tick`, of a frame found as `frame_tick`, passes over after the newest frame
/// written on `newest_written`: the frames the device dropped between them. An anchoring frame
/// passes over none.
pub(crate) fn ticks_a_device_frame_passes_over(
    newest_written: Option<ProjectBeatTick>,
    frame_tick: DeviceFrameTick,
) -> u64 {
    match (newest_written, frame_tick) {
        (Some(written), DeviceFrameTick::CountedFromItsAnchor(tick)) => {
            ticks_passed_over_between(written.index, tick.index)
        }
        _ => 0,
    }
}

/// The captures of a beat source's latest frames, for how long it may fall silent.
#[derive(Debug, Clone, Default)]
pub struct DeviceFrameCapturesOfABeatSource {
    newest_capture_pace_ns: Option<i64>,
    latest_intervals_ns: [i64; DEVICE_FRAME_INTERVALS_THE_SILENCE_BOUND_LOOKS_AT],
    next_interval_place: usize,
}

impl DeviceFrameCapturesOfABeatSource {
    /// Note a frame captured at pace time `capture_pace_ns`.
    pub fn note_a_frame_captured_at(&mut self, capture_pace_ns: i64) {
        if let Some(newest) = self.newest_capture_pace_ns {
            self.latest_intervals_ns[self.next_interval_place] =
                capture_pace_ns.saturating_sub(newest).max(0);
            self.next_interval_place =
                (self.next_interval_place + 1) % DEVICE_FRAME_INTERVALS_THE_SILENCE_BOUND_LOOKS_AT;
        }
        self.newest_capture_pace_ns = Some(capture_pace_ns);
    }

    /// Forget the frames noted, as the source fell silent.
    pub fn forget(&mut self) {
        *self = Self::default();
    }

    /// How long the source may deliver nothing before the beat's timer takes over, on `beat`:
    /// [`PERIODS_A_SILENT_BEAT_SOURCE_IS_WAITED_FOR`] times the longer of the beat's period and
    /// the longest interval between its latest frames.
    pub fn silence_bound_ns(&self, beat: ProjectBeat) -> i64 {
        let longest_interval_ns = self.latest_intervals_ns.iter().copied().max().unwrap_or(0);
        beat.period_ns_rounded()
            .max(longest_interval_ns)
            .saturating_mul(PERIODS_A_SILENT_BEAT_SOURCE_IS_WAITED_FOR)
    }
}
