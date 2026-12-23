// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Every value reserved on a surface's completion timeline is signaled, by its
//! write or with none, and the values reach the queue in the order reserved.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Barrier, Weak};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::surface_completion_timeline::{
    HasAReservedWriteSubmitted, SurfaceCompletionReserved, SurfaceCompletionSignaled,
    SurfaceCompletionTimeline, hold_readers_back_while_submitting,
};
use crate::core::Result;
use crate::core::context::{GpuContext, ProjectClock, ProjectClockSpec};
use crate::core::runtime::open_the_step_after_once_no_node_is_at_its_graphics_budget;
use crate::vulkan::rhi::device::device_loss::loss_faked_under_test::with_this_threads_submissions_finding_the_gpu_lost;
use crate::vulkan::rhi::{
    HostVulkanDevice, HostVulkanTimelineSemaphore, OwesATimelineSignal,
    WhetherToAskForWhatIsOwedAgain,
};

const A_VALUE_IS_SIGNALED_WITHIN: Duration = Duration::from_secs(10);

/// How long a test gives a signal that must not come yet.
const A_SIGNAL_TOO_EARLY_COMES_WITHIN: Duration = Duration::from_millis(50);

const ROUNDS_OF_THE_RACE: usize = 200;

const ROUNDS_OF_TWO_SUBMISSIONS_HOLDING_BOTH: usize = 100_000;

/// Submits no write, holding the value reserved for the one it would, as a
/// collection of programs holds its own.
#[derive(Default)]
struct SubmitsNothing {
    reserved: Mutex<Option<SurfaceCompletionReserved>>,
    /// Its last holder but the asker, let go of as it is asked.
    let_go_of_once_asked: Arc<Mutex<Option<Arc<Self>>>>,
}

impl HasAReservedWriteSubmitted for SubmitsNothing {
    fn have_the_reserved_write_submitted_now(&self) {
        let last_holder = self.let_go_of_once_asked.lock().take();
        drop(last_holder);
    }
}

struct TimelineOfOneSurface {
    gpu: GpuContext,
    device: Arc<HostVulkanDevice>,
    completion: Arc<SurfaceCompletionTimeline>,
}

impl TimelineOfOneSurface {
    /// `None` where there is no device.
    fn on_this_machine() -> Option<Self> {
        let Ok(gpu) = GpuContext::init_for_platform_sync() else {
            println!("no GPU — skipping");
            return None;
        };
        let device = Arc::clone(&gpu.device().inner);
        let timeline =
            HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a completion timeline");
        Some(Self {
            gpu,
            device,
            completion: Arc::new(SurfaceCompletionTimeline::over(Arc::new(timeline))),
        })
    }

    fn reserve(&self) -> SurfaceCompletionReserved {
        self.reserve_for(Weak::new())
    }

    fn reserve_for(&self, submits_its_write: Weak<SubmitsNothing>) -> SurfaceCompletionReserved {
        self.completion
            .reserve_the_value_of_a_later_write(&self.device, submits_its_write)
            .expect("a value is reserved")
    }

    /// What holds the value reserved for the write it submits, with the value.
    fn reserved_by_what_submits_it(&self) -> (Arc<SubmitsNothing>, u64) {
        let submits_it = Arc::new(SubmitsNothing::default());
        let reserved = self.reserve_for(Arc::downgrade(&submits_it));
        let value = reserved.signaled().value;
        *submits_it.reserved.lock() = Some(reserved);
        (submits_it, value)
    }

    /// Submit a write signaling `signaled`, which the GPU runs at once.
    fn submit_the_write_signaling(&self, signaled: &SurfaceCompletionSignaled) -> Result<()> {
        let being_submitted = hold_readers_back_while_submitting(std::slice::from_ref(signaled))?;
        self.device.submit_a_timeline_signal_with_no_work(
            self.completion.timeline(),
            signaled.value,
            None,
        )?;
        being_submitted.note_they_were_submitted_once(|| ());
        Ok(())
    }

    /// Record a write as submitted that the GPU never completes by itself,
    /// answering the value it signals.
    fn a_write_the_gpu_does_not_complete(&self) -> u64 {
        let written = self.reserve();
        let signaled = std::slice::from_ref(written.signaled());
        hold_readers_back_while_submitting(signaled)
            .expect("no value is reserved before it")
            .note_they_were_submitted_once(|| ());
        written.signaled().value
    }

    /// Complete such a write, from the CPU.
    fn complete_the_write_signaling(&self, value: u64) {
        self.completion
            .timeline()
            .signal_host(value)
            .expect("the running write completes");
    }

    /// Have the queue refuse the next `count` signals with no write.
    fn refuse_the_next_signals(&self, count: usize) {
        self.completion
            .signals_with_no_write_still_to_refuse
            .store(count, Ordering::SeqCst);
    }

