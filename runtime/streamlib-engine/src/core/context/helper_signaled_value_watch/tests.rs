// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;

use super::*;

/// A timeline a test signals by hand, standing in for one a helper signals.
#[derive(Default)]
struct TimelineATestSignals {
    value_reached: AtomicU64,
    counter_unreadable: AtomicBool,
}

impl TimelineATestSignals {
    fn signal(&self, value: u64) {
        self.value_reached.store(value, Ordering::Release);
    }
}

impl TimelineTheWatchReads for TimelineATestSignals {
    fn value_reached(&self) -> Result<u64> {
        if self.counter_unreadable.load(Ordering::Acquire) {
            return Err(Error::GpuError("the device was lost".to_string()));
        }
        Ok(self.value_reached.load(Ordering::Acquire))
    }
}

/// Hold `value` on `timeline`, answering a receiver that gets how it was
/// settled and when.
fn hold(
    watch: &HelperSignaledValueWatch,
    timeline: &Arc<TimelineATestSignals>,
    value: u64,
    bound: Duration,
) -> mpsc::Receiver<(HelperSignaledValueSettled, Instant)> {
    let (settled, settlement) = mpsc::channel();
    watch.settle_once_reached_or_past_the_bound(
        Arc::clone(timeline),
        value,
        bound,
        move |settlement| {
            let _ = settled.send((settlement, Instant::now()));
        },
    );
    settlement
}

#[test]
fn a_value_reached_within_its_bound_is_settled_reached_soon_after() {
    let watch = HelperSignaledValueWatch::start("watch-reached").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    let settlement = hold(&watch, &timeline, 1, Duration::from_secs(2));

    std::thread::sleep(Duration::from_millis(20));
    let signaled_at = Instant::now();
    timeline.signal(1);
    let (settled, settled_at) = settlement
        .recv_timeout(Duration::from_secs(1))
        .expect("the reached value is settled");

    assert!(
        matches!(settled, HelperSignaledValueSettled::Reached),
        "{settled:?}"
    );
    assert!(
        settled_at.duration_since(signaled_at) < Duration::from_millis(250),
        "settled {:?} after the signal",
        settled_at.duration_since(signaled_at)
    );
}

#[test]
fn a_value_never_reached_is_settled_past_its_bound_and_not_before() {
    let watch = HelperSignaledValueWatch::start("watch-past-bound").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    timeline.signal(4);
    let bound = Duration::from_millis(150);
    let held_at = Instant::now();
    let settlement = hold(&watch, &timeline, 5, bound);

    let (settled, settled_at) = settlement
        .recv_timeout(Duration::from_secs(2))
        .expect("the stalled value is settled once its bound passes");

    assert!(
        matches!(
            settled,
            HelperSignaledValueSettled::PastItsBound { value_reached: 4 }
        ),
        "{settled:?}"
    );
    let held_for = settled_at.duration_since(held_at);
    assert!(
        held_for >= bound,
        "settled {held_for:?} into a {bound:?} bound"
    );
    assert!(
        held_for < bound + Duration::from_millis(500),
        "held {held_for:?}"
    );
}

/// The frame path's side of a stalled consumer: a value a helper never
/// signals is held for 3 s while a producer hands off a frame each 60 Hz tick.
/// Holding a value returns at once, so no hand-off is late, and each frame is
/// released as soon as its production completes.
#[test]
fn a_consumer_stalled_for_three_seconds_delays_no_frame_handed_off_beside_it() {
    const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);
    const STALL: Duration = Duration::from_secs(3);
    let watch = HelperSignaledValueWatch::start("watch-stall").expect("the watch starts");
    let stalled_consumer = Arc::new(TimelineATestSignals::default());
    let production = Arc::new(TimelineATestSignals::default());

    let stall_began = Instant::now();
    let stalled_release = hold(
        &watch,
        &stalled_consumer,
        1,
        CROSS_PROCESS_TIMELINE_WAIT_BOUND,
    );
    let mut longest_hold_call = Duration::ZERO;
    let mut longest_release_after_production = Duration::ZERO;
    let mut frames = 0_u64;
    while stall_began.elapsed() < STALL {
        frames += 1;
        let called_at = Instant::now();
        let released = hold(&watch, &production, frames, Duration::from_secs(2));
        longest_hold_call = longest_hold_call.max(called_at.elapsed());
        let produced_at = Instant::now();
        production.signal(frames);
        let (settled, released_at) = released
            .recv_timeout(Duration::from_secs(1))
            .expect("each frame is released once produced");
        assert!(
            matches!(settled, HelperSignaledValueSettled::Reached),
            "{settled:?}"
        );
        longest_release_after_production =
            longest_release_after_production.max(released_at.duration_since(produced_at));
        let next_frame_due = stall_began + FRAME_INTERVAL * frames as u32;
        std::thread::sleep(next_frame_due.saturating_duration_since(Instant::now()));
    }
    println!(
        "frames={frames} longest_hold_call_us={} longest_release_after_production_us={}",
        longest_hold_call.as_micros(),
        longest_release_after_production.as_micros()
    );

    assert!(frames >= 150, "only {frames} frames in {STALL:?}");
    assert!(
        longest_hold_call < Duration::from_millis(50),
        "{longest_hold_call:?}"
    );
    assert!(
        longest_release_after_production < Duration::from_millis(100),
        "{longest_release_after_production:?}"
    );
    let (settled, settled_at) = stalled_release
        .recv_timeout(Duration::from_secs(1))
        .expect("the stalled consumer was settled during the stall");
    assert!(
        matches!(
            settled,
            HelperSignaledValueSettled::PastItsBound { value_reached: 0 }
        ),
        "{settled:?}"
    );
    assert!(
        settled_at.duration_since(stall_began)
            < CROSS_PROCESS_TIMELINE_WAIT_BOUND + Duration::from_millis(500)
    );
}

