// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The verbs a node's native code marks a recording through, from any thread it owns or is called
//! back on: each notes the moment and returns, neither locking, allocating nor waiting.

use std::ffi::c_void;
use std::num::NonZeroU64;

use tatolab_module_sdk::module_host_table_abi::{
    ModuleHostTableBytes, ModuleHostTableTimedBlockHandle, ModuleHostTableUtf8,
};

use super::node_host_of;
use crate::python_helper_project_clock::this_helpers_project_is_recorded;

/// The bytes of `name`, UTF-8 or not, since a mark is never refused.
///
/// # Safety
///
/// `name` names readable bytes that outlive `'call`.
unsafe fn bytes_of<'call>(name: ModuleHostTableUtf8) -> &'call [u8] {
    let ModuleHostTableUtf8 { bytes, length } = name;
    // SAFETY: the caller's contract.
    unsafe { ModuleHostTableBytes { bytes, length }.as_slice() }
}

pub(super) unsafe extern "C" fn block_begin(
    node_host: *mut c_void,
    name: ModuleHostTableUtf8,
) -> ModuleHostTableTimedBlockHandle {
    // SAFETY: the SDK hands a retained node host and a view live for the call.
    let (node_host, name) = unsafe { (node_host_of(node_host), bytes_of(name)) };
    let block = node_host
        .loss_count_board_writer
        .as_ref()
        .and_then(|board| {
            board.begin_a_block_without_waiting(name, this_helpers_project_is_recorded())
        });
    ModuleHostTableTimedBlockHandle {
        value: block.map_or(0, NonZeroU64::get),
    }
}

pub(super) unsafe extern "C" fn block_end(
    node_host: *mut c_void,
    block: ModuleHostTableTimedBlockHandle,
    failed: u32,
) {
    // SAFETY: the SDK hands a retained node host.
    let node_host = unsafe { node_host_of(node_host) };
    if let Some((board, block)) = node_host
        .loss_count_board_writer
        .as_ref()
        .zip(NonZeroU64::new(block.value))
    {
        board.finish_a_block_without_waiting(
            block,
            failed != 0,
            this_helpers_project_is_recorded(),
        );
    }
}

pub(super) unsafe extern "C" fn report_value(
    node_host: *mut c_void,
    name: ModuleHostTableUtf8,
    value: f64,
) {
    // SAFETY: the SDK hands a retained node host and a view live for the call.
    let (node_host, name) = unsafe { (node_host_of(node_host), bytes_of(name)) };
    if let Some(board) = node_host
        .loss_count_board_writer
        .as_ref()
        .filter(|_| this_helpers_project_is_recorded())
    {
        board.write_a_value_without_waiting(name, value);
    }
}
