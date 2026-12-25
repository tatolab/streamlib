// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The surface-export stagings a helper process opens, refills and copies
//! back: device-local for an external device API, host-visible for the CPU.

#[cfg(all(test, target_os = "linux"))]
mod answered_at_its_submit_tests;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(all(test, target_os = "linux"))]
mod tests;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(super) use linux::{
    handle_copy_device_export_staging_back_to_surface, handle_open_cpu_readback_staging,
    handle_open_device_export_staging, handle_refill_device_export_staging,
    handle_run_cpu_readback_copy,
};
#[cfg(target_os = "macos")]
pub(super) use macos::{
    handle_copy_device_export_staging_back_to_surface, handle_open_cpu_readback_staging,
    handle_open_device_export_staging, handle_refill_device_export_staging,
    handle_run_cpu_readback_copy,
};
#[cfg(target_os = "windows")]
pub(super) use windows::{
    handle_copy_device_export_staging_back_to_surface, handle_open_cpu_readback_staging,
    handle_open_device_export_staging, handle_refill_device_export_staging,
    handle_run_cpu_readback_copy,
};
