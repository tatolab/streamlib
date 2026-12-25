// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one directory a runtime keeps what means nothing once its processes are
//! gone: the iceoryx2 domain, the surface-sharing socket, the local API socket
//! and the shared native services' sockets.

#![cfg_attr(
    feature = "machine-directories-under-a-test-root",
    allow(
        dead_code,
        reason = "a test build resolves under its machine root; the real resolvers stay compiled for their tests"
    )
)]

use std::path::{Path, PathBuf};

#[cfg(feature = "machine-directories-under-a-test-root")]
use crate::machine_directories_test_root::TestMachineRoot;
use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

#[cfg(unix)]
mod unix_placement;
#[cfg(windows)]
mod windows_short_spelling_of_a_long_domain_root;

/// The shared temporary directory the per-user fallback folder is created in.
#[cfg(unix)]
pub(crate) const SHARED_TEMPORARY_DIRECTORY_FOR_THE_FALLBACK: &str = "/tmp";

/// The folder the resolver keeps inside `%LOCALAPPDATA%\Tatolab`.
#[cfg(windows)]
const RUNTIME_FOLDER_INSIDE_THE_WINDOWS_TATOLAB_FOLDER: &str = "run";

/// The local API's named pipe, before the fingerprint of the runtime directory it is for.
#[cfg(windows)]
const LOCAL_API_NAMED_PIPE_PATH_BEFORE_ITS_FINGERPRINT: &str = r"\\.\pipe\tatolab-local-api-";

/// The folder the iceoryx2 domain keeps inside the runtime directory.
const ICEORYX2_DOMAIN_FOLDER_INSIDE_THE_RUNTIME_DIRECTORY: &str = "iox2";

/// The most bytes an iceoryx2 domain root and its prefix may take together.
///
/// iceoryx2 names its Unix sockets `<root>/<prefix><entity file name>`, and a
/// socket path must fit `sun_path` (108 bytes on Linux, 104 on macOS) with room
/// for the longest name iceoryx2 appends. Past this the first listener fails late
/// as an opaque `ResourceCreationFailed`. Windows holds the path iceoryx2 names a listener by to
/// the same 108 bytes. That name is a number that grows with every port a domain opens, and
/// this budget leaves it 38 digits, enough for a hundred million of them.
pub const ICEORYX2_DOMAIN_ROOT_AND_PREFIX_BUDGET_BYTES: usize = if cfg!(target_os = "macos") {
    58
} else if cfg!(windows) {
    62
} else {
    63
};

/// What a surface-sharing socket's file name starts with, before the runtime id.
const SURFACE_SHARE_SOCKET_FILE_NAME_PREFIX: &str = "surface-share-";

/// What a surface-sharing socket's file name ends with, after the runtime id.
const SURFACE_SHARE_SOCKET_FILE_NAME_SUFFIX: &str = ".sock";

/// Why a runtime directory was refused, naming the directory.
#[derive(Debug, thiserror::Error)]
pub enum StreamlibRuntimeDirectoryRefusal {
    /// The directory, or a missing parent of it, could not be created.
    #[error("the StreamLib runtime directory {path} could not be created: {source}")]
    CouldNotBeCreated {
        path: PathBuf,
        source: std::io::Error,
    },
    /// Windows names no folder for this user's own application data.
    #[cfg(windows)]
    #[error("the StreamLib runtime directory has no place: {0}")]
    LocalApplicationDataFolderRefused(
        #[from] crate::windows_local_application_data_folder::LocalApplicationDataFolderRefusal,
    ),
    /// The shared-`/tmp` fallback is not a real directory this uid owns with no group or other bits.
    #[cfg(unix)]
    #[error(
        "the StreamLib runtime directory {path} cannot be trusted: {what_is_wrong}. \
         Remove it, or set XDG_RUNTIME_DIR to a directory only this user can reach"
    )]
    CannotBeTrusted {
        path: PathBuf,
        what_is_wrong: String,
    },
    /// This test build's machine root was refused.
    #[cfg(feature = "machine-directories-under-a-test-root")]
    #[error(transparent)]
    TestMachineRoot(#[from] crate::machine_directories_test_root::TestMachineRootRefusal),
    /// The short link standing in for a test build's iceoryx2 domain root could not be made.
    #[cfg(all(unix, feature = "machine-directories-under-a-test-root"))]
    #[error(
        "the link {link} that keeps the iceoryx2 domain root {directory_it_names} inside the \
         socket-path budget could not be made: {what_is_wrong}"
    )]
    Iceoryx2DomainRootLinkRefused {
        link: PathBuf,
        directory_it_names: PathBuf,
        what_is_wrong: String,
    },
}