    fn has_reached(&self, value: u64) -> bool {
        self.completion
            .has_reached(value)
            .expect("the timeline reads")
    }

    fn expect_it_reaches(&self, value: u64) {
        self.completion
            .wait_for_the_write_signaling_at_most(value, A_VALUE_IS_SIGNALED_WITHIN)
            .expect("the value is signaled");
    }
}

/// Fail-without-fix: let a submission pass a value reserved before its own
/// over, and the earlier write's signal makes the timeline go back.
#[test]
fn a_write_is_refused_ahead_of_one_whose_value_was_reserved_before_it() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let (earlier, later) = (surface.reserve(), surface.reserve());
    assert!(earlier.signaled().value < later.signaled().value);
    surface
        .submit_the_write_signaling(later.signaled())
        .expect_err("the earlier value is still reserved");
    surface
        .completion
        .wait_until_none_is_reserved_before_at_most(
            later.signaled().value,
            A_SIGNAL_TOO_EARLY_COMES_WITHIN,
        )
        .expect_err("the wait for the earlier write is bounded");
    assert_eq!(surface.completion.latest_submitted_write(), None);

    for reserved in [&earlier, &later] {
        surface
            .submit_the_write_signaling(reserved.signaled())
            .expect("the values are submitted in the order reserved");
    }
    surface.expect_it_reaches(later.signaled().value);
}

/// Two values of one timeline that one submission signals go together.
#[test]
fn one_submission_signals_two_values_reserved_one_after_the_other() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let (earlier, later) = (surface.reserve(), surface.reserve());
    let both = [later.signaled().clone(), earlier.signaled().clone()];
    hold_readers_back_while_submitting(&both)
        .expect("no other value is reserved")
        .note_they_were_submitted_once(|| ());
    assert_eq!(
        surface.completion.latest_submitted_write(),
        Some(later.signaled().value)
    );
}

/// A value reached with the queue not done with the submission that signaled
/// it: the device goes on holding the timeline, and its last holder waits for
/// the submission and leaks the semaphore rather than destroy it. A driver
/// seldom leaves a moment between the two, so the test names a submission
/// that never comes.
///
/// Fail-without-fix: wait for the value alone, and the semaphore is destroyed
/// while the queue's thread still uses it.
#[test]
fn a_timeline_outlasts_the_submission_signaling_it_with_no_write() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let reserved = surface.reserve();
    let value = reserved.signaled().value;
    drop(reserved);
    surface.expect_it_reaches(value);
    surface
        .device
        .wait_for_every_queue_submission_in_snapshot(
            &surface.device.snapshot_of_queue_submissions_made_so_far(),
            A_VALUE_IS_SIGNALED_WITHIN,
        )
        .expect("the queue runs the signal");
    assert!(
        surface.completion.signal_what_it_owes() == WhetherToAskForWhatIsOwedAgain::Done,
        "the submission named is the one that signaled the value"
    );

    surface
        .completion
        .have_the_queue_never_done_with_its_latest_signal_with_no_write();
    assert!(
        surface.completion.signal_what_it_owes() == WhetherToAskForWhatIsOwedAgain::AskAgain,
        "the device lets go of a timeline the queue still signals"
    );
    let semaphore = Arc::downgrade(surface.completion.timeline());
    drop(surface);
    assert!(
        semaphore.upgrade().is_some(),
        "the semaphore is destroyed while the queue still signals it"
    );
}

/// Fail-without-fix: let a value go unsignaled, and whoever was told of it
/// waits for a write that never comes.
#[test]
fn a_value_given_up_is_signaled_with_no_write() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let reserved = surface.reserve();
    let value = reserved.signaled().value;
    drop(reserved);
    surface.expect_it_reaches(value);
    assert!(surface.reserve().signaled().value > value);
}

/// Fail-without-fix: hold what submits the write from the timeline too, and
/// neither lets go of the other: the value is never signaled.
#[test]
fn a_value_held_by_what_submits_its_write_is_signaled_once_that_is_let_go_of() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let (submits_it, value) = surface.reserved_by_what_submits_it();
    drop(submits_it);
    surface.expect_it_reaches(value);
}

/// Fail-without-fix: ask for the write holding the timeline's values, and the
/// asker, by then the last holder of what submits it, gives the value up under
/// the lock it holds itself.
#[test]
fn what_submits_a_reserved_write_may_be_let_go_of_while_it_is_asked() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let (submits_it, value) = surface.reserved_by_what_submits_it();
    let let_go_of_once_asked = Arc::clone(&submits_it.let_go_of_once_asked);
    *let_go_of_once_asked.lock() = Some(submits_it);
    let (answered, answer) = std::sync::mpsc::channel();
    let completion = Arc::clone(&surface.completion);
    // Not joined, so an asker waiting for itself fails the test rather than
    // hang it.
    std::thread::spawn(move || {
        let _ = answered.send(completion.latest_write_having_those_reserved_submitted());
    });
    assert_eq!(
        answer.recv_timeout(A_VALUE_IS_SIGNALED_WITHIN),
        Ok(Some(value)),
        "the asker is answered"
    );
    surface.expect_it_reaches(value);
}

