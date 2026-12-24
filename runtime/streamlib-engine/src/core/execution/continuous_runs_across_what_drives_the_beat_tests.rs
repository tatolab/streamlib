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
use crate::core::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, tick_of_the_run_in_progress,
};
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
    /// How many of the beat's periods pass, beyond the wait, before the first frame lands.
    periods_before_the_first_frame_lands: i64,
    /// After how many runs a stop arrives, in the wait a published tick ends.
    a_stop_arrives_after_runs: Option<usize>,
    a_stop_arrived: bool,
    /// The camera's first write fails, and the camera falls silent after it.
    the_first_write_fails: bool,
    /// The tick the camera's first frame anchored the beat on.
    anchor_index: Option<i64>,
    ticks_published: Vec<i64>,
    beat_ticks_run: Vec<i64>,
    runs: Vec<TickOfARun>,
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
            periods_before_the_first_frame_lands: 0,
            a_stop_arrives_after_runs: None,
            a_stop_arrived: false,
            the_first_write_fails: false,
            anchor_index: None,
            ticks_published: Vec::new(),
            beat_ticks_run: Vec::new(),
            runs: Vec::new(),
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
            self.driven = self.driven.anchored_on_a_device_frame(
                crate::core::context::FramesOfABeatSource::CapturedByADevice,
                anchor,
            );
            self.anchor_index.get_or_insert(anchor.tick.index);
        }
        self.newest_written = Some(frame_tick.tick());
        if self.the_first_write_fails && self.frames_delivered == 0 {
            self.frames_delivered = FRAMES_THE_CAMERA_DELIVERS;
            return;
        }
        self.ticks_written_not_published.push(frame_tick.tick());
        self.frames_delivered += 1;
    }

    fn publish_the_ticks_written(&mut self) {
        for tick in std::mem::take(&mut self.ticks_written_not_published) {
            if let Some(published) = self.driven.with_the_tick_of_a_device_frame_published(tick) {
                self.driven = published;
                self.ticks_published.push(tick.index);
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
        let tick = tick_of_the_run_in_progress().expect("a run on the beat");
        world.beat_ticks_run.push(tick.index);
        world.runs.push(tick);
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

    fn control_arrival_fd(
        &self,
    ) -> Option<crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor> {
        None
    }

    fn take_arrived_control(&mut self) -> NodeSchedulingLoopControl {
        let world = self.0.borrow();
        if world.a_stop_arrived || world.beat_ticks_run.len() >= RUNS_BEFORE_IT_STOPS {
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
            world.pace_now_ns +=
                wait_ns / 2 + world.periods_before_the_first_frame_lands * world.period_ns();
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
                if world
                    .a_stop_arrives_after_runs
                    .is_some_and(|runs| world.beat_ticks_run.len() >= runs)
                {
                    world.a_stop_arrived = true;
                }
                return BeatTickPublishedAfter::Published(newest);
            }
            DrivenBy::DeviceFrames { .. } => {}
        }
        world.pace_now_ns += world.period_ns();
        // The camera falls silent once the node waits on after the last tick was published.
        if world.frames_delivered >= FRAMES_THE_CAMERA_DELIVERS
            && world.ticks_written_not_published.is_empty()
        {
            let pace_now_ns = world.pace_now_ns;
            let newest_written = world.newest_written;
            world.driven = world
                .driven
                .handed_to_its_timer_after_its_source_fell_silent(newest_written, pace_now_ns)
                .expect("device frames drive the beat");
            return BeatTickPublishedAfter::NoneYet;
        }
        world.publish_the_ticks_written();
        if world.frames_delivered < FRAMES_THE_CAMERA_DELIVERS {
            world.a_frame_lands();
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
    let ticks_run_on_the_cameras_frames: Vec<i64> = world
        .runs
        .iter()
        .filter(|run| run.counts == WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames)
        .map(|run| run.index)
        .collect();
    assert_eq!(
        ticks_run_on_the_cameras_frames, world.ticks_published,
        "the node runs on each tick the camera's frames published, and on no other while they \
         drive the beat"
    );
}

/// The camera's first frame lands three periods after the node's last run on the timer, and the
/// camera falls silent after eight frames: every run's `dt` spans the time since the run before
/// it, on the camera's ticks the beat's period for each tick between, on the timer the pace time
/// between, and every run counts the ticks it passed over since that run.
///
/// Fail-without-fix: start the count of each run's `dt` afresh as what drives the beat changes,
/// and the first run on the camera's ticks, and the first on the timer after them, each span one
/// period whatever passed since the run before.
#[test]
fn a_continuous_nodes_dt_and_skips_span_the_time_since_its_run_before_as_the_beat_changes_hands() {
    let world = Rc::new(RefCell::new(World {
        periods_before_the_first_frame_lands: 3,
        ..World::on_a_timer_waiting_for_a_camera()
    }));
    let clock = WorldsClock(Rc::clone(&world));
    let mut host = WorldsHost(Rc::clone(&world));

    run_continuous_scheduling_loop_on_its_project_clock(&mut host, &clock, 0);

    let world = world.borrow();
    let period_ns = world.period_ns();
    assert!(
        world
            .runs
            .iter()
            .any(|run| run.counts == WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames)
    );
    for pair in world.runs.windows(2) {
        let (before, run) = (pair[0], pair[1]);
        let ticks_between = run.index - before.index;
        let dt_since_the_run_before =
            if run.counts == WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames {
                period_ns * ticks_between
            } else {
                run.pace_ns - before.pace_ns
            };
        assert_eq!(
            run.dt_ns, dt_since_the_run_before,
            "the run on tick {} after the run on tick {}",
            run.index, before.index
        );
        assert_eq!(
            run.ticks_skipped,
            u64::try_from(ticks_between - 1).unwrap(),
            "the run on tick {} after the run on tick {}",
            run.index,
            before.index
        );
    }
}

/// A stop arrives while the node waits on the camera's ticks, in the same wait a tick is
/// published: the node stops without running that tick.
///
/// Fail-without-fix: run the tick the wait returned before looking for a stop, and the node runs
/// once more after it was stopped.
#[test]
fn a_continuous_node_stopped_while_it_waits_on_the_cameras_ticks_runs_no_more() {
    const RUNS_BEFORE_THE_STOP: usize = RUNS_ON_THE_TIMER_BEFORE_THE_CAMERA + 2;
    let world = Rc::new(RefCell::new(World {
        a_stop_arrives_after_runs: Some(RUNS_BEFORE_THE_STOP),
        ..World::on_a_timer_waiting_for_a_camera()
    }));
    let clock = WorldsClock(Rc::clone(&world));
    let mut host = WorldsHost(Rc::clone(&world));

    run_continuous_scheduling_loop_on_its_project_clock(&mut host, &clock, 0);

    let world = world.borrow();
    assert!(world.a_stop_arrived);
    assert_eq!(world.beat_ticks_run.len(), RUNS_BEFORE_THE_STOP);
}

/// The camera's first frame anchors the beat three periods into the node's wait on the timer,
/// and its write fails: the node runs on the tick before the anchor, the timer's own tick it had
/// not run yet, at the timer's time for it, and on no tick of the camera's; the timer then takes
/// the beat on past the anchor.
#[test]
fn a_failed_anchor_write_leaves_only_the_timers_own_tick_before_it_run() {
    let world = Rc::new(RefCell::new(World {
        periods_before_the_first_frame_lands: 3,
        the_first_write_fails: true,
        ..World::on_a_timer_waiting_for_a_camera()
    }));
    let clock = WorldsClock(Rc::clone(&world));
    let mut host = WorldsHost(Rc::clone(&world));

    run_continuous_scheduling_loop_on_its_project_clock(&mut host, &clock, 0);

    let world = world.borrow();
    let anchor_index = world
        .anchor_index
        .expect("the first frame anchored the beat");
    assert!(world.ticks_published.is_empty());
    let runs_on_the_handover: Vec<TickOfARun> = world
        .runs
        .iter()
        .filter(|run| run.counts == WhatTheTickCounts::TheProjectsBeatDrivenByDeviceFrames)
        .copied()
        .collect();
    assert_eq!(
        runs_on_the_handover
            .iter()
            .map(|run| run.index)
            .collect::<Vec<_>>(),
        vec![anchor_index - 1],
        "the node ran on the timer's tick before the anchor while device frames drove the beat"
    );
    let on_its_timer =
        ProjectBeatAsItIsDriven::by_its_timer_from_pace_time_zero(ProjectBeat::DEFAULT);
    assert_eq!(
        runs_on_the_handover[0].pace_ns,
        on_its_timer.pace_ns_of_tick(anchor_index - 1),
        "at the timer's time for that tick"
    );
    assert!(
        world.runs.iter().all(|run| run.index != anchor_index),
        "no run on the anchor, whose frame was never written"
    );
    assert!(
        world
            .beat_ticks_run
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    );
}
