// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Compute, graphics and ray tracing kernels, their pipeline cache and acceleration structures.

#[cfg(all(test, any(target_os = "linux", target_os = "windows")))]
pub(crate) mod a_release_while_gpu_work_is_held_back_test_fixture;

pub(super) mod kernel_pipeline_shared_by_its_descriptor_rings;
pub(super) mod pipeline_counting_in_its_shader;
pub(super) mod pipelines_built_beside_the_frames;
pub(super) mod vulkan_acceleration_structure;
pub(super) mod vulkan_compute_kernel;
pub(super) mod vulkan_graphics_kernel;
pub(super) mod vulkan_kernel_capability_refusal;
pub(super) mod vulkan_kernel_samplers;
#[cfg(test)]
mod vulkan_kernel_samplers_tests;
pub(super) mod vulkan_pipeline_cache_on_disk;
pub(super) mod vulkan_ray_tracing_kernel;
