// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one thread per process that finishes the teardowns the GPU outlasted.
//!
//! A teardown waits a bounded time for the GPU and then hands what the GPU
//! may still use here. The reaper reads, without waiting, whether the GPU is
//! done with each teardown it holds, and only then lets go of what that
//! teardown holds. Whatever it cannot learn the GPU is done with it leaves
//! as it is until the process ends, never freed.
//!
//! The thread starts with the first teardown handed over and ends once it
//! holds none. Nothing joins it, so the process's exit never waits for it.

use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::VideoResult;

/// How often the reaper reads whether the GPU is done with each teardown it
/// holds: what a teardown holds is let go of at most about this long after.
const EVERY_HELD_TEARDOWN_IS_READ_EVERY: Duration = Duration::from_millis(50);

/// The longest the reaper reads one teardown before it leaves it as it is. A
/// driver need not report a lost device when a timeline is read: the value
/// may then only never arrive.
const LONGEST_A_TEARDOWN_IS_HELD: Duration = Duration::from_secs(10 * 60);

/// What a teardown the GPU outlasted still holds.
///
/// Its own drop is never run for one left as it is.
pub trait TeardownTheGpuOutlasted: Send {
    /// Whether the GPU is done with everything the teardown holds, read
    /// without waiting. An error means it cannot be known, as on a lost
    /// device, and the teardown is left as it is.
    fn the_gpu_is_done(&self) -> VideoResult<bool>;

    /// Let go of everything the teardown holds. Every other teardown waits
    /// behind it.
    ///
    /// # Safety
    /// [`Self::the_gpu_is_done`] answered `true`, and nothing was submitted
    /// for what the teardown holds since.
    unsafe fn let_go_of_everything(self: Box<Self>);
}

/// Hand `teardown`, named `teardown_name` in the log, to the process's
/// reaper, and return at once.
pub fn hand_a_teardown_the_gpu_outlasted_to_the_reaper(
    teardown_name: String,
    teardown: Box<dyn TeardownTheGpuOutlasted>,
) {
    static REAPER_OF_THE_PROCESS: LazyLock<StalledTeardownReaper> = LazyLock::new(|| {
        StalledTeardownReaper::reading_every(
            EVERY_HELD_TEARDOWN_IS_READ_EVERY,
            LONGEST_A_TEARDOWN_IS_HELD,
        )
    });
    REAPER_OF_THE_PROCESS.take_over(teardown_name, teardown);
}

/// The teardowns a reaper holds and the pace of its thread.
pub(crate) struct StalledTeardownReaper {
    shared: Arc<SharedWithTheReaperThread>,
}

struct SharedWithTheReaperThread {
    read_every: Duration,
    longest_held: Duration,
    teardowns: Mutex<TeardownsTheReaperHolds>,
}

#[derive(Default)]
struct TeardownsTheReaperHolds {
    /// Those handed over since the thread last read, and those it goes on
    /// holding between two reads.
    held: Vec<HeldTeardown>,
    a_thread_reads_them: bool,
}

struct HeldTeardown {
    teardown_name: String,
    handed_over_at: Instant,
    /// Never dropped with what holds it, so nothing but
    /// [`let_go_of_a_teardown`] frees what the GPU may still use, a panic of
    /// the reaper's thread included.
    teardown: ManuallyDrop<Box<dyn TeardownTheGpuOutlasted>>,
}

/// What one read of a held teardown comes to.
enum TeardownRead {
    TheGpuIsDone,
    StillOnTheGpu,
    LeftAsItIs { why: String },
}

impl StalledTeardownReaper {
    /// A reaper reading every held teardown each `read_every` and holding
    /// each at most `longest_held`.
    pub(crate) fn reading_every(read_every: Duration, longest_held: Duration) -> Self {
        Self {
            shared: Arc::new(SharedWithTheReaperThread {
                read_every,
                longest_held,
                teardowns: Mutex::new(TeardownsTheReaperHolds::default()),
            }),
        }
    }

