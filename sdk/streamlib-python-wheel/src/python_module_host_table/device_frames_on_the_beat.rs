// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The module host table's write of a device frame on the project's beat: the parent decides the
//! frame's tick with its clock held, the write runs on that tick in this helper, so every message
//! it publishes carries it, and the parent is told the frame is written, so it publishes the
//! tick only with the frame there to read.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};

use streamlib::sdk::execution::continuous_schedule::{
    TickOfARun, WhatTheTickCounts, run_on_a_tick,
};
use tatolab_module_sdk::module_host_table_abi::{
    ModuleHostTableDeviceFrameWrite, ModuleHostTableStatus,
};

use crate::helper_process_native_escalate_channel::HelperProcessNativeEscalateChannel;
use crate::python_helper_project_clock::helper_project_clock_names_a_beat_source;

/// Whether a failure to reach the parent about a device frame was logged; later ones are not.
static A_DEVICE_FRAME_FAILURE_WAS_LOGGED: AtomicBool = AtomicBool::new(false);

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
    match the_tick_the_parent_decides(&native_escalate_channel, sequence, capture_machine_ns) {
        Ok(Some(tick)) => {
            let written = run_on_a_tick(tick, write);
            if let Err(refusal) = native_escalate_channel.request_from_parent(serde_json::json!({
                "op": "report_the_device_frame_written",
                "tick_index": tick.index,
            })) {
                log_a_device_frame_failure_once(&format!(
                    "the parent was not told a device frame on the project's beat is written: \
                     {refusal}"
                ));
            }
            written
        }
        Ok(None) => write(),
        Err(refusal) => {
            log_a_device_frame_failure_once(&format!(
                "the parent did not decide a device frame's tick of the project's beat: {refusal}"
            ));
            write()
        }
    }
}

/// The tick of the project's beat the parent decides the frame of `sequence`, captured at
/// `capture_machine_ns`, is written on; `None` when the project's beat source does not name this
/// helper's node.
fn the_tick_the_parent_decides(
    native_escalate_channel: &HelperProcessNativeEscalateChannel,
    sequence: u64,
    capture_machine_ns: i64,
) -> Result<Option<TickOfARun>, String> {
    let answer = native_escalate_channel.request_from_parent(serde_json::json!({
        "op": "decide_the_beat_tick_of_a_device_frame",
        "sequence": sequence,
        "capture_machine_ns": capture_machine_ns,
    }))?;
    let Some(tick) = answer.get("beat_tick_of_a_device_frame") else {
        return Ok(None);
    };
    let field = |name: &str| {
        tick.get(name)
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| format!("the parent's tick of a device frame has no `{name}`: {tick}"))
    };
    Ok(Some(TickOfARun {
        index: field("index")?,
        pace_ns: field("pace_ns")?,
        dt_ns: field("dt_ns")?,
        ticks_skipped: u64::try_from(field("ticks_skipped")?).unwrap_or(0),
        counts: WhatTheTickCounts::TheProjectsBeat,
    }))
}

fn log_a_device_frame_failure_once(words: &str) {
    if !A_DEVICE_FRAME_FAILURE_WAS_LOGGED.swap(true, Ordering::Relaxed) {
        tracing::warn!("{words}");
    }
}
