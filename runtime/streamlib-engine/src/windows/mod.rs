// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Windows-specific implementations.

pub(crate) mod computer_name;
pub(crate) mod media_clock;
pub(crate) mod refusing_audio_device_backend;
pub(crate) mod refusing_video_device_backend;
pub(crate) mod shutdown_asked_for_by_windows;
pub(crate) mod system_memory_available;
pub(crate) mod thread_priority;
pub(crate) mod timer_resolution_and_power_throttling;
