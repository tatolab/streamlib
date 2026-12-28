// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The contract a running StreamLib runtime offers the clients on its machine:
//! the files it leaves on disk and the names its local API speaks, defined once
//! for the runtime and every client.
//!
//! Links no engine, so a client such as the native `tatolab` CLI reads exactly
//! what the runtime wrote, and calls exactly what it serves, with the code the
//! runtime itself uses.

#[cfg(any(windows, feature = "machine-directories-under-a-test-root"))]
mod fnv1a_64;
pub mod local_api_wire_contract;
#[cfg(feature = "machine-directories-under-a-test-root")]
pub mod machine_directories_test_root;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub mod machine_runtime_lock;
pub mod once_no_program_holds_it;
pub mod owner_only_directory;
pub mod owner_only_file_written_whole;
pub mod process_umask_kept_from_iceoryx2_listener_binds;
pub mod project_log_records;
pub mod resolved_path;
pub mod runtime_log_event;
pub mod runtime_log_event_pretty_rendering;
pub mod runtime_log_file_paths;
pub mod shared_native_service_command_line;
#[cfg(test)]
mod shared_native_service_command_line_tests;
pub mod streamlib_home;
pub mod streamlib_runtime_directory;
pub mod tatolab_state_directory;
#[cfg(windows)]
pub mod windows_event;
#[cfg(windows)]
pub mod windows_local_application_data_folder;
#[cfg(windows)]
pub mod windows_named_objects_of_this_user;
#[cfg(windows)]
pub mod windows_named_pipe;
#[cfg(windows)]
pub mod windows_named_pipe_stream;
#[cfg(windows)]
pub mod windows_process;
#[cfg(windows)]
mod windows_user;
#[cfg(windows)]
pub mod windows_virtual_camera_registration;

#[cfg(test)]
mod test_support;
