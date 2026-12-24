// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one directory the machine's runtime keeps what must outlive it: the
//! record of each project it runs and its own log.

#[cfg(unix)]
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

/// The folder kept inside `$XDG_STATE_HOME` or `~/.local/state` on Linux.
#[cfg(unix)]
const TATOLAB_FOLDER_INSIDE_THE_LINUX_STATE_HOME: &str = "tatolab";

/// The user's own Application Support folder on macOS, relative to `$HOME`.
#[cfg(unix)]
const TATOLAB_FOLDER_INSIDE_THE_MACOS_HOME: &str = "Library/Application Support/Tatolab";

/// `~/.local/state`, the XDG default for `$XDG_STATE_HOME`, relative to `$HOME`.
#[cfg(unix)]
const XDG_STATE_HOME_DEFAULT_INSIDE_HOME: &str = ".local/state";

/// Why the state directory was refused, naming what is wrong.
#[derive(Debug, thiserror::Error)]
pub enum TatolabStateDirectoryRefusal {
    /// Windows names no folder for this user's own application data.
    #[cfg(windows)]
    #[error("the Tatolab state directory has no place: {0}")]
    LocalApplicationDataFolderRefused(
        #[from] crate::windows_local_application_data_folder::LocalApplicationDataFolderRefusal,
    ),
    /// Neither `$XDG_STATE_HOME` (Linux) nor `$HOME` names a place for it.
    #[cfg(unix)]
    #[error(
        "the Tatolab state directory has no place: HOME is not set{xdg_state_home_clause}",
        xdg_state_home_clause = the_xdg_state_home_clause(.platform_reads_xdg_state_home)
    )]
    HomeIsNotSet { platform_reads_xdg_state_home: bool },
    /// `$HOME` is set to a relative path.
    #[cfg(unix)]
    #[error(
        "the Tatolab state directory has no place: HOME is {value:?}, which is not an absolute path"
    )]
    HomeIsNotAnAbsolutePath { value: OsString },
    /// Something other than a directory stands at the path.
    #[error("the Tatolab state directory {path} exists and is not a directory")]
    IsNotADirectory { path: PathBuf },
    /// The directory, or a missing parent of it, could not be created.
    #[error("the Tatolab state directory {path} could not be created: {source}")]
    CouldNotBeCreated {
        path: PathBuf,
        source: std::io::Error,
    },
    /// This test build's machine root was refused.
    #[cfg(feature = "machine-directories-under-a-test-root")]
    #[error(transparent)]
    TestMachineRoot(#[from] crate::machine_directories_test_root::TestMachineRootRefusal),
}

#[cfg(unix)]
fn the_xdg_state_home_clause(platform_reads_xdg_state_home: &bool) -> &'static str {
    if *platform_reads_xdg_state_home {
        " and XDG_STATE_HOME is not set to an absolute path"
    } else {
        ""
    }
}

/// Which platform's placement rule the resolver follows.
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StateDirectoryPlacementRule {
    LinuxXdgStateHome,
    MacOsUsersApplicationSupport,
}

#[cfg(unix)]
impl StateDirectoryPlacementRule {
    #[cfg_attr(
        feature = "machine-directories-under-a-test-root",
        allow(
            dead_code,
            reason = "a test build resolves under its machine root; the real resolvers stay compiled for their tests"
        )
    )]
    fn for_this_platform() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOsUsersApplicationSupport
        } else {
            Self::LinuxXdgStateHome
        }
    }
}

/// The machine runtime's state directory, resolved: present on disk unless resolved for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TatolabStateDirectory {
    path: PathBuf,
}

impl TatolabStateDirectory {
    /// Resolve this user's state directory, creating it owner-only if absent and
    /// refusing a path that stands and is not a directory.
    pub fn resolve() -> Result<Self, TatolabStateDirectoryRefusal> {
        tatolab_state_directory_present_at(this_users_tatolab_state_directory_path()?)
    }

    /// Resolve where this user's state directory is, creating nothing: a reader naming the
    /// directory, which may not exist.
    pub fn resolve_for_a_reader_without_creating() -> Result<Self, TatolabStateDirectoryRefusal> {
        Ok(TatolabStateDirectory {
            path: this_users_tatolab_state_directory_path()?,
        })
    }

    /// The resolved directory itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `<state>/projects/`, one record per project the runtime runs.
    pub fn project_records_directory(&self) -> PathBuf {
        self.path.join("projects")
    }

    /// `<state>/logs/`, the runtime's own log, which belongs to no project.
    pub fn runtime_log_directory(&self) -> PathBuf {
        self.path.join("logs")
    }

    /// `<state>/runtime-run-in-progress`, present while the runtime runs and
    /// left behind by a crash, naming each project the crash was pinned on.
    pub fn runtime_run_in_progress_record_path(&self) -> PathBuf {
        self.path.join("runtime-run-in-progress")
    }

    /// `<state>/core-project/history.git`, the history of the core project the runtime unit
    /// carries, kept here because the unit may be installed read-only.
    pub fn core_project_history_directory(&self) -> PathBuf {
        self.path.join("core-project").join("history.git")
    }

    /// `<state>/cache/pipeline-cache`, the on-disk pipeline caches of the kernels the engine
    /// builds for no one project.
    pub fn pipeline_cache_directory(&self) -> PathBuf {
        self.path.join("cache").join("pipeline-cache")
    }

    /// `<state>/cache/module-archives`, each module archive an import names by its `https://`
    /// URL, kept once fetched.
    pub fn module_archives_cache_directory(&self) -> PathBuf {
        self.path.join("cache").join("module-archives")
    }

    /// `<state>/services/<service name>`, what a shared native service keeps
    /// across its runs, such as every project's browser profile.
    pub fn shared_native_service_state_directory(&self, service_name: &str) -> PathBuf {
        self.path.join("services").join(service_name)
    }
}

/// This user's state directory path, from the process environment.
fn this_users_tatolab_state_directory_path() -> Result<PathBuf, TatolabStateDirectoryRefusal> {
    #[cfg(feature = "machine-directories-under-a-test-root")]
    {
        Ok(
            crate::machine_directories_test_root::TestMachineRoot::from_the_environment()?
                .state_directory(),
        )
    }
    #[cfg(all(windows, not(feature = "machine-directories-under-a-test-root")))]
    {
        Ok(crate::windows_local_application_data_folder::this_users_local_tatolab_folder()?)
    }
    #[cfg(all(unix, not(feature = "machine-directories-under-a-test-root")))]
    tatolab_state_directory_path_from(
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
        StateDirectoryPlacementRule::for_this_platform(),
    )
}

/// The resolver with its inputs named, so every arm is testable without the
/// process environment.
#[cfg(unix)]
#[cfg_attr(
    feature = "machine-directories-under-a-test-root",
    allow(
        dead_code,
        reason = "a test build resolves under its machine root; the real resolvers stay compiled for their tests"
    )
)]
fn tatolab_state_directory_path_from(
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

fn tatolab_state_directory_present_at(
    path: PathBuf,
) -> Result<TatolabStateDirectory, TatolabStateDirectoryRefusal> {
    if path.exists() && !path.is_dir() {
        return Err(TatolabStateDirectoryRefusal::IsNotADirectory { path });
    }
    create_an_owner_only_directory_and_its_missing_parents(&path).map_err(|source| {
        TatolabStateDirectoryRefusal::CouldNotBeCreated {
            path: path.clone(),
            source,
        }
    })?;
    Ok(TatolabStateDirectory { path })
}

#[cfg(all(test, unix))]
mod tests;
