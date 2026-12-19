// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A continuous node on the project's beat, its clock and host played by a world whose time
//! moves only as the loop waits, while the beat passes from its timer to a camera's frames and
//! back.

use std::cell::RefCell;
use std::rc::Rc;

use std::sync::Arc;
use std::time::Duration;

use super::node_scheduling_loop::*;
use crate::core::context::{BeatTickPublishedAfter, ProjectBeat, ProjectBeatAsItIsDriven};
use crate::core::context::{
    DeviceFrameOfABeatSource, DeviceFrameTick, DrivenBy, ProjectBeatTick,
    WhoseFramesTheAnchorCounts, the_tick_a_device_frame_is_written_on,
};
use crate::core::execution::continuous_schedule::beat_tick_of_the_run_in_progress;
use crate::iceoryx2::{InputMailboxesInner, OutputWriterInner};

/// How many runs the world lets the node make before it stops it.
const RUNS_BEFORE_IT_STOPS: usize = 30;
/// How many runs on the timer before the camera's first frame lands.
const RUNS_ON_THE_TIMER_BEFORE_THE_CAMERA: usize = 5;
/// How many frames the camera delivers before it falls silent.
const FRAMES_THE_CAMERA_DELIVERS: u64 = 8;

/// What drives the beat in the world, and what has run on it.
struct World {
    pace_now_ns: i64,
    driven: ProjectBeatAsItIsDriven,
    newest_written: Option<ProjectBeatTick>,
    ticks_written_not_published: Vec<ProjectBeatTick>,
    frames_delivered: u64,
    the_first_frame_lands_in_the_next_wait: bool,
    beat_ticks_run: Vec<i64>,
}

impl World {
    fn on_a_timer_waiting_for_a_camera() -> Self {
        let on_its_timer =
            ProjectBeatAsItIsDriven::by_its_timer_from_pace_time_zero(ProjectBeat::DEFAULT);
        Self {
            pace_now_ns: 0,
            driven: ProjectBeatAsItIsDriven {
                driven_by: DrivenBy::ItsTimer {
                    anchor: crate::core::context::ProjectBeatAnchor::PACE_TIME_ZERO,
                    waits_for_its_source: true,
                },
                ..on_its_timer
            },
            newest_written: None,
            ticks_written_not_published: Vec::new(),
            frames_delivered: 0,
            the_first_frame_lands_in_the_next_wait: false,
            beat_ticks_run: Vec::new(),
        }
    }

    fn period_ns(&self) -> i64 {
        self.driven.beat.period_ns_rounded()
    }

    /// The camera writes its next frame, captured now, on the tick the writer decides, anchoring
    /// the beat on it when it must; the coordinator publishes it later.
    fn a_frame_lands(&mut self) {
        let frame_tick = the_tick_a_device_frame_is_written_on(
            &self.driven,
            self.newest_written,
            DeviceFrameOfABeatSource {
                sequence: self.frames_delivered,
                capture_pace_ns: self.pace_now_ns,
            },
            WhoseFramesTheAnchorCounts::TheFramesOwnDevice,
            self.pace_now_ns,
        );
        if let DeviceFrameTick::AnchorsTheBeat(anchor) = frame_tick {
            self.driven = self.driven.anchored_on_a_device_frame(anchor);
        }
        self.newest_written = Some(frame_tick.tick());
        self.ticks_written_not_published.push(frame_tick.tick());
        self.frames_delivered += 1;
    }

    fn publish_the_ticks_written(&mut self) {
        for tick in std::mem::take(&mut self.ticks_written_not_published) {
            if let Some(published) = self.driven.with_the_tick_of_a_device_frame_published(tick) {
                self.driven = published;
            }
        }
    }
}

struct WorldsClock(Rc<RefCell<World>>);

impl ClockANodeSchedulingLoopPacesOn for WorldsClock {
    fn pace_now_ns(&self) -> i64 {
        self.0.borrow().pace_now_ns
    }

    fn machine_ns_until(&self, deadline_ns: i64) -> i64 {
        deadline_ns.saturating_sub(self.0.borrow().pace_now_ns)
    }

    fn runs_behind_the_step_barrier(&self) -> bool {
        false
    }

    fn beat(&self) -> ProjectBeat {
        self.0.borrow().driven.beat
    }

    fn beat_as_it_is_driven(&self) -> ProjectBeatAsItIsDriven {
        self.0.borrow().driven
    }
}

struct WorldsHost(Rc<RefCell<World>>);

