// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a node that captures from a device writes each frame on its project's beat: while the
//! project's clock names the node as the one whose device frames drive its beat, what the write
//! publishes carries the tick the frame's place in the device's sequence maps to, and the tick
//! is published once the frame is written.

use std::any::Any;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use crate::module_host::{ModuleHost, ModuleHostLogLevel};
use crate::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_OK, MODULE_HOST_TABLE_STATUS_REFUSED, ModuleHostTableStatus,
};

/// The target the SDK logs a device frame written off the beat under.
const DEVICE_FRAME_LOG_TARGET: &str = "tatolab_module_sdk::device_frame_on_the_beat";

/// The write a [`ModuleHost::write_on_a_device_frame`] hands the host, then what came of it.
enum DeviceFrameWriteHandedToTheHost<Write, Written, Failure> {
    /// The host has not called it.
    NotYetCalled(Write),
    /// The host called it, and it is running.
    Running,
    /// The host called it, and it returned this.
    Returned(Result<Written, Failure>),
    /// The host called it, and it panicked with this.
    Panicked(Box<dyn Any + Send>),
}

/// What the host calls to write the frame: `OK` once the write wrote it, `REFUSED` when it
/// failed, panicked, or was called before or while it runs, so the host publishes no tick for it.
unsafe extern "C" fn write_the_device_frame<Write, Written, Failure>(
    write_context: *mut c_void,
) -> ModuleHostTableStatus
where
    Write: FnOnce() -> Result<Written, Failure>,
{
    // SAFETY: the context is the `DeviceFrameWriteHandedToTheHost` the module handed the verb,
    // live and not otherwise borrowed for the length of the call.
    let handed = unsafe {
        &mut *write_context.cast::<DeviceFrameWriteHandedToTheHost<Write, Written, Failure>>()
    };
    match std::mem::replace(handed, DeviceFrameWriteHandedToTheHost::Running) {
        DeviceFrameWriteHandedToTheHost::NotYetCalled(write) => {
            let (came_of_it, status) = match catch_unwind(AssertUnwindSafe(write)) {
                Ok(Ok(written)) => (
                    DeviceFrameWriteHandedToTheHost::Returned(Ok(written)),
                    MODULE_HOST_TABLE_STATUS_OK,
                ),
                Ok(Err(failure)) => (
                    DeviceFrameWriteHandedToTheHost::Returned(Err(failure)),
                    MODULE_HOST_TABLE_STATUS_REFUSED,
                ),
                Err(panic) => (
                    DeviceFrameWriteHandedToTheHost::Panicked(panic),
                    MODULE_HOST_TABLE_STATUS_REFUSED,
                ),
            };
            *handed = came_of_it;
            status
        }
        called_before => {
            *handed = called_before;
            MODULE_HOST_TABLE_STATUS_REFUSED
        }
    }
}

impl ModuleHost {
    /// Run `write`, which writes the device frame of place `sequence` in its device's sequence,
    /// counting the frames the device dropped, captured at `capture_machine_ns`, a reading of
    /// [`ModuleHost::monotonic_now_ns`]'s clock such as the device's capture stamp: on the tick
    /// of the project's beat the frame maps to while the project's clock names this node as its
    /// beat source, the tick published once `write` returns `Ok`; as it is otherwise. A write
    /// that fails publishes no tick, and a panic in it unwinds out of this call.
    pub fn write_on_a_device_frame<Write, Written, Failure>(
        &self,
        sequence: u64,
        capture_machine_ns: i64,
        write: Write,
    ) -> Result<Written, Failure>
    where
        Write: FnOnce() -> Result<Written, Failure>,
    {
        let mut handed = DeviceFrameWriteHandedToTheHost::NotYetCalled(write);
        // SAFETY: the node host is retained by `self`; the context outlives the call, and the
        // host calls the write on this thread before it returns.
        let status = unsafe {
            (self
                .module_host_table
                .device_frame_write_on_the_projects_beat)(
                self.module_host_table.node_host,
                sequence,
                capture_machine_ns,
                write_the_device_frame::<Write, Written, Failure>,
                std::ptr::from_mut(&mut handed).cast(),
            )
        };
        match handed {
            DeviceFrameWriteHandedToTheHost::Returned(written) => written,
            DeviceFrameWriteHandedToTheHost::Panicked(panic) => resume_unwind(panic),
            DeviceFrameWriteHandedToTheHost::Running => {
                unreachable!("the write is no longer running once the host's verb returns")
            }
            DeviceFrameWriteHandedToTheHost::NotYetCalled(write) => {
                self.log(
                    ModuleHostLogLevel::Debug,
                    DEVICE_FRAME_LOG_TARGET,
                    &format!(
                        "the host answered status {status} without writing device frame \
                         {sequence}, so it is written off the project's beat"
                    ),
                );
                write()
            }
        }
    }
}
