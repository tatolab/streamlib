// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The module host table's write of a device frame on the project's beat: the parent decides the
//! frame's tick with its clock held, the write runs on that tick in this helper, so every message
//! it publishes carries it, and the parent is told the frame is written, so it publishes the
//! tick only with the frame there to read. A write that does not answer `OK` wrote no frame, so
//! the parent is not told, and publishes no tick for it.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use streamlib::sdk::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, run_on_a_tick,
};
use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_OK, ModuleHostTableDeviceFrameWrite, ModuleHostTableStatus,
};

use crate::helper_process_native_escalate_channel::HelperProcessNativeEscalateChannel;
use crate::python_helper_project_clock::helper_project_clock_names_a_beat_source;

/// Whether a failure to reach the parent about a device frame was logged; later ones are not.
static A_DEVICE_FRAME_FAILURE_WAS_LOGGED: AtomicBool = AtomicBool::new(false);

/// The parent's answer to which tick a device frame is written on.
#[derive(Debug, Deserialize)]
struct TheParentsAnswerOfADeviceFramesTick {
    /// Absent when the project's beat source does not name this helper's node.
    beat_tick_of_a_device_frame: Option<TheTickTheParentDecided>,
}

/// The tick the parent decided a device frame is written on, as a run on it reads it.
#[derive(Debug, Clone, Copy, Deserialize)]
struct TheTickTheParentDecided {
    index: i64,
    pace_ns: i64,
    dt_ns: i64,
    ticks_skipped: u64,
}

impl From<TheTickTheParentDecided> for TickOfARun {
    fn from(decided: TheTickTheParentDecided) -> Self {
        Self {
            index: decided.index,
            pace_ns: decided.pace_ns,
            dt_ns: decided.dt_ns,
            ticks_skipped: decided.ticks_skipped,
            counts: WhatTheTickCounts::TheProjectsBeat,
        }
    }
}

/// The parent's answer to a device frame written.
#[derive(Debug, Deserialize)]
struct TheParentsAnswerOfADeviceFrameWritten {
    device_frame_reported: Option<bool>,
}

pub(super) unsafe extern "C" fn device_frame_write_on_the_projects_beat(
    _node_host: *mut c_void,
    sequence: u64,
    capture_machine_ns: i64,
    write: ModuleHostTableDeviceFrameWrite,
    write_context: *mut c_void,
) -> ModuleHostTableStatus {
    // SAFETY: the module's write and its context, live for the call, called once.
    let write = || unsafe { write(write_context) };
    if !helper_project_clock_names_a_beat_source() {
        return write();
    }
    let Some(native_escalate_channel) =
        HelperProcessNativeEscalateChannel::of_this_helper_process()
    else {
        log_a_device_frame_failure_once(
            "this helper was started without a native escalate channel to its parent, so its \
             device frames cannot drive the project's beat",
        );
        return write();
    };
    write_on_the_tick_the_parent_decides(
        |request| native_escalate_channel.request_from_parent(request),
        sequence,
        capture_machine_ns,
        write,
    )
}

/// Ask the parent, through `ask_the_parent`, the tick the frame of place `sequence`, captured at
/// `capture_machine_ns`, is written on; run `write` on it; and, once `write` answers `OK`, tell
/// the parent the frame is written. With no tick to write on, `write` runs as it would alone.
pub(super) fn write_on_the_tick_the_parent_decides(
    mut ask_the_parent: impl FnMut(serde_json::Value) -> Result<serde_json::Value, String>,
    sequence: u64,
    capture_machine_ns: i64,
    write: impl FnOnce() -> ModuleHostTableStatus,
) -> ModuleHostTableStatus {
    let decided = ask_the_parent(serde_json::json!({
        "op": "decide_the_beat_tick_of_a_device_frame",
        "sequence": sequence,
        "capture_machine_ns": capture_machine_ns,
    }))
    .and_then(the_parents_answer_read_as::<TheParentsAnswerOfADeviceFramesTick>);
    let tick = match decided {
        Ok(answer) => answer.beat_tick_of_a_device_frame.map(TickOfARun::from),
        Err(refusal) => {
            log_a_device_frame_failure_once(&format!(
                "the parent did not decide a device frame's tick of the project's beat: {refusal}"
            ));
            None
        }
    };
    let Some(tick) = tick else {
        return write();
    };
    let status = run_on_a_tick(tick, write);
    if status != MODULE_HOST_TABLE_STATUS_OK {
        tracing::debug!(
            sequence,
            tick = tick.index,
            status,
            "a device frame's write wrote no frame, so its tick is not published"
        );
        return status;
    }
    let told = ask_the_parent(serde_json::json!({
        "op": "report_the_device_frame_written",
        "tick_index": tick.index,
    }))
    .and_then(the_parents_answer_read_as::<TheParentsAnswerOfADeviceFrameWritten>);
    match told {
        Ok(TheParentsAnswerOfADeviceFrameWritten {
            device_frame_reported: Some(false),
        }) => tracing::debug!(
            sequence,
            tick = tick.index,
            "the parent no longer waited on this device frame, so its tick is not published"
        ),
        Ok(_) => {}
        Err(refusal) => log_a_device_frame_failure_once(&format!(
            "the parent was not told a device frame on the project's beat is written: {refusal}"
        )),
    }
    status
}

/// The parent's `answer` read as a `T`, or why it could not be.
fn the_parents_answer_read_as<T: serde::de::DeserializeOwned>(
    answer: serde_json::Value,
) -> Result<T, String> {
    serde_json::from_value(answer)
        .map_err(|unreadable| format!("its answer could not be read: {unreadable}"))
}

fn log_a_device_frame_failure_once(words: &str) {
    if !A_DEVICE_FRAME_FAILURE_WAS_LOGGED.swap(true, Ordering::Relaxed) {
        tracing::warn!("{words}");
    }
}
