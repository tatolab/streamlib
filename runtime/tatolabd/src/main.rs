// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolabd`: the machine's runtime. Holds the machine runtime lock, serves
//! the local API at its fixed socket, hosts
//! every project loaded into it and re-loads the recorded ones at its start, in the
//! foreground and with no Python in its process.

mod bundled_vulkan_driver_environment;
#[cfg(feature = "machine-directories-under-a-test-root")]
mod crash_on_demand_test_node;
mod loopback_http_listener_of_this_runtime;
mod machine_project_hosting;
#[cfg(feature = "machine-directories-under-a-test-root")]
mod numbered_message_writer_test_node;
#[cfg(feature = "machine-directories-under-a-test-root")]
mod paired_group_writer_test_node;
mod refusal_on_standard_error;
mod runtime_ended_with_its_standard_input;
mod runtime_unit_executable_beside_tatolabd;
mod runtime_unit_lend;
mod tatolabd_command_line;

use std::process::ExitCode;

use clap::Parser;
use streamlib::sdk::runtime::{
    RuntimeRunInProgressRecord, pin_the_runtimes_crash_on_the_panic_that_escaped_the_main_thread,
};
use streamlib_runtime_client_contract::machine_runtime_lock::MachineRuntimeLock;
use streamlib_runtime_client_contract::tatolab_state_directory::TatolabStateDirectory;

use crate::refusal_on_standard_error::write_refusal_to_standard_error;
use crate::tatolabd_command_line::TatolabdCommandLine;

fn main() -> ExitCode {
    let TatolabdCommandLine {
        ends_with_its_standard_input,
        closes_every_project_at_its_start,
    } = TatolabdCommandLine::parse();

    let node_interpreter_lend_directory = match runtime_unit_lend::the_lend_beside_this_executable()
    {
        Ok(lend_directory) => lend_directory,
        Err(refusal) => return write_refusal_to_standard_error(&refusal),
    };

    // Before any thread or Vulkan instance exists: the loader reads the
    // variable once, and setting it later races every thread reading the
    // environment.
    if let Some(vk_add_driver_files) =
        bundled_vulkan_driver_environment::vk_add_driver_files_naming_the_bundled_icd_manifest(
            &node_interpreter_lend_directory,
            |name| std::env::var_os(name),
        )
    {
        // SAFETY: no other thread exists yet to read the environment.
        unsafe {
            std::env::set_var(
                bundled_vulkan_driver_environment::DRIVER_SEARCH_ADDING_ENVIRONMENT_VARIABLE,
                vk_add_driver_files,
            )
        };
    }

    // Held until the process exits: the kernel frees it with the process,
    // whichever way the process ends.
    let mut machine_runtime_lock = match MachineRuntimeLock::take() {
        Ok(machine_runtime_lock) => machine_runtime_lock,
        Err(refusal) => return write_refusal_to_standard_error(&refusal.to_string()),
    };
    let loopback_http_listener_bound_by_the_machine_runtime_lock =
        loopback_http_listener_of_this_runtime::the_loopback_http_listener_the_machine_runtime_lock_bound(
            &mut machine_runtime_lock,
        );
    let tatolab_state_directory = match TatolabStateDirectory::resolve() {
        Ok(tatolab_state_directory) => tatolab_state_directory,
        Err(refusal) => return write_refusal_to_standard_error(&refusal.to_string()),
    };
    let (runtime_run_in_progress_record, how_the_previous_run_ended) =
        match RuntimeRunInProgressRecord::begin_this_run_reading_the_previous(
            &tatolab_state_directory.runtime_run_in_progress_record_path(),
        ) {
            Ok(begun) => begun,
            Err(refusal) => return write_refusal_to_standard_error(&refusal.to_string()),
        };

    // After the machine runtime lock, so a runtime refused for another one already running ends
    // with that refusal, not a shutdown.
    if ends_with_its_standard_input
        && let Err(not_watched) =
            runtime_ended_with_its_standard_input::end_the_runtime_once_its_standard_input_closes(
                std::io::stdin(),
            )
    {
        return write_refusal_to_standard_error(&format!(
            "its standard input could not be watched: {not_watched}"
        ));
    }

    let hosted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        machine_project_hosting::host_the_machines_projects_until_a_machine_shutdown(
            &tatolab_state_directory,
            node_interpreter_lend_directory,
            runtime_run_in_progress_record,
            &how_the_previous_run_ended,
            loopback_http_listener_bound_by_the_machine_runtime_lock,
            closes_every_project_at_its_start,
        )
    }));
    match hosted {
        Ok(exit_code) => exit_code,
        Err(panic_that_escaped_the_main_thread) => {
            pin_the_runtimes_crash_on_the_panic_that_escaped_the_main_thread(
                &*panic_that_escaped_the_main_thread,
            );
            std::panic::resume_unwind(panic_that_escaped_the_main_thread)
        }
    }
}
