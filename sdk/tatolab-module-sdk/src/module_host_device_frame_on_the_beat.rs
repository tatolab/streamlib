// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How a node that captures from a device writes each frame on its project's beat: while the
//! project's clock names the node as the one whose device frames drive its beat, what the write
//! publishes carries the tick the frame's place in the device's sequence maps to, and the tick
//! is published once the frame is written.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use crate::module_host::ModuleHost;
use crate::module_host_table_abi::{MODULE_HOST_TABLE_STATUS_OK, ModuleHostTableStatus};

/// The write a [`ModuleHost::write_on_a_device_frame`] hands the host, and what it returned or
/// how it panicked once the host called it.
struct DeviceFrameWriteHandedToTheHost<Write, Written> {
    write: Option<Write>,
    written: Option<std::thread::Result<Written>>,
}

unsafe extern "C" fn write_the_device_frame<Write: FnOnce() -> Written, Written>(
    write_context: *mut c_void,
) -> ModuleHostTableStatus {
    // SAFETY: the context is the `DeviceFrameWriteHandedToTheHost` the module handed the verb,
    // live and not otherwise borrowed for the length of the call.
    let handed =
        unsafe { &mut *write_context.cast::<DeviceFrameWriteHandedToTheHost<Write, Written>>() };
    if let Some(write) = handed.write.take() {
        handed.written = Some(catch_unwind(AssertUnwindSafe(write)));
    }
    MODULE_HOST_TABLE_STATUS_OK
}

impl ModuleHost {
    /// Run `write`, which writes the device frame of place `sequence` in its device's sequence,
    /// counting the frames the device dropped, captured at `capture_machine_ns`, a reading of
    /// [`ModuleHost::monotonic_now_ns`]'s clock such as the device's capture stamp: on the tick
    /// of the project's beat the frame maps to while the project's clock names this node as its
    /// beat source, the tick published once `write` returns; as it is otherwise. A panic in
    /// `write` unwinds out of this call.
    pub fn write_on_a_device_frame<Write: FnOnce() -> Written, Written>(
        &self,
        sequence: u64,
        capture_machine_ns: i64,
        write: Write,
    ) -> Written {
        let mut handed = DeviceFrameWriteHandedToTheHost {
            write: Some(write),
            written: None,
        };
        // SAFETY: the node host is retained by `self`; the context outlives the call, and the
        // host calls the write on this thread before it returns.
        unsafe {
            (self
                .module_host_table
                .device_frame_write_on_the_projects_beat)(
                self.module_host_table.node_host,
                sequence,
                capture_machine_ns,
                write_the_device_frame::<Write, Written>,
                std::ptr::from_mut(&mut handed).cast(),
            )
        };
        match handed.written {
            Some(Ok(written)) => written,
            Some(Err(panic)) => resume_unwind(panic),
            None => {
                let write = handed
                    .write
                    .take()
                    .expect("a write the host never called is still held");
                write()
            }
        }
    }
}
