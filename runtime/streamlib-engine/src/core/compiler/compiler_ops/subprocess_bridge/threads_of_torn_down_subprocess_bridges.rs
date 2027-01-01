// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::SubprocessBridge;

/// How often a wait on torn-down bridges' threads looks again at which have
/// ended.
const BRIDGE_THREAD_JOIN_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// The threads one bridge handed back as it was torn down.
pub(super) struct ThreadsOfOneTornDownBridge {
    /// Each ends once the kernel its driver is compiling is built, which can
    /// take many seconds and cannot be cut short.
    pub(super) kernel_build_workers: Vec<JoinHandle<()>>,
    pub(super) every_other: Vec<JoinHandle<()>>,
}

/// The threads of each subprocess bridge torn down, kept until each is joined.
///
/// A bridge thread still running after its bridge's teardown can hold the last
/// reference to GPU memory and free it as it ends, so its owner joins it before
/// the GPU device can be torn down beneath it.
#[derive(Default)]
pub(crate) struct ThreadsOfTornDownSubprocessBridges {
    threads_not_yet_joined: Vec<JoinHandle<()>>,
    kernel_build_workers_not_yet_joined: Vec<JoinHandle<()>>,
    names_of_threads_that_ended_by_panicking: Vec<String>,
}

impl ThreadsOfTornDownSubprocessBridges {
    /// Tear `bridge` down and keep its threads, joining each kept thread that
    /// has already ended.
    pub(crate) fn tear_down_keeping_its_threads(&mut self, bridge: SubprocessBridge) {
        self.join_each_thread_that_has_ended();
        let threads = bridge.tear_down_handing_back_its_threads();
        self.threads_not_yet_joined.extend(threads.every_other);
        self.kernel_build_workers_not_yet_joined
            .extend(threads.kernel_build_workers);
    }

    /// Hand each kernel build still running `grace` from now to
    /// `kernel_builds_left_running`, and join the rest, handing back how many
    /// were left running.
    pub(crate) fn leave_each_kernel_build_outlasting(
        &mut self,
        grace: Duration,
        kernel_builds_left_running: &KernelBuildsLeftRunning,
    ) -> usize {
        let mut builds = Self::default();
        builds.threads_not_yet_joined =
            std::mem::take(&mut self.kernel_build_workers_not_yet_joined);
        let still_running = builds.join_each_thread_ending_within(grace).len();
        self.names_of_threads_that_ended_by_panicking
            .append(&mut builds.names_of_threads_that_ended_by_panicking);
        kernel_builds_left_running.keep(std::mem::take(&mut builds.threads_not_yet_joined));
        still_running
    }

    /// Join each kept thread that ends within `bound`, handing back the name of
    /// each one still running then, which stays kept.
    pub(crate) fn join_each_thread_ending_within(&mut self, bound: Duration) -> Vec<String> {
        let gives_up_at = Instant::now() + bound;
        loop {
            self.join_each_thread_that_has_ended();
            if self.threads_not_yet_joined.is_empty() || Instant::now() >= gives_up_at {
                break;
            }
            std::thread::sleep(BRIDGE_THREAD_JOIN_POLL_INTERVAL);
        }
        self.threads_not_yet_joined
            .iter()
            .map(name_of_a_bridge_thread)
            .collect()
    }

    /// Join every kept thread, however long each runs.
    pub(crate) fn join_every_thread(&mut self) {
        for thread in std::mem::take(&mut self.threads_not_yet_joined) {
            self.join_a_bridge_thread(thread);
        }
    }

    /// The name of each joined thread that had ended by panicking.
    #[cfg(test)]
    pub(crate) fn names_of_threads_that_ended_by_panicking(&self) -> &[String] {
        &self.names_of_threads_that_ended_by_panicking
    }

    fn join_each_thread_that_has_ended(&mut self) {
        let (ended, still_running): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.threads_not_yet_joined)
                .into_iter()
                .partition(JoinHandle::is_finished);
        self.threads_not_yet_joined = still_running;
        let (builds_ended, builds_still_running): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.kernel_build_workers_not_yet_joined)
                .into_iter()
                .partition(JoinHandle::is_finished);
        self.kernel_build_workers_not_yet_joined = builds_still_running;
        for thread in ended.into_iter().chain(builds_ended) {
            self.join_a_bridge_thread(thread);
        }
    }

    fn join_a_bridge_thread(&mut self, thread: JoinHandle<()>) {
        let thread_name = name_of_a_bridge_thread(&thread);
        if thread.join().is_err() {
            tracing::error!("the subprocess bridge thread `{thread_name}` ended by panicking");
            self.names_of_threads_that_ended_by_panicking
                .push(thread_name);
        }
    }
}

/// The kernel builds that outlasted the projects that asked for them.
///
/// A driver cannot be told to stop compiling, so a project closes without its
/// builds and leaves them here, with the owner of the GPU device they compile
/// on. Each releases the kernel it built, unanswered, and its owner tears the
/// device down only once every one has ended.
#[derive(Default)]
pub(crate) struct KernelBuildsLeftRunning(Mutex<ThreadsOfTornDownSubprocessBridges>);

impl KernelBuildsLeftRunning {
    fn keep(&self, kernel_build_workers: Vec<JoinHandle<()>>) {
        let mut kept = self.0.lock();
        kept.join_each_thread_that_has_ended();
        kept.threads_not_yet_joined.extend(kernel_build_workers);
    }

    /// Join each build that ends within `bound`, handing back how many still
    /// run then.
    pub(crate) fn how_many_still_run_after(&self, bound: Duration) -> usize {
        self.0.lock().join_each_thread_ending_within(bound).len()
    }
}

impl std::fmt::Debug for KernelBuildsLeftRunning {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("KernelBuildsLeftRunning")
            .field(&self.0.lock().threads_not_yet_joined.len())
            .finish()
    }
}

impl Drop for ThreadsOfTornDownSubprocessBridges {
    fn drop(&mut self) {
        self.join_each_thread_that_has_ended();
        for thread in self
            .threads_not_yet_joined
            .iter()
            .chain(&self.kernel_build_workers_not_yet_joined)
        {
            tracing::error!(
                "the subprocess bridge thread `{}` is still running as its owner lets go of \
                 it unjoined",
                name_of_a_bridge_thread(thread)
            );
        }
    }
}

fn name_of_a_bridge_thread(thread: &JoinHandle<()>) -> String {
    thread.thread().name().unwrap_or("<unnamed>").to_string()
}
