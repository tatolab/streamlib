// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Compute kernels a helper process registers and dispatches.

mod compute_kernel_ops;
#[cfg(test)]
mod tests;

pub(super) use compute_kernel_ops::{
    DispatchResolvedOnce, declare_one_dispatch_for_a_tick, handle_register_compute_kernel,
    resolve_one_dispatch,
};
