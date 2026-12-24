// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Acceleration structures and ray-tracing kernels a helper process builds and
//! traces.

mod ray_tracing_kernel_ops;
#[cfg(test)]
mod tests;

pub(super) use ray_tracing_kernel_ops::{
    handle_register_acceleration_structure_blas, handle_register_acceleration_structure_tlas,
    handle_register_ray_tracing_kernel, handle_run_ray_tracing_kernel,
};
