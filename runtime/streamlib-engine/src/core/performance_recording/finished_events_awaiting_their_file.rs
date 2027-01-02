// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{OnceLock, Weak};
use std::time::{Duration, Instant};

use crossbeam_queue::ArrayQueue;
use parking_lot::{Condvar, Mutex};

use super::blocks_and_values_of_a_node::FinishedBlockOrValueOfANode;
use super::finished_engine_work::FinishedEngineWork;
use super::finished_graphics_passes::{
    FinishedGraphicsPasses, ReadsTheGraphicsWorkItTimedForARecording, WhenGraphicsPassesRan,
};
use super::finished_node_run::FinishedNodeRun;
use super::graphics_work_to_count::GraphicsWorkToCount;
use super::meshes_of_a_recording::MeshesCountedSoFar;
use super::messages_of_a_node::MarkedMessageOfANode;
use super::moments_of_a_recording::MomentOfARecording;
use super::performance_recorder_of_one_project::RowOfANodeInRecordings;
use super::readings_of_the_graphics_card::ReadingsOfTheGraphicsCard;
use super::shader_numbers_of_a_recording::ShaderNumbersToldSoFar;

/// Something a recording holds, handed to it once it finished.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum FinishedEventOfARecording {
    NodeRun(FinishedNodeRun),
    GraphicsPasses(Box<FinishedGraphicsPasses>),
    EngineWork(Box<FinishedEngineWork>),
    BlockOrValue(Box<FinishedBlockOrValueOfANode>),
    MarkedMessage(Box<MarkedMessageOfANode>),
    Moment(Box<MomentOfARecording>),
    GraphicsCard(Box<ReadingsOfTheGraphicsCard>),
}

impl FinishedEventOfARecording {
    fn began_at_ns(&self) -> u64 {
        match self {
            Self::NodeRun(run) => run.measured.began_at_ns,
            Self::GraphicsPasses(passes) => passes.began_at_ns(),
            Self::EngineWork(work) => work.began_at_ns,
            Self::BlockOrValue(block_or_value) => block_or_value.finished.at_ns,
            Self::MarkedMessage(message) => message.marked.at_ns,
            Self::Moment(moment) => moment.at_ns,
            Self::GraphicsCard(readings) => readings.at_ns,
        }
    }

    /// How many bars and numbers of the recording it is.
    pub(super) fn bars(&self) -> u64 {
        match self {
            Self::NodeRun(_)
            | Self::EngineWork(_)
            | Self::BlockOrValue(_)
            | Self::MarkedMessage(_)
            | Self::Moment(_) => 1,
            Self::GraphicsCard(readings) => readings.figures.len() as u64,
            Self::GraphicsPasses(passes) => passes.passes.len() as u64,
        }
    }
}

/// How long a recording that ended waits for the last submissions before it has the device read again
/// those it timed.
const LONGEST_BETWEEN_TWO_READS_OF_THE_LAST_SUBMISSIONS: Duration = Duration::from_millis(5);

/// The submissions to the graphics card made for the runs of a recording.
#[derive(Debug, Default)]
struct SubmissionsToTheCard {
    /// How many are being made, or are with the card, or were not read since.
    not_read: u64,
    /// Whether the recording ended without those, each counted lost.
    the_rest_are_counted_lost: bool,
}

/// What finished in a recording under way that its thread has not written yet.
#[derive(Debug)]
pub(super) struct FinishedEventsAwaitingTheirFile {
    /// When the recording began, on the machine's monotonic clock.
    recording_began_at_ns: u64,
    /// Whether the recording asks for what the graphics card counts in each pass.
    counts_the_work_of_passes: bool,
    /// What it counted of each mesh so far, where the recording asks for that.
    meshes_counted: Option<Mutex<MeshesCountedSoFar>>,
    /// What its shaders told so far, where the recording asks for that.
    shader_numbers_told: Option<Mutex<ShaderNumbersToldSoFar>>,
    finished: ArrayQueue<FinishedEventOfARecording>,
    submissions_to_the_card: Mutex<SubmissionsToTheCard>,
    no_submission_is_on_the_card: Condvar,
    /// What times the submissions whoever made them does not, once it timed one.
    reads_the_submissions_it_timed: OnceLock<Weak<dyn ReadsTheGraphicsWorkItTimedForARecording>>,
    lost: AtomicU64,
    /// Whether the recording ended, and waits for the last graphics passes alone.
    holds_graphics_passes_alone: AtomicBool,
}

