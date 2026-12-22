// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A project clock whose beat the frames of a node's device may drive: the node its beat source
//! resolves to, each frame that node writes on the tick it decides with the clock held, the
//! reports of those frames its step coordinator publishes the ticks of, and the publishes each
//! continuous node on the beat waits on.

use std::collections::VecDeque;
use std::time::Duration;

use parking_lot::{Condvar, Mutex, MutexGuard, RwLock};
use streamlib_runtime_client_contract::local_api_wire_contract::ticks_passed_over_between;

use super::super::notes_counted_for_waiters::NotesCountedForWaiters;
use super::super::project_beat_driven_by_its_source::{
    BeatTickPublishedAfter, DeviceFrameOfABeatSource, DeviceFrameTick, DrivenBy,
    FramesOfABeatSource, ProjectBeatAsItIsDriven, WhoseFramesTheAnchorCounts,
    the_tick_a_device_frame_is_written_on, ticks_a_device_frame_passes_over,
};
use super::presentations_driving_the_beat::PresenterDrivingTheBeat;
use super::{
    ProjectBeatTick, ProjectClock, machine_monotonic_now_ns, pace_time_ns_on_a_published_clock,
};
use crate::core::execution::continuous_schedule::{TickOfARun, WhatTheTickCounts, run_on_a_tick};

/// The most device frame reports a clock keeps for its coordinator; an older one is dropped,
/// as a frame whose tick a newer one passes over.
const DEVICE_FRAME_REPORTS_KEPT_FOR_THE_COORDINATOR: usize = 16;

/// A frame written on the project's beat, for its coordinator to publish the tick of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceFrameReport {
    /// The tick the frame was written on, and how it was found.
    pub frame_tick: DeviceFrameTick,
}

/// What a project clock holds of the frames that may drive its beat.
#[derive(Default)]
pub(super) struct DeviceFramesDrivingTheBeatOfAProjectClock {
    /// The node run id of the node the clock's beat source resolves to, in this process.
    beat_source_node_run_id: RwLock<Option<String>>,
    /// The newest tick a frame was written on; held while a frame is written.
    pub(super) newest_written: Mutex<Option<ProjectBeatTick>>,
    /// The node run id of the node whose frame set the beat's anchor, so only its device's
    /// sequence is counted from it; read and written only while `newest_written` is held.
    node_run_id_whose_frame_anchors_the_beat: Mutex<Option<String>>,
    /// The report of the frame a helper-placed source was told the tick of and has not yet said
    /// it wrote.
    report_awaiting_its_helpers_write: Mutex<Option<DeviceFrameReport>>,
    /// The presenter whose pictures drive the beat, or did last, on a clock that names a
    /// presenter; read and written only while `newest_written` is held.
    pub(super) presenter: Mutex<Option<PresenterDrivingTheBeat>>,
    reports_not_taken: Mutex<VecDeque<DeviceFrameReport>>,
    a_report_arrived: Condvar,
    beat_publishes: NotesCountedForWaiters,
}

/// A project clock's device frame writes held off, so no frame is written meanwhile.
pub struct DeviceFrameWritesHeldOff<'clock> {
    newest_written: MutexGuard<'clock, Option<ProjectBeatTick>>,
}

impl ProjectClock {
    /// Whether this clock names a node whose device frames drive its beat, or a presenter whose
    /// pictures do.
    pub fn names_a_beat_source(&self) -> bool {
        self.spec.read().beat_source().is_some()
    }

    /// Note the node run id of the node this clock's beat source resolves to now, `None` for
    /// none in this process.
    pub(crate) fn note_the_node_its_beat_source_resolves_to(&self, node_run_id: Option<&str>) {
        if self
            .device_frames_driving_the_beat
            .beat_source_node_run_id
            .read()
            .as_deref()
            != node_run_id
        {
            *self
                .device_frames_driving_the_beat
                .beat_source_node_run_id
                .write() = node_run_id.map(str::to_owned);
        }
    }

    /// Whether this clock's beat source resolves to the node `node_run_id` now.
    pub fn its_beat_source_is_the_node(&self, node_run_id: &str) -> bool {
        self.device_frames_driving_the_beat
            .beat_source_node_run_id
            .read()
            .as_deref()
            == Some(node_run_id)
    }

    /// The project's beat as what drives it now drives it.
    pub fn beat_as_it_is_driven(&self) -> ProjectBeatAsItIsDriven {
        ProjectBeatAsItIsDriven::read_off_the_board(&self.published.read())
    }

