// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ends of computed values native code holds: taken on the scope's worker as a build of the
//! node's computed value opens a device, and used from any thread once that device stops serving
//! the value the build returned, or the host ends its stream, so the node shows that kind and the
//! value is built again.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use streamlib_scope::{DeviceRefusal, EndOfABuiltValue, the_end_of_the_value_this_build_returns};
use tatolab_module_sdk::ModuleHostWhyTheDeviceRefused;
use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_EMPTY, MODULE_HOST_TABLE_STATUS_ENDED, MODULE_HOST_TABLE_STATUS_OK,
    ModuleHostTableComputedValueEndHandle, ModuleHostTableErrorMessage, ModuleHostTableStatus,
    ModuleHostTableUtf8,
};

use super::{node_host_of, refuse};
use crate::device_refusal_reasons::the_engines_reason;

/// One node's ends of computed values native code holds, by the handle the table hands out.
pub(super) struct ComputedValueEndsHeldByNativeCode {
    ends_by_handle_value: Mutex<HashMap<u64, EndOfABuiltValue>>,
    next_handle_value: AtomicU64,
}

impl Default for ComputedValueEndsHeldByNativeCode {
    fn default() -> Self {
        Self {
            ends_by_handle_value: Mutex::new(HashMap::new()),
            next_handle_value: AtomicU64::new(1),
        }
    }
}

impl ComputedValueEndsHeldByNativeCode {
    fn hold(&self, end: EndOfABuiltValue) -> ModuleHostTableComputedValueEndHandle {
        let value = self.next_handle_value.fetch_add(1, Ordering::Relaxed);
        self.ends_by_handle_value.lock().insert(value, end);
        ModuleHostTableComputedValueEndHandle { value }
    }

    /// End the value `handle` names with `end`; whether it ended it, or `None` for a handle that
    /// names no end.
    fn end(
        &self,
        handle: ModuleHostTableComputedValueEndHandle,
        end: impl FnOnce(&EndOfABuiltValue) -> bool,
    ) -> Option<bool> {
        self.ends_by_handle_value.lock().get(&handle.value).map(end)
    }

    fn release(&self, handle: ModuleHostTableComputedValueEndHandle) {
        let released = self.ends_by_handle_value.lock().remove(&handle.value);
        drop(released);
    }
}

pub(super) unsafe extern "C" fn computed_value_end_of_the_value_being_built(
    node_host: *mut c_void,
    computed_value_end: *mut ModuleHostTableComputedValueEndHandle,
    error_message: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    // SAFETY: the SDK hands a retained node host.
    let node_host = unsafe { node_host_of(node_host) };
    let Some(end) = the_end_of_the_value_this_build_returns() else {
        return unsafe {
            refuse(
                error_message,
                "no build of a computed value of this node runs on this thread: take the end of \
                 its value in the build, as it opens what the value holds",
            )
        };
    };
    let handle = node_host.computed_value_ends.hold(end);
    // SAFETY: the SDK hands a live slot for the handle.
    match unsafe { computed_value_end.as_mut() } {
        Some(slot) => {
            *slot = handle;
            MODULE_HOST_TABLE_STATUS_OK
        }
        None => {
            node_host.computed_value_ends.release(handle);
            unsafe { refuse(error_message, "no slot was handed for the end's handle") }
        }
    }
}

pub(super) unsafe extern "C" fn computed_value_end_by_its_device(
    node_host: *mut c_void,
    computed_value_end: ModuleHostTableComputedValueEndHandle,
    device_status: ModuleHostTableStatus,
    words: ModuleHostTableUtf8,
    error_message: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    // SAFETY: the SDK hands a retained node host.
    let node_host = unsafe { node_host_of(node_host) };
    // SAFETY: the SDK hands a view live for the call.
    let Ok(words) = (unsafe { words.as_str() }) else {
        return unsafe { refuse(error_message, "the device stream's words are not UTF-8") };
    };
    let ended = if device_status == MODULE_HOST_TABLE_STATUS_ENDED {
        node_host
            .computed_value_ends
            .end(computed_value_end, |end| end.ended_by_the_runtime(words))
    } else {
        let Some(why) = ModuleHostWhyTheDeviceRefused::of_the_status(device_status) else {
            return unsafe {
                refuse(
                    error_message,
                    &format!(
                        "status {device_status} names no reason a device stream stops serving a \
                         value"
                    ),
                )
            };
        };
        let refusal = DeviceRefusal::new(the_engines_reason(why), words);
        node_host
            .computed_value_ends
            .end(computed_value_end, |end| end.ended_by_its_device(refusal))
    };
    match ended {
        Some(true) => MODULE_HOST_TABLE_STATUS_OK,
        Some(false) => MODULE_HOST_TABLE_STATUS_EMPTY,
        None => unsafe {
            refuse(
                error_message,
                &format!(
                    "computed value end {} names no end this node holds",
                    computed_value_end.value
                ),
            )
        },
    }
}

pub(super) unsafe extern "C" fn computed_value_end_release(
    node_host: *mut c_void,
    computed_value_end: ModuleHostTableComputedValueEndHandle,
) {
    // SAFETY: the SDK hands a retained node host.
    unsafe { node_host_of(node_host) }
        .computed_value_ends
        .release(computed_value_end);
}