impl FinishedEventsAwaitingTheirFile {
    /// The most held for a recording's thread to take: over a second of the runs of a project of
    /// 500 nodes at 60 a second.
    pub(super) const MOST_HELD: usize = 32 * 1024;

    pub(super) fn of_a_recording_begun_at(recording_began_at_ns: u64) -> Self {
        Self::holding_at_most(Self::MOST_HELD, recording_began_at_ns)
    }

    pub(super) fn holding_at_most(most_held: usize, recording_began_at_ns: u64) -> Self {
        Self {
            recording_began_at_ns,
            counts_the_work_of_passes: false,
            meshes_counted: None,
            shader_numbers_told: None,
            finished: ArrayQueue::new(most_held),
            submissions_to_the_card: Mutex::default(),
            no_submission_is_on_the_card: Condvar::new(),
            reads_the_submissions_it_timed: OnceLock::new(),
            lost: AtomicU64::new(0),
            holds_graphics_passes_alone: AtomicBool::new(false),
        }
    }

    /// The same, of a recording that asks for `graphics_work`.
    pub(super) fn counting(mut self, graphics_work: GraphicsWorkToCount) -> Self {
        self.counts_the_work_of_passes = graphics_work.each_pass;
        self.meshes_counted = graphics_work.each_mesh.then(Mutex::default);
        self.shader_numbers_told = graphics_work.shader_numbers.then(Mutex::default);
        self
    }

    /// When the recording began, on the machine's monotonic clock.
    pub(super) fn recording_began_at_ns(&self) -> u64 {
        self.recording_began_at_ns
    }

    /// What the recording asks for of the card's work.
    pub(super) fn graphics_work(&self) -> GraphicsWorkToCount {
        GraphicsWorkToCount {
            each_pass: self.counts_the_work_of_passes,
            each_mesh: self.meshes_counted.is_some(),
            shader_numbers: self.shader_numbers_told.is_some(),
        }
    }

    /// Add up what `ran` counted of each mesh, and what the shaders told, in each pass of the node
    /// of `row`, where the recording asks for it and had begun.
    pub(super) fn add_the_meshes_and_shader_numbers(
        &self,
        row: RowOfANodeInRecordings,
        ran: &WhenGraphicsPassesRan<'_>,
    ) {
        let began_at_ns = ran.started_then_finished_at_ns.first();
        if began_at_ns.is_none_or(|began_at_ns| *began_at_ns < self.recording_began_at_ns) {
            return;
        }
        if let Some(shader_numbers_told) = &self.shader_numbers_told {
            let mut shader_numbers_told = shader_numbers_told.lock();
            for (name, numbers) in ran.names.iter().zip(&ran.numbers_told) {
                shader_numbers_told.add_a_pass(row, name, numbers);
            }
        }
        if let Some(meshes_counted) = &self.meshes_counted {
            let mut meshes_counted = meshes_counted.lock();
            for (name, meshes) in ran.names.iter().zip(&ran.meshes_counted) {
                meshes_counted.add_a_pass(row, name, meshes);
            }
        }
    }

    /// What the recording counted of each mesh, once it ended; `None` where it asked for none.
    pub(super) fn take_the_meshes_counted(&self) -> Option<MeshesCountedSoFar> {
        Some(std::mem::take(&mut *self.meshes_counted.as_ref()?.lock()))
    }