    /// Run `write`, which writes the device frame of place `sequence` in the device's sequence,
    /// counting the frames it dropped, captured at machine monotonic `capture_machine_ns`. When
    /// this clock's beat source resolves to the node `node_run_id`, the frame's tick is decided
    /// first, with the clock held, anchoring the beat on the frame when its count cannot go on,
    /// and `write` runs on that tick, the frame reported to the coordinator once `write` returns
    /// `Ok`; a write that fails wrote no frame, so no tick is published for it. Otherwise `write`
    /// runs as it would with no beat source.
    pub fn write_on_a_device_frame<Written, Failure>(
        &self,
        node_run_id: &str,
        sequence: u64,
        capture_machine_ns: i64,
        write: impl FnOnce() -> Result<Written, Failure>,
    ) -> Result<Written, Failure> {
        self.write_on_a_device_frame_when(
            node_run_id,
            sequence,
            capture_machine_ns,
            machine_monotonic_now_ns,
            write,
        )
    }

    /// [`Self::write_on_a_device_frame`], the frame's tick decided at machine monotonic
    /// `machine_now_ns`, read with the clock held.
    pub(crate) fn write_on_a_device_frame_when<Written, Failure>(
        &self,
        node_run_id: &str,
        sequence: u64,
        capture_machine_ns: i64,
        machine_now_ns: impl FnOnce() -> i64,
        write: impl FnOnce() -> Result<Written, Failure>,
    ) -> Result<Written, Failure> {
        let Some((_writes_held_while_it_writes, tick_of_the_write, report)) = self
            .decide_the_tick_of_a_device_frame_of_the_node(
                node_run_id,
                sequence,
                capture_machine_ns,
                machine_now_ns,
            )
        else {
            return write();
        };
        let written = run_on_a_tick(tick_of_the_write, write);
        if written.is_ok() {
            self.report_a_device_frame(report);
        } else {
            tracing::debug!(
                node_run_id,
                sequence,
                tick = tick_of_the_write.index,
                "a device frame's write wrote no frame, so its tick is not published"
            );
        }
        written
    }

    /// The tick the device frame of place `sequence`, captured at machine monotonic
    /// `capture_machine_ns`, that the helper-placed node `node_run_id` writes, is to be written
    /// on, decided as [`Self::write_on_a_device_frame`] decides it; `None` unless this clock's
    /// beat source resolves to that node. The frame is reported once its helper says, through
    /// [`Self::report_the_device_frame_its_helper_wrote`], that it is written.
    pub fn decide_the_tick_of_a_device_frame_its_helper_writes(
        &self,
        node_run_id: &str,
        sequence: u64,
        capture_machine_ns: i64,
    ) -> Option<TickOfARun> {
        let (_writes_held, tick_of_the_write, report) = self
            .decide_the_tick_of_a_device_frame_of_the_node(
                node_run_id,
                sequence,
                capture_machine_ns,
                machine_monotonic_now_ns,
            )?;
        *self
            .device_frames_driving_the_beat
            .report_awaiting_its_helpers_write
            .lock() = Some(report);
        Some(tick_of_the_write)
    }

    /// Report the frame a helper-placed source wrote on the tick `tick_index` it was told;
    /// `false`, reporting nothing, when that frame's report no longer waits: a later frame's
    /// tick was decided, or the beat was handed to its timer, meanwhile.
    pub fn report_the_device_frame_its_helper_wrote(&self, tick_index: i64) -> bool {
        let _writes_held_off = self.device_frames_driving_the_beat.newest_written.lock();
        let Some(report) = self
            .device_frames_driving_the_beat
            .report_awaiting_its_helpers_write
            .lock()
            .take_if(|report| report.frame_tick.tick().index == tick_index)
        else {
            return false;
        };
        self.report_a_device_frame(report);
        true
    }

    /// When this clock's beat source resolves to the node `node_run_id`, hold device frame
    /// writes and decide the tick of its frame of place `sequence`: the writes held, which stay
    /// held while they are, the tick a write of it runs on, and its report. `None`, holding
    /// nothing, for any other node, so its writes never wait on the source's.
    fn decide_the_tick_of_a_device_frame_of_the_node(
        &self,
        node_run_id: &str,
        sequence: u64,
        capture_machine_ns: i64,
        machine_now_ns: impl FnOnce() -> i64,
    ) -> Option<(
        MutexGuard<'_, Option<ProjectBeatTick>>,
        TickOfARun,
        DeviceFrameReport,
    )> {
        let drives_the_beat =
            || self.names_a_beat_source() && self.its_beat_source_is_the_node(node_run_id);
        if !drives_the_beat() {
            return None;
        }
        let mut newest_written = self.device_frames_driving_the_beat.newest_written.lock();
        // The source may have resolved to another node while this one waited on the writes.
        if !drives_the_beat() {
            return None;
        }
        let (tick_of_the_write, report) = self.decide_the_tick_of_a_device_frame(
            &mut newest_written,
            FramesOfABeatSource::CapturedByADevice,
            node_run_id,
            sequence,
            capture_machine_ns,
            machine_now_ns,
        );
        Some((newest_written, tick_of_the_write, report))
    }