    /// Hold `teardown` until the GPU is done with it, starting the thread
    /// unless it runs already. With no thread to be had, the teardown is held
    /// until the next one handed over starts one.
    pub(crate) fn take_over(
        &self,
        teardown_name: String,
        teardown: Box<dyn TeardownTheGpuOutlasted>,
    ) {
        let mut teardowns = self.shared.teardowns.lock();
        teardowns.held.push(HeldTeardown {
            teardown_name,
            handed_over_at: Instant::now(),
            teardown: ManuallyDrop::new(teardown),
        });
        if teardowns.a_thread_reads_them {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let started = std::thread::Builder::new()
            .name("stalled-teardown-reaper".to_string())
            .spawn(move || read_the_held_teardowns_until_none_is_left(&shared));
        match started {
            Ok(_never_joined) => teardowns.a_thread_reads_them = true,
            Err(refusal) => tracing::error!(
                "the stalled teardown reaper's thread did not start: {refusal}; what the GPU \
                 outlasted is left as it is until another teardown is handed over"
            ),
        }
    }

    /// Whether the reaper's thread runs, as it does while it holds a teardown.
    #[cfg(test)]
    pub(crate) fn its_thread_runs(&self) -> bool {
        self.shared.teardowns.lock().a_thread_reads_them
    }
}

fn read_the_held_teardowns_until_none_is_left(shared: &SharedWithTheReaperThread) {
    loop {
        std::thread::sleep(shared.read_every);
        // Read, and let go of, with the lock released: a session tearing down
        // never waits for another's teardown to be let go of.
        let held = std::mem::take(&mut shared.teardowns.lock().held);
        let mut still_held = Vec::with_capacity(held.len());
        for teardown in held {
            match read_a_held_teardown(&teardown, shared.longest_held) {
                // SAFETY: just read, and a held teardown submits nothing.
                TeardownRead::TheGpuIsDone => unsafe { let_go_of_a_teardown(teardown) },
                TeardownRead::StillOnTheGpu => still_held.push(teardown),
                TeardownRead::LeftAsItIs { why } => tracing::error!(
                    "{}: {why}; what it holds is left as it is until the process ends",
                    teardown.teardown_name
                ),
            }
        }
        let mut teardowns = shared.teardowns.lock();
        teardowns.held.append(&mut still_held);
        if teardowns.held.is_empty() {
            teardowns.a_thread_reads_them = false;
            return;
        }
    }
}

fn read_a_held_teardown(held: &HeldTeardown, longest_held: Duration) -> TeardownRead {
    let read = catch_unwind(AssertUnwindSafe(|| held.teardown.the_gpu_is_done()));
    let held_for = held.handed_over_at.elapsed();
    match read {
        Ok(Ok(true)) => TeardownRead::TheGpuIsDone,
        Ok(Ok(false)) if held_for < longest_held => TeardownRead::StillOnTheGpu,
        Ok(Ok(false)) => TeardownRead::LeftAsItIs {
            why: format!("the GPU still holds its work {held_for:?} after it was handed over"),
        },
        Ok(Err(unread)) => TeardownRead::LeftAsItIs {
            why: format!("whether the GPU is done with its work cannot be read: {unread}"),
        },
        Err(_panic) => TeardownRead::LeftAsItIs {
            why: "reading whether the GPU is done with its work panicked".to_string(),
        },
    }
}

/// Let go of what `held` holds. A panic is logged and the reaper goes on with
/// the rest.
///
/// # Safety
/// The GPU was read to be done with `held`, which the reaper alone holds.
unsafe fn let_go_of_a_teardown(held: HeldTeardown) {
    let HeldTeardown {
        teardown_name,
        handed_over_at,
        teardown,
    } = held;
    let teardown = ManuallyDrop::into_inner(teardown);
    // SAFETY: as this function's caller vouches.
    let let_go = AssertUnwindSafe(move || unsafe { teardown.let_go_of_everything() });
    if catch_unwind(let_go).is_err() {
        tracing::error!("{teardown_name}: letting go of what its stalled teardown held panicked");
        return;
    }
    tracing::info!(
        "{teardown_name}: the GPU finished, so what its stalled teardown held was let go of \
         {:?} after it was handed over",
        handed_over_at.elapsed()
    );
}
