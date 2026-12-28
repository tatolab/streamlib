// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a test's own surface-share service listens.

use std::path::PathBuf;

/// A socket in `folder`.
#[cfg(target_os = "linux")]
pub(crate) fn a_surface_share_service_path(folder: &tempfile::TempDir) -> PathBuf {
    folder.path().join("s.sock")
}

/// A named pipe no other process guesses.
#[cfg(target_os = "windows")]
pub(crate) fn a_surface_share_service_path(_folder: &tempfile::TempDir) -> PathBuf {
    streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses(
        "tatolab-codec-node-test",
    )
}
