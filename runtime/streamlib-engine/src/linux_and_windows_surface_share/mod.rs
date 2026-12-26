// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Per-runtime surface-sharing service (Linux and Windows).
//!
//! Each `Runner` owns one [`SurfaceShareService`], listening on a Unix socket in the runtime
//! directory or on a named pipe. The processes it starts are told where through
//! `STREAMLIB_SURFACE_SOCKET`, and exchange memory and timeline handles with it.

pub(crate) mod gpu_pool_claimant_process;
pub(crate) mod state;
pub(crate) mod surface_share_service;
#[cfg(target_os = "linux")]
pub(crate) mod surface_share_sockets_left_by_dead_runtimes;

pub(crate) use state::EngineGpuOfTheSurfaces;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use state::SurfaceRegistration;
pub use state::SurfaceShareState;
pub use surface_share_service::SurfaceShareService;
#[cfg(target_os = "linux")]
pub(crate) use surface_share_sockets_left_by_dead_runtimes::remove_the_surface_share_sockets_left_by_dead_runtimes;