    /// Decide the tick of the frame, which `frames` says what it is, of place `sequence` of the
    /// source `node_run_id`, a node's run or a presenter, captured at machine monotonic `capture_machine_ns`, after the newest written, at machine
    /// monotonic `machine_now_ns` read with the clock held: anchor the beat on it when its count
    /// cannot go on, as when another node's frame set the anchor, and note it as the newest
    /// written. The tick a write of it runs on, and its report.
    pub(super) fn decide_the_tick_of_a_device_frame(
        &self,
        newest_written: &mut Option<ProjectBeatTick>,
        frames: FramesOfABeatSource,
        node_run_id: &str,
        sequence: u64,
        capture_machine_ns: i64,
        machine_now_ns: impl FnOnce() -> i64,
    ) -> (TickOfARun, DeviceFrameReport) {
        let mut node_run_id_whose_frame_anchors_the_beat = self
            .device_frames_driving_the_beat
            .node_run_id_whose_frame_anchors_the_beat
            .lock();
        let whose_frames =
            if node_run_id_whose_frame_anchors_the_beat.as_deref() == Some(node_run_id) {
                WhoseFramesTheAnchorCounts::TheFramesOwnDevice
            } else {
                WhoseFramesTheAnchorCounts::AnotherDevice
            };
        let (frame_tick, period_ns, anchored) = {
            let mut published = self.published.write();
            let machine_now_ns = machine_now_ns();
            let driven = ProjectBeatAsItIsDriven::read_off_the_board(&published);
            let pace_now_ns = pace_time_ns_on_a_published_clock(&published, machine_now_ns);
            let mut capture_pace_ns =
                pace_time_ns_on_a_published_clock(&published, capture_machine_ns);
            if frames == FramesOfABeatSource::ShownByAPresenter
                && !driven.is_driven_by_device_frames()
            {
                // A run's `dt` is the time between two presentations, so the one that takes the
                // beat from the timer is no earlier than the timer's tick before it.
                let timers_tick = driven.pace_ns_of_tick(driven.current_tick_index(pace_now_ns));
                capture_pace_ns = capture_pace_ns.max(timers_tick.saturating_add(1));
            }
            let frame = DeviceFrameOfABeatSource {
                sequence,
                capture_pace_ns,
            };
            let frame_tick = the_tick_a_device_frame_is_written_on(
                &driven,
                *newest_written,
                frame,
                whose_frames,
                pace_now_ns,
            );
            let anchored = if let DeviceFrameTick::AnchorsTheBeat(anchor) = frame_tick {
                let next = driven
                    .anchored_on_a_device_frame(frames, anchor)
                    .written_onto_the_board(*published);
                self.publish(&mut published, next);
                true
            } else {
                false
            };
            (frame_tick, driven.beat.period_ns_rounded(), anchored)
        };
        if anchored {
            *node_run_id_whose_frame_anchors_the_beat = Some(node_run_id.to_owned());
            drop(node_run_id_whose_frame_anchors_the_beat);
            self.device_frames_driving_the_beat.beat_publishes.note();
        }
        let tick = frame_tick.tick();
        let ticks_passed_over = ticks_a_device_frame_passes_over(*newest_written, frame_tick);
        let tick_of_the_write = TickOfARun {
            index: tick.index,
            pace_ns: tick.pace_ns,
            dt_ns: newest_written.map_or(period_ns, |written| {
                period_ns.saturating_mul(tick.index.saturating_sub(written.index).max(1))
            }),
            ticks_skipped: ticks_passed_over,
            counts: WhatTheTickCounts::TheProjectsBeat,
        };
        *newest_written = Some(tick);
        tracing::debug!(
            sequence,
            tick = tick.index,
            tick_pace_ns = tick.pace_ns,
            capture_machine_ns,
            ticks_passed_over,
            anchored,
            "a device frame of the beat source is written on its tick"
        );
        (tick_of_the_write, DeviceFrameReport { frame_tick })
    }

    pub(super) fn report_a_device_frame(&self, report: DeviceFrameReport) {
        let mut reports_not_taken = self.device_frames_driving_the_beat.reports_not_taken.lock();
        if reports_not_taken.len() == DEVICE_FRAME_REPORTS_KEPT_FOR_THE_COORDINATOR {
            reports_not_taken.pop_front();
        }
        reports_not_taken.push_back(report);
        drop(reports_not_taken);
        self.device_frames_driving_the_beat
            .a_report_arrived
            .notify_all();
    }

