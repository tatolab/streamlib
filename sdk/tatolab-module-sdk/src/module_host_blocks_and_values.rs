// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a module's native half measures of its own code, shown in a recording of its node's
//! project. None of it locks, allocates or waits, so a device's callback measures itself too.

use std::marker::PhantomData;

use crate::module_host::ModuleHost;
use crate::module_host_table_abi::{ModuleHostTableTimedBlockHandle, ModuleHostTableUtf8};

/// A block being timed on this thread, over as it is dropped. See [`ModuleHost::timed_block`].
#[must_use = "a block is timed until this is dropped"]
#[derive(Debug)]
pub struct ModuleHostTimedBlock<'host> {
    module_host: &'host ModuleHost,
    handle: ModuleHostTableTimedBlockHandle,
    began_as_the_thread_panicked: bool,
    /// Its thread is the one it began on.
    stays_on_its_thread: PhantomData<*const ()>,
}

impl ModuleHost {
    /// Time what this thread does until the answer is dropped, as the block `name`.
    ///
    /// A recording of the node's project draws it under the node, inside the block around it on
    /// the same thread, and the graph shows the name's average among the node's timings while there is room. One
    /// dropped as its thread panics is marked. Never refused: a name is cut to 64 bytes of UTF-8,
    /// and past 256 names a node's others go by `other names`.
    pub fn timed_block(&self, name: &str) -> ModuleHostTimedBlock<'_> {
        // SAFETY: the node host is retained by `self`; the view is live for the call.
        let handle = unsafe {
            (self.module_host_table.block_begin)(
                self.module_host_table.node_host,
                ModuleHostTableUtf8::of(name),
            )
        };
        ModuleHostTimedBlock {
            module_host: self,
            handle,
            began_as_the_thread_panicked: std::thread::panicking(),
            stays_on_its_thread: PhantomData,
        }
    }

    /// Report that what `name` names is `value` now, such as how full a buffer is.
    ///
    /// Studio shows the last value of each name as the project runs, and a recording draws them as a
    /// stepped line. Never refused, its names as [`Self::timed_block`]'s are; a value that is not a
    /// number is left out.
    pub fn report_value(&self, name: &str, value: f64) {
        // SAFETY: the node host is retained by `self`; the view is live for the call.
        unsafe {
            (self.module_host_table.report_value)(
                self.module_host_table.node_host,
                ModuleHostTableUtf8::of(name),
                value,
            )
        }
    }
}

impl Drop for ModuleHostTimedBlock<'_> {
    fn drop(&mut self) {
        let failed = std::thread::panicking() && !self.began_as_the_thread_panicked;
        let table = &self.module_host.module_host_table;
        // SAFETY: the node host is retained; ends the block this value holds, once.
        unsafe { (table.block_end)(table.node_host, self.handle, u32::from(failed)) };
    }
}
