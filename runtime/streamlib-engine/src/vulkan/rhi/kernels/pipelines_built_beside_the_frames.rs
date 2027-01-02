// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Pipelines built on threads of their own, so that no frame waits on a driver, which can take
//! seconds over one large shader.

use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::panic::AssertUnwindSafe;
use std::sync::LazyLock;

use parking_lot::Mutex;

use crate::core::logging::carrying_this_threads_project_log_route_entry;
use crate::vulkan::rhi::for_those_this_thread_works_for;

/// One pipeline to build.
type Build = Box<dyn FnOnce() + Send>;

/// How many build at once: a quarter of the machine's cores, as the project runs beside them, and
/// no more than four.
static MOST_BUILT_AT_ONCE: LazyLock<usize> = LazyLock::new(|| {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    (cores / 4).clamp(1, 4)
});

static BUILDS: Mutex<Builds> = Mutex::new(Builds {
    waiting: VecDeque::new(),
    threads: 0,
});

/// The builds no thread has begun, the next one first, and how many threads are at them.
struct Builds {
    waiting: VecDeque<Build>,
    threads: usize,
}

/// Run `build` on a thread of its own, or after those asked for before it where as many as may
/// are building. What it logs goes to the log of this thread's project, and what it builds is the
/// work of those this thread works for.
pub(crate) fn build_beside_the_frames(build: impl FnOnce() + Send + 'static) {
    let mut builds = BUILDS.lock();
    builds
        .waiting
        .push_back(Box::new(carrying_this_threads_project_log_route_entry(
            for_those_this_thread_works_for(build),
        )));
    if builds.threads >= *MOST_BUILT_AT_ONCE {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("pipeline-build".to_owned())
        .spawn(|| {
            while let Some(build) = the_next_build() {
                // A build that panicked, which its hook logged, leaves the thread to the next one.
                let _ = std::panic::catch_unwind(AssertUnwindSafe(build));
            }
        });
    match spawned {
        Ok(_) => builds.threads += 1,
        Err(refusal) => {
            tracing::warn!(%refusal, "no thread to build a pipeline on, which waits for the next");
        }
    }
}

/// The next build, or `None` for a thread to end, counted out in the same breath, so that one asked
/// for from then on has a thread of its own.
fn the_next_build() -> Option<Build> {
    let mut builds = BUILDS.lock();
    let next = builds.waiting.pop_front();
    if next.is_none() {
        builds.threads -= 1;
    }
    next
}

/// Wait until every build asked for has ended.
#[cfg(test)]
pub(crate) fn wait_until_none_is_building() {
    while BUILDS.lock().threads > 0 {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Have every build asked for from here on wait until what this answers is dropped.
#[cfg(test)]
pub(crate) fn hold_every_build() -> std::sync::mpsc::Sender<()> {
    let (holding, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Arc::new(Mutex::new(held));
    for _ in 0..*MOST_BUILT_AT_ONCE {
        let held = std::sync::Arc::clone(&held);
        build_beside_the_frames(move || {
            let _ = held.lock().recv();
        });
    }
    holding
}
