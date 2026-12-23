// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The reaper over teardowns whose GPU a test stands in for.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::stalled_teardown_reaper::{StalledTeardownReaper, TeardownTheGpuOutlasted};
use crate::{VideoError, VideoResult};

const READ_EVERY: Duration = Duration::from_millis(1);
/// Longer than any test holds a teardown.
const HELD_WITHOUT_END: Duration = Duration::from_secs(3600);
/// The longest a test waits for the reaper's thread.
const LONGEST_THE_REAPER_TAKES: Duration = Duration::from_secs(10);

/// What the GPU says when the reaper reads the teardown.
#[derive(Clone, Copy)]
enum GpuStoodInFor {
    DoneOnceSaid,
    CannotBeRead,
    PanicsWhenRead,
}

/// What a test sees of a teardown it handed over.
#[derive(Default)]
struct SeenOfATeardown {
    the_gpu_is_done: AtomicBool,
    reads: AtomicUsize,
    let_go_of: AtomicUsize,
    /// Dropped at all, let go of or not.
    dropped: AtomicUsize,
    threads_that_read_it: Mutex<HashSet<ThreadId>>,
}

struct TeardownOfATest {
    gpu: GpuStoodInFor,
    seen: Arc<SeenOfATeardown>,
    letting_go_panics: bool,
}

impl TeardownTheGpuOutlasted for TeardownOfATest {
    fn the_gpu_is_done(&self) -> VideoResult<bool> {
        self.seen
            .threads_that_read_it
            .lock()
            .insert(std::thread::current().id());
        self.seen.reads.fetch_add(1, Ordering::SeqCst);
        match self.gpu {
            GpuStoodInFor::DoneOnceSaid => Ok(self.seen.the_gpu_is_done.load(Ordering::SeqCst)),
            GpuStoodInFor::CannotBeRead => Err(VideoError::Rhi("the device is lost".into())),
            GpuStoodInFor::PanicsWhenRead => panic!("a test's read panics"),
        }
    }

    unsafe fn let_go_of_everything(self: Box<Self>) {
        self.seen.let_go_of.fetch_add(1, Ordering::SeqCst);
        assert!(!self.letting_go_panics, "a test's letting go panics");
    }
}