/// Fail-without-fix: look only at the values still reserved, and a submission
/// signals a value the timeline has reached already.
#[test]
fn a_write_is_refused_a_value_given_up_before_it() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let reserved = surface.reserve();
    let kept = reserved.signaled().clone();
    drop(reserved);
    surface.expect_it_reaches(kept.value);
    let refusal = surface
        .submit_the_write_signaling(&kept)
        .expect_err("the value was signaled with no write")
        .to_string();
    assert!(refusal.contains("was submitted already"), "{refusal}");
}

/// Fail-without-fix: look only at the values submitted, and a value given up
/// behind one still reserved is signaled by the write told it had none.
#[test]
fn a_write_is_refused_a_value_given_up_behind_one_it_signals_too() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let (earlier, later) = (surface.reserve(), surface.reserve());
    let both = [earlier.signaled().clone(), later.signaled().clone()];
    drop(later);
    let refusal = hold_readers_back_while_submitting(&both)
        .err()
        .expect("the later value was given up")
        .to_string();
    assert!(refusal.contains("was given up"), "{refusal}");
    assert_eq!(surface.completion.latest_submitted_write(), None);

    surface
        .submit_the_write_signaling(earlier.signaled())
        .expect("the earlier value is still its write's");
    surface.expect_it_reaches(both[1].value);
}

/// Fail-without-fix: signal a value as soon as it is given up, and readers of
/// the write reserved before it read a picture not written yet.
#[test]
fn a_value_given_up_waits_for_the_one_reserved_before_it() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    for the_earlier_is_submitted in [true, false] {
        let (earlier, later) = (surface.reserve(), surface.reserve());
        let (first, last) = (earlier.signaled().value, later.signaled().value);
        drop(later);
        std::thread::sleep(A_SIGNAL_TOO_EARLY_COMES_WITHIN);
        assert!(
            !surface.has_reached(first),
            "nothing is signaled while the earlier value is reserved"
        );
        if the_earlier_is_submitted {
            surface
                .submit_the_write_signaling(earlier.signaled())
                .expect("the earlier write is submitted");
        }
        drop(earlier);
        surface.expect_it_reaches(last);
    }
}

/// An earlier value given up on one thread as the later one's write is
/// submitted on another: the submission goes once the earlier value did.
#[test]
fn a_value_given_up_and_a_later_write_race_in_the_order_reserved() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    for round in 0..ROUNDS_OF_THE_RACE {
        let (earlier, later) = (surface.reserve(), surface.reserve());
        let last = later.signaled().value;
        let both_ready = Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                both_ready.wait();
                drop(earlier);
            });
            both_ready.wait();
            surface
                .completion
                .wait_until_none_is_reserved_before_at_most(last, A_VALUE_IS_SIGNALED_WITHIN)
                .and_then(|()| surface.submit_the_write_signaling(later.signaled()))
                .unwrap_or_else(|refusal| panic!("round {round}: {refusal}"));
        });
        assert_eq!(surface.completion.latest_submitted_write(), Some(last));
        surface.expect_it_reaches(last);
    }
}

/// Fail-without-fix: hold the timelines in the order they are named, and two
/// submissions naming two in opposite orders each hold what the other waits
/// for.
#[test]
fn submissions_naming_two_timelines_in_opposite_orders_hold_them_in_one() {
    let (Some(one), Some(other)) = (
        TimelineOfOneSurface::on_this_machine(),
        TimelineOfOneSurface::on_this_machine(),
    ) else {
        return;
    };
    let signaled = [&one, &other].map(|surface| SurfaceCompletionSignaled {
        completion_timeline: Arc::clone(&surface.completion),
        value: 1,
    });
    let (finished, both_finish) = std::sync::mpsc::channel();
    // Joined by neither, so two that wait for each other fail the test rather
    // than hang it.
    for named in [signaled.clone(), [signaled[1].clone(), signaled[0].clone()]] {
        let finished = finished.clone();
        std::thread::spawn(move || {
            for _ in 0..ROUNDS_OF_TWO_SUBMISSIONS_HOLDING_BOTH {
                drop(hold_readers_back_while_submitting(&named).expect("no value is reserved"));
            }
            let _ = finished.send(());
        });
    }
    for _ in 0..2 {
        both_finish
            .recv_timeout(A_VALUE_IS_SIGNALED_WITHIN)
            .expect("neither submission waits for the other");
    }
}