/// The one directory a runtime keeps its live files in, resolved for the runtime or for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamlibRuntimeDirectory {
    path: PathBuf,
    iceoryx2_domain_root: PathBuf,
}

impl StreamlibRuntimeDirectory {
    /// Resolve this process's runtime directory, creating it and refusing one that fails the check.
    pub fn resolve() -> Result<Self, StreamlibRuntimeDirectoryRefusal> {
        #[cfg(feature = "machine-directories-under-a-test-root")]
        {
            let test_machine_root = TestMachineRoot::from_the_environment()?;
            let directory = Self::under_the_test_machine_root(&test_machine_root);
            directory.create_owner_only()?;
            #[cfg(unix)]
            test_machine_root
                .iceoryx2_domain_root(current_process_uid())
                .link_it_where_it_needs_a_link(current_process_uid())?;
            Ok(directory)
        }
        #[cfg(all(unix, not(feature = "machine-directories-under-a-test-root")))]
        {
            unix_placement::resolve_streamlib_runtime_directory_for_the_runtime(
                std::env::var_os("XDG_RUNTIME_DIR"),
                cfg!(target_os = "linux"),
                Path::new(SHARED_TEMPORARY_DIRECTORY_FOR_THE_FALLBACK),
                current_process_uid(),
            )
        }
        #[cfg(all(windows, not(feature = "machine-directories-under-a-test-root")))]
        {
            let directory = Self::inside_this_users_tatolab_folder()?;
            directory.create_owner_only()?;
            Ok(directory)
        }
    }

    /// Resolve the runtime directory this user's runtimes use, creating nothing, and refusing
    /// a shared-`/tmp` fallback that exists and fails the check.
    pub fn resolve_for_a_reader_without_creating() -> Result<Self, StreamlibRuntimeDirectoryRefusal>
    {
        #[cfg(feature = "machine-directories-under-a-test-root")]
        {
            Ok(Self::under_the_test_machine_root(
                &TestMachineRoot::from_the_environment()?,
            ))
        }
        #[cfg(all(unix, not(feature = "machine-directories-under-a-test-root")))]
        {
            unix_placement::resolve_streamlib_runtime_directory_for_a_reader_without_creating(
                std::env::var_os("XDG_RUNTIME_DIR"),
                cfg!(target_os = "linux"),
                Path::new(SHARED_TEMPORARY_DIRECTORY_FOR_THE_FALLBACK),
                current_process_uid(),
            )
        }
        #[cfg(all(windows, not(feature = "machine-directories-under-a-test-root")))]
        {
            Self::inside_this_users_tatolab_folder()
        }
    }

    #[cfg(feature = "machine-directories-under-a-test-root")]
    fn under_the_test_machine_root(test_machine_root: &TestMachineRoot) -> Self {
        let directory =
            Self::with_its_iceoryx2_domain_inside(test_machine_root.runtime_directory());
        #[cfg(unix)]
        let directory = StreamlibRuntimeDirectory {
            iceoryx2_domain_root: test_machine_root
                .iceoryx2_domain_root(current_process_uid())
                .path_iceoryx2_is_configured_with(),
            ..directory
        };
        directory
    }

    #[cfg(windows)]
    fn inside_this_users_tatolab_folder() -> Result<Self, StreamlibRuntimeDirectoryRefusal> {
        let tatolab_folder =
            crate::windows_local_application_data_folder::this_users_local_tatolab_folder()?;
        let directory = Self::with_its_iceoryx2_domain_inside(
            tatolab_folder.join(RUNTIME_FOLDER_INSIDE_THE_WINDOWS_TATOLAB_FOLDER),
        );
        Ok(StreamlibRuntimeDirectory {
            iceoryx2_domain_root:
                windows_short_spelling_of_a_long_domain_root::spelled_within_the_budget(
                    directory.iceoryx2_domain_root,
                    &tatolab_folder,
                    engine_owned_iceoryx2_prefix_for_this_user().len(),
                ),
            path: directory.path,
        })
    }

