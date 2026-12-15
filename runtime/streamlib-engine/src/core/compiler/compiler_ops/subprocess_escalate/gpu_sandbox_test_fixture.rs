// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The sandbox over this machine's GPU the escalate handlers' GPU tests run
//! against.

use crate::core::context::{GpuContext, GpuContextLimitedAccess};

/// This machine's GPU, which every machine running these tests has, the
/// bundled software device at least: a test needing it fails, naming
/// itself, where there is none, rather than passing having run nothing.
pub(super) fn a_gpu() -> GpuContext {
    match GpuContext::init_for_platform_sync() {
        Ok(gpu) => gpu,
        Err(no_gpu) => panic!("the rig must produce a GPU context for this test: {no_gpu}"),
    }
}

/// The sandbox over [`a_gpu`].
pub(super) fn a_gpu_sandbox() -> GpuContextLimitedAccess {
    GpuContextLimitedAccess::new(a_gpu())
}