    /// What its shaders told, once the recording ended; `None` where it asked for none.
    pub(super) fn take_the_shader_numbers_told(&self) -> Option<ShaderNumbersToldSoFar> {
        Some(std::mem::take(
            &mut *self.shader_numbers_told.as_ref()?.lock(),
        ))
    }

    /// Hold `event` for the recording's thread, or count it lost when that is behind. One that
    /// began before the recording, or engine work done once it ended, is none of it. Answers
    /// whether it is held.
    pub(super) fn hold(&self, event: FinishedEventOfARecording) -> bool {
        if event.began_at_ns() < self.recording_began_at_ns
            || (matches!(event, FinishedEventOfARecording::EngineWork(_))
                && self.holds_graphics_passes_alone.load(Ordering::Relaxed))
        {
            return false;
        }
        if let FinishedEventOfARecording::NodeRun(run) = &event {
            self.count_lost(run.messages.past_the_most);
        }
        match self.finished.push(event) {
            Ok(()) => true,
            Err(not_held) => {
                self.count_lost(not_held.bars());
                false
            }
        }
    }

    /// Count `bars` that were lost before they reached this.
    pub(super) fn count_lost(&self, bars: u64) {
        self.lost.fetch_add(bars, Ordering::Relaxed);
    }

    /// Have the recording wait, as it ends, for a submission about to be made. `false` once it
    /// ended: the submission is none of it.
    pub(super) fn await_a_submission_to_the_card(&self) -> bool {
        let mut submissions = self.submissions_to_the_card.lock();
        if submissions.the_rest_are_counted_lost {
            return false;
        }
        submissions.not_read += 1;
        true
    }

    /// Have the device `timed_by` answers read the submissions it timed as the recording ends.
    pub(super) fn have_the_last_submissions_read_by(
        &self,
        timed_by: impl FnOnce() -> Weak<dyn ReadsTheGraphicsWorkItTimedForARecording>,
    ) {
        self.reads_the_submissions_it_timed.get_or_init(timed_by);
    }

    /// Wait for one of the submissions no longer, and count it lost where `it_was_lost` and it was
    /// not already.
    pub(super) fn await_no_longer_a_submission_to_the_card(&self, it_was_lost: bool) {
        let mut submissions = self.submissions_to_the_card.lock();
        submissions.not_read -= 1;
        if it_was_lost && !submissions.the_rest_are_counted_lost {
            self.count_lost(1);
        }
        if submissions.not_read == 0 {
            self.no_submission_is_on_the_card.notify_all();
        }
    }

    /// The recording ended: hold no more engine work, wait `at_most` for every submission made for
    /// its runs to be read, and count each that was not as one event lost.
    pub(super) fn end_once_the_submissions_on_the_card_are_read(&self, at_most: Duration) {
        self.holds_graphics_passes_alone
            .store(true, Ordering::Relaxed);
        let ended_at = Instant::now();
        let mut submissions = loop {
            let left = at_most.saturating_sub(ended_at.elapsed());
            // Not held as the device reads: it tells this of each submission it read.
            if let Some(device) = self
                .reads_the_submissions_it_timed
                .get()
                .and_then(Weak::upgrade)
            {
                device.read_what_completes_within(left);
            }
            let mut submissions = self.submissions_to_the_card.lock();
            // One being made as the device read is with the card only after.
            self.no_submission_is_on_the_card.wait_while_for(
                &mut submissions,
                |submissions| submissions.not_read > 0,
                left.min(LONGEST_BETWEEN_TWO_READS_OF_THE_LAST_SUBMISSIONS),
            );
            if submissions.not_read == 0 || ended_at.elapsed() >= at_most {
                break submissions;
            }
        };
        submissions.the_rest_are_counted_lost = true;
        self.count_lost(submissions.not_read);
    }

    pub(super) fn take_the_oldest(&self) -> Option<FinishedEventOfARecording> {
        self.finished.pop()
    }

    pub(super) fn lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }
}