    fn create_owner_only(&self) -> Result<(), StreamlibRuntimeDirectoryRefusal> {
        create_an_owner_only_directory_and_its_missing_parents(&self.path).map_err(|source| {
            StreamlibRuntimeDirectoryRefusal::CouldNotBeCreated {
                path: self.path.clone(),
                source,
            }
        })
    }

    /// The resolved directory itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The root every engine-owned iceoryx2 node in this runtime is configured with.
    pub fn iceoryx2_domain_root(&self) -> PathBuf {
        self.iceoryx2_domain_root.clone()
    }

    fn with_its_iceoryx2_domain_inside(path: PathBuf) -> Self {
        let iceoryx2_domain_root = iceoryx2_domain_folder_inside(&path);
        StreamlibRuntimeDirectory {
            path,
            iceoryx2_domain_root,
        }
    }

    /// The Unix socket the runtime with `runtime_id` serves its surface-sharing service on.
    pub fn surface_share_socket_path(&self, runtime_id: &str) -> PathBuf {
        self.path.join(format!(
            "{SURFACE_SHARE_SOCKET_FILE_NAME_PREFIX}{runtime_id}{SURFACE_SHARE_SOCKET_FILE_NAME_SUFFIX}"
        ))
    }

    /// Every surface-sharing socket file in the directory, whichever runtime bound it.
    pub fn surface_share_socket_paths_of_every_runtime(&self) -> std::io::Result<Vec<PathBuf>> {
        let mut surface_share_socket_paths = Vec::new();
        for directory_entry in std::fs::read_dir(&self.path)? {
            let directory_entry = directory_entry?;
            let file_name = directory_entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if file_name.starts_with(SURFACE_SHARE_SOCKET_FILE_NAME_PREFIX)
                && file_name.ends_with(SURFACE_SHARE_SOCKET_FILE_NAME_SUFFIX)
            {
                surface_share_socket_paths.push(directory_entry.path());
            }
        }
        Ok(surface_share_socket_paths)
    }

    /// What the machine's runtime serves its local API on: a Unix socket at a fixed path in the
    /// directory, and on Windows the named pipe
    /// `\\.\pipe\tatolab-local-api-<fingerprint>`, whose fingerprint is the FNV-1a 64-bit hash of
    /// the directory's path in UTF-8, as sixteen lowercase hexadecimal digits.
    pub fn local_api_socket_path(&self) -> PathBuf {
        #[cfg(unix)]
        {
            self.path.join("local-api.sock")
        }
        #[cfg(windows)]
        {
            PathBuf::from(format!(
                "{LOCAL_API_NAMED_PIPE_PATH_BEFORE_ITS_FINGERPRINT}{}",
                crate::windows_named_pipe::name_fingerprint_of(&self.path)
            ))
        }
    }

    /// The directory each shared native service keeps its socket and pidfile in.
    pub fn shared_native_services_directory(&self) -> PathBuf {
        self.path.join("services")
    }
}

/// The real uid of this process.
#[cfg(unix)]
pub fn current_process_uid() -> u32 {
    // SAFETY: getuid takes no arguments, cannot fail and touches no memory.
    unsafe { libc::getuid() }
}

/// The file prefix every engine-owned iceoryx2 node of this OS user shares.
pub fn engine_owned_iceoryx2_prefix_for_this_user() -> String {
    #[cfg(unix)]
    {
        engine_owned_iceoryx2_prefix_for_uid(current_process_uid())
    }
    #[cfg(windows)]
    {
        let user_fingerprint = crate::fnv1a_64::fnv1a_64(
            crate::windows_user::this_users_security_identifier()
                .expect("a process can read the user in its own token")
                .as_bytes(),
        );
        // Short, for the budget: the domain root already sits in this user's own folder.
        format!("sl{:06x}_", user_fingerprint & 0xff_ffff)
    }
}

#[cfg(unix)]
pub(crate) fn engine_owned_iceoryx2_prefix_for_uid(uid: u32) -> String {
    format!("sl{uid}_")
}

/// The iceoryx2 domain folder `runtime_directory` keeps, wherever the directory sits.
pub(crate) fn iceoryx2_domain_folder_inside(runtime_directory: &Path) -> PathBuf {
    runtime_directory.join(ICEORYX2_DOMAIN_FOLDER_INSIDE_THE_RUNTIME_DIRECTORY)
}

#[cfg(test)]
mod tests;
