// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Where a Unix runtime keeps its state: `$XDG_STATE_HOME` or `~/.local/state` on Linux, and the
//! user's Application Support folder on macOS.

#![cfg_attr(
    feature = "machine-directories-under-a-test-root",
    allow(
        dead_code,
        reason = "a test build resolves under its machine root; the real resolvers stay compiled for their tests"
    )
)]

use std::ffi::OsString;
use std::path::PathBuf;

use super::TatolabStateDirectoryRefusal;

/// The folder kept inside `$XDG_STATE_HOME` or `~/.local/state` on Linux.
const TATOLAB_FOLDER_INSIDE_THE_LINUX_STATE_HOME: &str = "tatolab";

/// The user's own Application Support folder on macOS, relative to `$HOME`.
const TATOLAB_FOLDER_INSIDE_THE_MACOS_HOME: &str = "Library/Application Support/Tatolab";

/// `~/.local/state`, the XDG default for `$XDG_STATE_HOME`, relative to `$HOME`.
const XDG_STATE_HOME_DEFAULT_INSIDE_HOME: &str = ".local/state";

pub(super) fn the_xdg_state_home_clause(platform_reads_xdg_state_home: &bool) -> &'static str {
    if *platform_reads_xdg_state_home {
        " and XDG_STATE_HOME is not set to an absolute path"
    } else {
        ""
    }
}

/// Which platform's placement rule the resolver follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StateDirectoryPlacementRule {
    LinuxXdgStateHome,
    MacOsUsersApplicationSupport,
}

impl StateDirectoryPlacementRule {
    pub(super) fn for_this_platform() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOsUsersApplicationSupport
        } else {
            Self::LinuxXdgStateHome
        }
    }
}

/// The resolver with its inputs named, so every arm is testable without the
/// process environment.
pub(super) fn tatolab_state_directory_path_from(
    xdg_state_home: Option<OsString>,
    home: Option<OsString>,
    placement_rule: StateDirectoryPlacementRule,
) -> Result<PathBuf, TatolabStateDirectoryRefusal> {
    if placement_rule == StateDirectoryPlacementRule::LinuxXdgStateHome
        && let Some(xdg_state_home) = xdg_state_home
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    {
        return Ok(xdg_state_home.join(TATOLAB_FOLDER_INSIDE_THE_LINUX_STATE_HOME));
    }
    let home = home.filter(|value| !value.is_empty()).ok_or(
        TatolabStateDirectoryRefusal::HomeIsNotSet {
            platform_reads_xdg_state_home: placement_rule
                == StateDirectoryPlacementRule::LinuxXdgStateHome,
        },
    )?;
    let home_path = PathBuf::from(&home);
    if !home_path.is_absolute() {
        return Err(TatolabStateDirectoryRefusal::HomeIsNotAnAbsolutePath { value: home });
    }
    Ok(match placement_rule {
        StateDirectoryPlacementRule::LinuxXdgStateHome => home_path
            .join(XDG_STATE_HOME_DEFAULT_INSIDE_HOME)
            .join(TATOLAB_FOLDER_INSIDE_THE_LINUX_STATE_HOME),
        StateDirectoryPlacementRule::MacOsUsersApplicationSupport => {
            home_path.join(TATOLAB_FOLDER_INSIDE_THE_MACOS_HOME)
        }
    })
}
