// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The link through which a project, and each of its imports, names a wheel the runtime carries.
//! uv takes one package named at two paths only when both are one file.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub(super) use windows::{
    a_link_stands_for_the_wheel, link_a_wheel, the_wheel_each_import_links_to,
};

#[cfg(unix)]
use std::path::{Path, PathBuf};

/// Make `link` stand for the wheel at `wheel`.
#[cfg(unix)]
pub(super) fn link_a_wheel(wheel: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(wheel, link)
}

/// Whether `link` already stands for the wheel at `wheel`.
#[cfg(unix)]
pub(super) fn a_link_stands_for_the_wheel(link: &Path, wheel: &Path) -> bool {
    std::fs::read_link(link).is_ok_and(|target| target == *wheel)
}

/// The file each import links to for `carried_wheel`, whatever the project's own link is.
#[cfg(unix)]
pub(super) fn the_wheel_each_import_links_to(
    carried_wheel: &Path,
    _links_directory_of_the_project: &Path,
) -> PathBuf {
    carried_wheel.to_path_buf()
}