/// Fail-without-fix: signal the value from the CPU past the signal the lost
/// queue still holds pending, which Vulkan does not allow; or leave its
/// readers to their own bounds.
#[test]
fn readers_of_a_value_lost_with_its_device_are_refused_by_name() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let pending = surface.a_write_the_gpu_does_not_complete();
    let (reserved, later) = (surface.reserve(), surface.reserve());
    let (value, past_it) = (reserved.signaled().value, later.signaled().value);
    std::thread::scope(|scope| {
        // It finds no GPU lost, which only this thread does: the values lost
        // end its wait.
        let waiting_for_its_turn = scope.spawn(|| {
            surface
                .completion
                .wait_until_none_is_reserved_before_at_most(past_it, A_VALUE_IS_SIGNALED_WITHIN)
        });
        let refused = with_this_threads_submissions_finding_the_gpu_lost(|| {
            drop(reserved);
            [
                surface
                    .completion
                    .wait_until_none_is_reserved_before_at_most(
                        past_it,
                        A_VALUE_IS_SIGNALED_WITHIN,
                    ),
                surface
                    .completion
                    .wait_for_the_write_signaling_at_most(value, A_VALUE_IS_SIGNALED_WITHIN),
                surface.submit_the_write_signaling(later.signaled()),
                surface
                    .completion
                    .value_for_a_write_being_submitted()
                    .map(drop),
            ]
        });
        for refused in refused {
            let refusal = refused.expect_err("the GPU is lost").to_string();
            assert!(
                refusal.contains("is lost (VK_ERROR_DEVICE_LOST)"),
                "{refusal}"
            );
        }
        waiting_for_its_turn
            .join()
            .expect("the waiting thread")
            .expect("the wait ends with the values lost");
    });
    assert!(!surface.has_reached(pending), "nothing is signaled past it");
}

/// With no signal pending on the queue, a host signal is allowed on a lost
/// GPU too, and readers go on.
#[test]
fn a_value_given_up_on_a_lost_device_with_nothing_pending_is_signaled() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let reserved = surface.reserve();
    let value = reserved.signaled().value;
    with_this_threads_submissions_finding_the_gpu_lost(|| drop(reserved));
    assert!(surface.has_reached(value));
}

/// The surface is never written again: the value is signaled by the step
/// coordinator's reading of what is owed as it opens a step.
///
/// Fail-without-fix: leave the value to the surface's next write, and whoever
/// was told of it waits for good.
#[test]
fn a_value_the_queue_refuses_to_signal_is_signaled_once_it_accepts() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let running = surface.a_write_the_gpu_does_not_complete();
    let reserved = surface.reserve();
    let value = reserved.signaled().value;
    surface.refuse_the_next_signals(3);
    drop(reserved);
    let clock = ProjectClock::starting_now(ProjectClockSpec::real());
    let (_stop_requested, stop_request_arrival) = crossbeam_channel::bounded(1);
    let deadline = Instant::now() + A_VALUE_IS_SIGNALED_WITHIN;
    while surface.completion.latest_submitted_write() != Some(value) {
        assert!(
            Instant::now() < deadline,
            "the value is signaled in the end"
        );
        assert!(!surface.has_reached(running), "nothing is signaled early");
        open_the_step_after_once_no_node_is_at_its_graphics_budget(
            &clock,
            &surface.gpu,
            0,
            A_SIGNAL_TOO_EARLY_COMES_WITHIN,
            &stop_request_arrival,
        );
    }
    assert!(
        !surface.has_reached(running),
        "it waits for the write before"
    );
    surface.complete_the_write_signaling(running);
    surface.expect_it_reaches(value);
}

/// Where the queue never accepts the signal, the CPU makes it, once the write
/// before it completed.
///
/// Fail-without-fix: signal it from the CPU at once, and readers of the write
/// the GPU still runs read it half written.
#[test]
fn a_value_the_queue_never_signals_is_signaled_from_the_cpu_once_nothing_is_pending() {
    let Some(surface) = TimelineOfOneSurface::on_this_machine() else {
        return;
    };
    let running = surface.a_write_the_gpu_does_not_complete();
    let reserved = surface.reserve();
    let value = reserved.signaled().value;
    let more_than_are_made = 10_000;
    surface.refuse_the_next_signals(more_than_are_made);
    drop(reserved);
    let have_what_is_owed_signaled = || {
        surface
            .device
            .signal_every_timeline_value_owed()
            .expect("the GPU is not lost")
    };
    have_what_is_owed_signaled();
    assert!(!surface.has_reached(running), "the write before still runs");
    surface.complete_the_write_signaling(running);
    let deadline = Instant::now() + A_VALUE_IS_SIGNALED_WITHIN;
    while !surface.has_reached(value) {
        assert!(
            Instant::now() < deadline,
            "the value is signaled in the end"
        );
        have_what_is_owed_signaled();
    }
}