impl Drop for TeardownOfATest {
    fn drop(&mut self) {
        self.seen.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

fn hand_over(reaper: &StalledTeardownReaper, gpu: GpuStoodInFor) -> Arc<SeenOfATeardown> {
    let seen = Arc::new(SeenOfATeardown::default());
    reaper.take_over(
        "a test's teardown".to_string(),
        Box::new(TeardownOfATest {
            gpu,
            seen: Arc::clone(&seen),
            letting_go_panics: false,
        }),
    );
    seen
}

fn wait_until(what: &str, mut holds: impl FnMut() -> bool) {
    let waiting_since = Instant::now();
    while !holds() {
        assert!(
            waiting_since.elapsed() < LONGEST_THE_REAPER_TAKES,
            "{what} within {LONGEST_THE_REAPER_TAKES:?}"
        );
        std::thread::sleep(READ_EVERY);
    }
}

fn counts_of(seen: &SeenOfATeardown) -> (usize, usize) {
    (
        seen.let_go_of.load(Ordering::SeqCst),
        seen.dropped.load(Ordering::SeqCst),
    )
}

#[test]
fn a_teardown_is_held_until_the_gpu_is_done_and_the_idle_thread_ends() {
    let reaper = StalledTeardownReaper::reading_every(READ_EVERY, HELD_WITHOUT_END);
    assert!(!reaper.its_thread_runs(), "no thread before a teardown");
    for _ in 0..2 {
        let seen = hand_over(&reaper, GpuStoodInFor::DoneOnceSaid);
        wait_until("the teardown is read again and again", || {
            seen.reads.load(Ordering::SeqCst) >= 5
        });
        assert_eq!(counts_of(&seen), (0, 0), "the GPU still holds it");
        assert!(reaper.its_thread_runs());

        seen.the_gpu_is_done.store(true, Ordering::SeqCst);
        wait_until("the thread ends once it holds nothing", || {
            !reaper.its_thread_runs()
        });
        assert_eq!(counts_of(&seen), (1, 1), "let go of once");
    }
}

#[test]
fn every_teardown_is_read_on_one_thread_and_let_go_of_as_its_own_work_ends() {
    let reaper = StalledTeardownReaper::reading_every(READ_EVERY, HELD_WITHOUT_END);
    let teardowns: Vec<_> = (0..8)
        .map(|_| hand_over(&reaper, GpuStoodInFor::DoneOnceSaid))
        .collect();
    teardowns[5].the_gpu_is_done.store(true, Ordering::SeqCst);
    wait_until("the one the GPU finished is let go of", || {
        counts_of(&teardowns[5]) == (1, 1)
    });
    wait_until("the rest are still read", || {
        teardowns
            .iter()
            .all(|seen| seen.reads.load(Ordering::SeqCst) > 0)
    });
    for (index, seen) in teardowns
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != 5)
    {
        assert_eq!(counts_of(seen), (0, 0), "teardown {index} is still held");
    }
    let threads: HashSet<ThreadId> = teardowns
        .iter()
        .flat_map(|seen| seen.threads_that_read_it.lock().clone())
        .collect();
    assert_eq!(threads.len(), 1, "one thread reads every teardown");
    assert!(!threads.contains(&std::thread::current().id()));

    for seen in &teardowns {
        seen.the_gpu_is_done.store(true, Ordering::SeqCst);
    }
    wait_until("the thread ends", || !reaper.its_thread_runs());
}

/// A device that cannot be read is not polled again, and what the GPU may
/// still use is left as it is.
#[test]
fn a_teardown_that_cannot_be_read_is_left_as_it_is_and_never_read_again() {
    let reaper = StalledTeardownReaper::reading_every(READ_EVERY, HELD_WITHOUT_END);
    for gpu in [GpuStoodInFor::CannotBeRead, GpuStoodInFor::PanicsWhenRead] {
        let seen = hand_over(&reaper, gpu);
        wait_until("the thread ends", || !reaper.its_thread_runs());
        assert_eq!(seen.reads.load(Ordering::SeqCst), 1);
        assert_eq!(counts_of(&seen), (0, 0), "neither let go of nor dropped");
    }
}

#[test]
fn a_teardown_the_gpu_never_finishes_is_left_as_it_is_and_not_read_for_ever() {
    let longest_held = Duration::from_millis(50);
    let reaper = StalledTeardownReaper::reading_every(READ_EVERY, longest_held);
    let handed_over = Instant::now();
    let seen = hand_over(&reaper, GpuStoodInFor::DoneOnceSaid);
    wait_until("the thread ends", || !reaper.its_thread_runs());
    assert!(handed_over.elapsed() >= longest_held);
    assert_eq!(counts_of(&seen), (0, 0), "neither let go of nor dropped");
}

#[test]
fn a_teardown_that_panics_as_it_is_let_go_of_leaves_the_others_held() {
    let reaper = StalledTeardownReaper::reading_every(READ_EVERY, HELD_WITHOUT_END);
    let panics = Arc::new(SeenOfATeardown::default());
    panics.the_gpu_is_done.store(true, Ordering::SeqCst);
    let held = hand_over(&reaper, GpuStoodInFor::DoneOnceSaid);
    reaper.take_over(
        "a test's panicking teardown".to_string(),
        Box::new(TeardownOfATest {
            gpu: GpuStoodInFor::DoneOnceSaid,
            seen: Arc::clone(&panics),
            letting_go_panics: true,
        }),
    );
    wait_until("the panicking one is let go of", || {
        panics.let_go_of.load(Ordering::SeqCst) == 1
    });
    let reads_by_then = held.reads.load(Ordering::SeqCst);
    wait_until("the other one is still read", || {
        held.reads.load(Ordering::SeqCst) > reads_by_then + 1
    });
    assert_eq!(counts_of(&held), (0, 0));

    held.the_gpu_is_done.store(true, Ordering::SeqCst);
    wait_until("the thread ends", || !reaper.its_thread_runs());
    assert_eq!(counts_of(&held), (1, 1));
}
