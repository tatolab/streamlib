// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one spelling a directory or file is known by, however a caller reached it.

use std::path::{Path, PathBuf};

/// `path`, which exists, as an absolute path with every link in it resolved.
///
/// Windows resolves a path to its `\\?\` spelling, which Python, uv and `cmd.exe` do not all take
/// and nobody types; the ordinary spelling is answered wherever it names the same file, on a drive
/// or on a network share.
pub fn resolve_every_link_in(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let resolved = dunce::canonicalize(path)?;
    let on_a_share = resolved
        .to_str()
        .and_then(the_ordinary_spelling_on_a_share)
        .map(PathBuf::from);
    Ok(on_a_share.unwrap_or(resolved))
}

/// `\\server\share\…` for `\\?\UNC\server\share\…`, which `dunce` leaves as it is; `None` for any
/// other path, and for one the ordinary spelling cannot name: too long, or with a name Windows
/// would trim.
fn the_ordinary_spelling_on_a_share(resolved: &str) -> Option<String> {
    const LONGEST_ORDINARY_PATH: usize = 259;
    let from_the_server = resolved.strip_prefix(r"\\?\UNC\")?;
    let ordinary = format!(r"\\{from_the_server}");
    let every_name_is_kept = from_the_server
        .split('\\')
        .all(|name| !name.ends_with(['.', ' ']));
    (every_name_is_kept && ordinary.encode_utf16().count() <= LONGEST_ORDINARY_PATH)
        .then_some(ordinary)
}

#[cfg(test)]
mod tests;
