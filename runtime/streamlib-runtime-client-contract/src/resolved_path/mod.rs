// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one spelling a directory or file is known by, however a caller reached it.

use std::path::{Path, PathBuf};

/// `path`, which exists, as an absolute path with every link in it resolved.
///
/// Windows resolves a path to its `\\?\` spelling, which Python, uv and `cmd.exe` do not all take
/// and nobody types; the ordinary spelling is answered wherever it names the same file.
pub fn resolve_every_link_in(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    dunce::canonicalize(path)
}

#[cfg(test)]
mod tests;