    /// Move every device frame report not taken yet into `reports`, in the order reported,
    /// waiting up to `longest_wait` for one when there is none.
    pub fn take_the_device_frame_reports_waiting_up_to(
        &self,
        longest_wait: Duration,
        reports: &mut Vec<DeviceFrameReport>,
    ) {
        let mut reports_not_taken = self.device_frames_driving_the_beat.reports_not_taken.lock();
        if reports_not_taken.is_empty() && !longest_wait.is_zero() {
            let _ = self
                .device_frames_driving_the_beat
                .a_report_arrived
                .wait_while_for(
                    &mut reports_not_taken,
                    |reports_not_taken| reports_not_taken.is_empty(),
                    longest_wait,
                );
        }
        reports.extend(reports_not_taken.drain(..));
    }

    /// Publish the tick `report`'s frame was written on, to the project's helpers and to every
    /// node waiting on a tick, counting the ticks it passes over after the newest published,
    /// whether it is counted from the anchor or anchors the beat anew, so a tick decided for a
    /// frame never reported counts as skipped; `false`, changing nothing, unless device frames
    /// drive the beat and the tick is newer than the newest published.
    pub fn publish_the_tick_of_a_device_frame(&self, report: DeviceFrameReport) -> bool {
        let mut published = self.published.write();
        let as_read = ProjectBeatAsItIsDriven::read_off_the_board(&published);
        let DrivenBy::DeviceFrames { newest, .. } = as_read.driven_by else {
            return false;
        };
        let Some(driven) =
            as_read.with_the_tick_of_a_device_frame_published(report.frame_tick.tick())
        else {
            return false;
        };
        let ticks_passed_over =
            ticks_passed_over_between(newest.index, report.frame_tick.tick().index);
        let next = driven.written_onto_the_board(*published);
        let next = streamlib_ipc_types::ProjectClockBoardEntry {
            beat_ticks_the_source_skipped: next
                .beat_ticks_the_source_skipped
                .saturating_add(ticks_passed_over),
            ..next
        };
        self.publish(&mut published, next);
        drop(published);
        self.device_frames_driving_the_beat.beat_publishes.note();
        true
    }

    /// Hold off device frame writes until what this returns is dropped.
    pub fn hold_off_device_frame_writes(&self) -> DeviceFrameWritesHeldOff<'_> {
        DeviceFrameWritesHeldOff {
            newest_written: self.device_frames_driving_the_beat.newest_written.lock(),
        }
    }

    /// Hand the beat, whose source fell silent, to its timer from pace time `pace_now_ns` on,
    /// counted from the tick after the newest frame written or published, and count the
    /// fallback, and as skipped each tick decided for a frame after the newest published, which
    /// is never published now; `false`, changing nothing, unless device frames drive it now.
    pub fn hand_the_beat_to_its_timer_after_its_source_fell_silent(
        &self,
        writes_held_off: &DeviceFrameWritesHeldOff<'_>,
        pace_now_ns: i64,
    ) -> bool {
        let mut published = self.published.write();
        let as_read = ProjectBeatAsItIsDriven::read_off_the_board(&published);
        let DrivenBy::DeviceFrames { newest, .. } = as_read.driven_by else {
            return false;
        };
        let Some(driven) = as_read.handed_to_its_timer_after_its_source_fell_silent(
            *writes_held_off.newest_written,
            pace_now_ns,
        ) else {
            return false;
        };
        let ticks_never_published = writes_held_off.newest_written.map_or(0, |written| {
            u64::try_from(written.index.saturating_sub(newest.index)).unwrap_or(0)
        });
        let next = driven.written_onto_the_board(*published);
        let next = streamlib_ipc_types::ProjectClockBoardEntry {
            beat_source_fallbacks: next.beat_source_fallbacks.saturating_add(1),
            beat_ticks_the_source_skipped: next
                .beat_ticks_the_source_skipped
                .saturating_add(ticks_never_published),
            ..next
        };
        self.publish(&mut published, next);
        drop(published);
        self.device_frames_driving_the_beat
            .report_awaiting_its_helpers_write
            .lock()
            .take();
        self.device_frames_driving_the_beat.beat_publishes.note();
        true
    }

    /// The newest tick a device frame brought, once it is later than `after`, waiting up to
    /// `longest_wait`.
    pub fn wait_for_a_beat_tick_published_after(
        &self,
        after: Option<i64>,
        longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        let found_now = || self.beat_as_it_is_driven().beat_tick_published_after(after);
        let publishes_seen = self.device_frames_driving_the_beat.beat_publishes.notes();
        let found = found_now();
        if found != BeatTickPublishedAfter::NoneYet {
            return found;
        }
        self.device_frames_driving_the_beat
            .beat_publishes
            .wait_for_a_note_after(publishes_seen, longest_wait);
        found_now()
    }
}
