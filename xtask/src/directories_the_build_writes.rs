// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Directories the build writes into, shared by its staging steps.

use anyhow::{Context, Result};
use std::path::Path;

/// The wheel's `tatolab.runtime` package, relative to the workspace, where what it carries beside
/// `_engine` is staged.
#[cfg(windows)]
pub(crate) const RUNTIME_PACKAGE_OF_THE_WHEEL_RELATIVE_TO_WORKSPACE: &str =
    "sdk/streamlib-python-wheel/python/tatolab/runtime";

/// Make `directory` an empty one, whatever it held.
pub(crate) fn replace_with_an_empty_directory(directory: &Path) -> Result<()> {
    if directory.exists() {
        std::fs::remove_dir_all(directory)
            .with_context(|| format!("removing {}", directory.display()))?;
    }
    std::fs::create_dir_all(directory).with_context(|| format!("creating {}", directory.display()))
}
