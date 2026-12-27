// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::core::context::{GpuContext, GpuContextLimitedAccess};

/// The platform's GPU context, or `None` with a line saying `test_name` is
/// skipped where this machine has no GPU device.
pub(crate) fn gpu_or_skip(test_name: &str) -> Option<GpuContext> {
    match GpuContext::init_for_platform_sync() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            println!("{test_name}: no GPU device ({e}) — skipping");
            None
        }
    }
}

/// [`gpu_or_skip`], and `None` too where the device hands no memory to another
/// process or graphics API.
pub(crate) fn gpu_exporting_memory_or_skip(test_name: &str) -> Option<GpuContext> {
    gpu_or_skip(test_name).filter(|gpu| !super::skipped_for_want_of_memory_export(gpu))
}

/// [`gpu_or_skip`] behind the limited capability a helper's escalates run
/// against.
pub(crate) fn gpu_sandbox_or_skip(test_name: &str) -> Option<GpuContextLimitedAccess> {
    gpu_or_skip(test_name).map(GpuContextLimitedAccess::new)
}
