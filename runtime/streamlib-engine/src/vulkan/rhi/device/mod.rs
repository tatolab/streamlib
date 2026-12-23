// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The instance, the device and what is probed or validated on it.

pub(crate) mod device_loss;
#[cfg(all(test, target_os = "linux"))]
pub(super) mod dma_buf_export_test_device_fixture;
#[cfg(target_os = "linux")]
pub mod drm_modifier_probe;
pub(super) mod host_marker;
pub(crate) mod host_waits_on_gpu_work;
pub(super) mod vulkan_device;
pub(super) mod vulkan_device_selection;
pub(super) mod vulkan_instance;
pub(super) mod vulkan_validation_messenger;
pub(crate) mod whose_work_a_queue_submission_carries;
