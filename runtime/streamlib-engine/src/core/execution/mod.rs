// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Execution configuration and runtime loop.

#[cfg(test)]
mod continuous_runs_across_what_drives_the_beat_tests;
pub(crate) mod continuous_runs_on_device_frame_ticks;
pub(crate) mod continuous_runs_on_what_function_nodes_answer;
pub mod continuous_schedule;
pub mod node_scheduling_loop;
mod reactive_loop_waiter;
pub(crate) mod reactive_runs_on_the_beat;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod readable_wake_descriptor;
#[cfg(all(test, unix))]
mod runs_again_for_what_a_run_left_tests;
#[cfg(test)]
mod runs_in_steps_tests;
pub mod thread_runner;

pub use streamlib_node_schema::{ExecutionConfig, ProcessExecution, ThreadPriority};
pub use thread_runner::run_node_loop;