#[test]
fn an_unreadable_counter_is_settled_as_unreadable_at_once() {
    let watch = HelperSignaledValueWatch::start("watch-unreadable").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    timeline.counter_unreadable.store(true, Ordering::Release);

    let (settled, _) = hold(&watch, &timeline, 1, Duration::from_secs(60))
        .recv_timeout(Duration::from_secs(1))
        .expect("an unreadable counter is settled well before its bound");

    let HelperSignaledValueSettled::CounterUnreadable(refusal) = settled else {
        panic!("{settled:?}");
    };
    assert!(
        refusal.to_string().contains("the device was lost"),
        "{refusal}"
    );
}

#[test]
fn a_hand_off_that_panics_leaves_the_watch_settling_the_rest() {
    let watch = HelperSignaledValueWatch::start("watch-panic").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    timeline.signal(1);
    watch.settle_once_reached_or_past_the_bound(
        Arc::clone(&timeline),
        1,
        Duration::from_secs(2),
        |_| panic!("a hand-off that panics"),
    );

    let (settled, _) = hold(&watch, &timeline, 1, Duration::from_secs(2))
        .recv_timeout(Duration::from_secs(1))
        .expect("a value held after the panic is still settled");

    assert!(
        matches!(settled, HelperSignaledValueSettled::Reached),
        "{settled:?}"
    );
}

#[test]
fn dropping_the_watch_stops_its_thread_and_drops_what_it_held_unrun() {
    let watch = HelperSignaledValueWatch::start("watch-drop").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    let settlement = hold(&watch, &timeline, 1, Duration::from_secs(60));

    let dropped_at = Instant::now();
    drop(watch);

    assert!(dropped_at.elapsed() < Duration::from_secs(1));
    assert!(
        matches!(settlement.recv(), Err(mpsc::RecvError)),
        "a value held at the drop is never settled"
    );
}

#[test]
fn a_stopped_watch_drops_what_it_held_and_what_it_is_handed_after_unrun() {
    let watch = HelperSignaledValueWatch::start("watch-stop").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    let held_at_the_stop = hold(&watch, &timeline, 1, Duration::from_secs(60));

    watch.stop();
    let handed_after = hold(&watch, &timeline, 0, Duration::from_secs(60));
    watch.stop();

    assert!(matches!(held_at_the_stop.recv(), Err(mpsc::RecvError)));
    assert!(matches!(handed_after.recv(), Err(mpsc::RecvError)));
}

#[test]
fn a_hand_off_that_drops_the_watch_stops_it_from_the_watch_thread_itself() {
    let watch = HelperSignaledValueWatch::start("watch-self-drop").expect("the watch starts");
    let timeline = Arc::new(TimelineATestSignals::default());
    let still_held = Arc::new(TimelineATestSignals::default());
    let unsettled = hold(&watch, &still_held, 1, Duration::from_secs(60));
    let watch_slot = Arc::new(parking_lot::Mutex::new(Some(watch)));
    let (dropped, dropped_report) = mpsc::channel();
    {
        let watch_slot = Arc::clone(&watch_slot);
        let watch = watch_slot.lock();
        watch
            .as_ref()
            .expect("the watch is in its slot")
            .settle_once_reached_or_past_the_bound(
                Arc::clone(&timeline),
                1,
                Duration::from_secs(2),
                {
                    let watch_slot = Arc::clone(&watch_slot);
                    move |_| {
                        let last_owner = watch_slot.lock().take();
                        drop(last_owner);
                        let _ = dropped.send(());
                    }
                },
            );
    }
    timeline.signal(1);

    dropped_report
        .recv_timeout(Duration::from_secs(1))
        .expect("a hand-off dropping the watch returns from the drop");
    assert!(
        matches!(
            unsettled.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "a value held when the watch was dropped is released unsettled"
    );
}

#[test]
fn a_hand_off_that_stops_the_watch_releases_what_it_held_while_the_watch_lives_on() {
    let watch = Arc::new(HelperSignaledValueWatch::start("watch-self-stop").expect("starts"));
    let timeline = Arc::new(TimelineATestSignals::default());
    let still_held = Arc::new(TimelineATestSignals::default());
    let unsettled = hold(&watch, &still_held, 1, Duration::from_secs(60));
    watch.settle_once_reached_or_past_the_bound(
        Arc::clone(&timeline),
        1,
        Duration::from_secs(60),
        {
            let watch = Arc::clone(&watch);
            move |_| watch.stop()
        },
    );
    timeline.signal(1);

    assert!(
        matches!(
            unsettled.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ),
        "a value held when the watch was stopped is released unsettled"
    );
}