impl NodeSchedulingLoopHost for WorldsHost {
    fn process(&mut self, _counted_on_the_step_ledger: bool) {
        let mut world = self.0.borrow_mut();
        world
            .beat_ticks_run
            .push(beat_tick_of_the_run_in_progress().expect("a run on the beat"));
        if world.beat_ticks_run.len() == RUNS_ON_THE_TIMER_BEFORE_THE_CAMERA {
            world.the_first_frame_lands_in_the_next_wait = true;
        }
    }

    fn note_step_finished(&mut self, _step_index: u64) {}

    fn input_mailboxes(&self) -> Option<Arc<InputMailboxesInner>> {
        None
    }

    fn output_writer(&self) -> Option<Arc<OutputWriterInner>> {
        None
    }

    #[cfg(unix)]
    fn control_arrival_fd(&self) -> Option<std::os::fd::RawFd> {
        None
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        if self.0.borrow().beat_ticks_run.len() >= RUNS_BEFORE_IT_STOPS {
            NodeSchedulingLoopControl::Stop
        } else {
            NodeSchedulingLoopControl::KeepRunning
        }
    }

    fn take_the_control_its_fd_announced(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn after_a_signal_interrupted_a_wait(&mut self) -> NodeSchedulingLoopControl {
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_on_the_machine_clock_or_a_control(
        &mut self,
        machine_wait: Duration,
    ) -> NodeSchedulingLoopControl {
        let mut world = self.0.borrow_mut();
        let wait_ns = machine_wait.as_nanos() as i64;
        if world.the_first_frame_lands_in_the_next_wait {
            world.the_first_frame_lands_in_the_next_wait = false;
            world.pace_now_ns += wait_ns / 2;
            world.a_frame_lands();
            world.pace_now_ns += wait_ns - wait_ns / 2;
        } else {
            world.pace_now_ns += wait_ns;
        }
        NodeSchedulingLoopControl::KeepRunning
    }

    fn wait_for_a_step_opened_after(
        &mut self,
        _after: Option<u64>,
        _longest_wait: Duration,
    ) -> Option<u64> {
        None
    }

    fn wait_for_a_beat_tick_published_after(
        &mut self,
        after: Option<i64>,
        _longest_wait: Duration,
    ) -> BeatTickPublishedAfter {
        let mut world = self.0.borrow_mut();
        match world.driven.driven_by {
            DrivenBy::ItsTimer { .. } => {
                return BeatTickPublishedAfter::DeviceFramesNoLongerDriveTheBeat;
            }
            DrivenBy::DeviceFrames { newest, .. }
                if after.is_none_or(|after| newest.index > after) =>
            {
                return BeatTickPublishedAfter::Published(newest);
            }
            DrivenBy::DeviceFrames { .. } => {}
        }
        world.publish_the_ticks_written();
        world.pace_now_ns += world.period_ns();
        if world.frames_delivered < FRAMES_THE_CAMERA_DELIVERS {
            world.a_frame_lands();
        } else if world.ticks_written_not_published.is_empty() {
            let pace_now_ns = world.pace_now_ns;
            let newest_written = world.newest_written;
            world.driven = world
                .driven
                .handed_to_its_timer_after_its_source_fell_silent(newest_written, pace_now_ns)
                .expect("device frames drive the beat");
        }
        BeatTickPublishedAfter::NoneYet
    }
}

/// The camera's first frame lands while the node waits for the timer's next tick, after it ran
/// the timer's tick the frame is anchored after; it then runs on the camera's ticks until the
/// camera falls silent, and on the timer again. It never runs a tick twice, and never one before
/// a tick it ran.
///
/// Fail-without-fix: start the runs on the camera's ticks from no tick run, and the node runs
/// the timer's tick it already ran again, as the newest the clock published.
#[test]
fn a_continuous_node_runs_each_tick_once_and_in_order_as_the_beat_passes_between_timer_and_camera()
{
    let world = Rc::new(RefCell::new(World::on_a_timer_waiting_for_a_camera()));
    let clock = WorldsClock(Rc::clone(&world));
    let mut host = WorldsHost(Rc::clone(&world));

    run_continuous_scheduling_loop_on_its_project_clock(&mut host, &clock, 0);

    let world = world.borrow();
    let ticks_run = &world.beat_ticks_run;
    assert_eq!(ticks_run.len(), RUNS_BEFORE_IT_STOPS);
    assert!(
        ticks_run.windows(2).all(|pair| pair[0] < pair[1]),
        "each tick runs once and in order: {ticks_run:?}"
    );
    assert_eq!(world.frames_delivered, FRAMES_THE_CAMERA_DELIVERS);
    assert!(
        !world.driven.is_driven_by_device_frames(),
        "the timer drives the beat again once the camera fell silent"
    );
}
