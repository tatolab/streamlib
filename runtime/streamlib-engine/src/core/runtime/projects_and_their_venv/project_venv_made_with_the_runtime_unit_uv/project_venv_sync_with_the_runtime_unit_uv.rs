// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Syncing a project's `.venv` with the runtime unit's uv: installing the carried Python first, then the offline and index runs tried in turn, then the packages the runtime unit carries.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use streamlib_project_repository::{
    CORE_PROJECT_IMPORT_FOLDER, PROJECT_CARRIED_WHEELS_LINK,
    PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY, PROJECT_IMPORTS_DIRECTORY,
    distribution_names_are_one, distributions_a_pyproject_sources,
};
use streamlib_runtime_client_contract::once_no_program_holds_it::remove_a_file_once_no_program_holds_it;

use crate::core::compiler::compiler_ops::node_interpreter_spawn_host::{
    HowABoundedChildProcessRunEnded, run_a_child_process_to_its_exit_within,
    run_a_child_process_to_its_exit_within_handing_on_its_standard_error_lines,
};
use crate::core::error::Error;
use crate::core::runtime::projects_loaded_in_this_runtime::each_projects_action_queue::ProjectActionVenvSyncReport;
use crate::core::runtime::what_interrupted_a_load;
use streamlib_consumer_rhi::runtime_unit_layout::carried_python_downloads_metadata_file_in;

use super::project_venv_sync_stamp::{
    ProjectLockFileInTheVenvSyncStamp, the_distribution_name_of_the_module_wheel,
    the_venv_sync_stamp_with_the_lock_file, the_version_of_the_module_wheel,
};
use super::pytorch_build_for_the_machines_gpu::{
    PyTorchBuildForTheMachinesGpu, PyTorchInTheProjectsLock, pytorch_in_the_lock_of,
    the_pytorch_requirements_in, the_uv_run_that_writes_what_a_sync_installs,
    the_uv_runs_that_install_pytorch,
};
use super::{
    PROJECT_VENV_SYNC_STAMP_FILE_NAME, PROJECT_VENV_SYNC_STANDARD_ERROR_LOG_LABEL,
    PackagesTheRuntimeUnitCarries, ProjectVenvNotMade, project_venv_uv_command,
    remove_what_stands_at, the_projects_venv_interpreter, the_venv_sync_stamp_of,
};

/// What a sync that fails leaves of the project's `.venv`.
#[derive(Clone, Copy)]
pub(super) enum WhatAFailedSyncLeaves {
    /// The venv was made from nothing, so its half-made remains are removed.
    NoVenv,
    /// The venv's interpreter ran before the sync, so what is left of it is kept for the next one.
    TheVenvForTheNextSync,
}

/// uv run with `uv_subcommand` and `arguments` as the runs tried in turn, each a step name and its command:
/// offline first, against the carried wheels and uv's cache, when the unit carries wheels, and
/// then the same run reaching the project's indexes.
pub(super) fn the_uv_runs_tried_in_turn(
    runtime_unit_uv: &Path,
    project_directory: &Path,
    uv_subcommand: &[&str],
    arguments: &[OsString],
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Vec<(String, Command)> {
    let the_run = |offline: Option<&str>| {
        let step = std::iter::once("uv")
            .chain(uv_subcommand.iter().copied())
            .chain(offline)
            .collect::<Vec<_>>()
            .join(" ");
        let mut command = project_venv_uv_command(runtime_unit_uv, project_directory);
        command.args(uv_subcommand).args(offline).args(arguments);
        (step, command)
    };
    let mut runs = Vec::new();
    if packages_the_runtime_unit_carries
        .carried_wheels_directory
        .is_some()
    {
        runs.push(the_run(Some("--offline")));
    }
    runs.push(the_run(None));
    runs
}

/// A first-party module the unit carries that the runtime installs in a project's `.venv`.
pub(super) struct ModuleTheRuntimeInstalls {
    distribution_name: String,
    version: String,
    pub(super) wheel: PathBuf,
}

/// Each first-party module the unit carries that the project's `pyproject.toml` gives no source
/// of its own, as one sourced from a checkout has.
pub(super) fn the_modules_the_runtime_installs_in(
    project_directory: &Path,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Vec<ModuleTheRuntimeInstalls> {
    let distributions_the_project_sources = distributions_a_pyproject_sources(
        &std::fs::read_to_string(project_directory.join("pyproject.toml")).unwrap_or_default(),
    );
    packages_the_runtime_unit_carries
        .first_party_module_wheels
        .iter()
        .filter_map(|module_wheel| {
            Some(ModuleTheRuntimeInstalls {
                distribution_name: the_distribution_name_of_the_module_wheel(module_wheel)?,
                version: the_version_of_the_module_wheel(module_wheel)?,
                wheel: module_wheel.clone(),
            })
        })
        .filter(|module| {
            !distributions_the_project_sources
                .iter()
                .any(|sourced| distribution_names_are_one(sourced, &module.distribution_name))
        })
        .collect()
}

/// The arguments that have a uv run in a project find what the unit carries through the
/// project's links: relative, so a `uv.lock` names no path of the machine.
fn the_find_links_arguments_of(
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Vec<OsString> {
    let mut arguments = Vec::new();
    if !packages_the_runtime_unit_carries
        .first_party_module_wheels
        .is_empty()
    {
        arguments.extend(["--find-links", PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY]);
    }
    if packages_the_runtime_unit_carries
        .carried_wheels_directory
        .is_some()
    {
        arguments.extend(["--find-links", PROJECT_CARRIED_WHEELS_LINK]);
    }
    arguments.into_iter().map(OsString::from).collect()
}

/// The arguments that have uv resolve a project's requirements beside what the unit carries: its
/// links, and each first-party module the runtime installs held at the carried version, so uv
/// never picks another module's release that needs a newer one.
pub(crate) fn the_arguments_that_resolve_beside_the_carried_packages(
    project_directory: &Path,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Vec<OsString> {
    the_arguments_that_resolve_beside(
        &the_modules_the_runtime_installs_in(project_directory, packages_the_runtime_unit_carries),
        packages_the_runtime_unit_carries,
    )
}

/// [`the_arguments_that_resolve_beside_the_carried_packages`] of a project `modules` are
/// installed in.
fn the_arguments_that_resolve_beside(
    modules: &[ModuleTheRuntimeInstalls],
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Vec<OsString> {
    let mut arguments = the_find_links_arguments_of(packages_the_runtime_unit_carries);
    for module in modules {
        arguments.push("--upgrade-package".into());
        arguments.push(format!("{}=={}", module.distribution_name, module.version).into());
    }
    arguments
}

/// The `uv sync` runs tried in turn. Each of `modules` is left out, since
/// [`the_uv_runs_that_install_the_carried_packages`] installs it.
fn the_sync_runs_tried_in_turn(
    runtime_unit_uv: &Path,
    project_directory: &Path,
    modules: &[ModuleTheRuntimeInstalls],
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Vec<(String, Command)> {
    let mut arguments =
        the_arguments_that_resolve_beside(modules, packages_the_runtime_unit_carries);
    for module in modules {
        arguments.push("--no-install-package".into());
        arguments.push(module.distribution_name.as_str().into());
    }
    the_uv_runs_tried_in_turn(
        runtime_unit_uv,
        project_directory,
        &["sync"],
        &arguments,
        packages_the_runtime_unit_carries,
    )
}

/// The uv runs, tried in turn, that install what the unit carries beside what the project's own
/// sync installed: each of `modules` from its link, and what the Core Nodes project linked
/// into the project requires. uv keeps each version already installed that they allow. `None` when
/// the unit carries neither.
fn the_uv_runs_that_install_the_carried_packages(
    runtime_unit_uv: &Path,
    project_directory: &Path,
    modules: &[ModuleTheRuntimeInstalls],
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Option<Vec<(String, Command)>> {
    let mut packages: Vec<OsString> = modules
        .iter()
        .filter_map(|module| module.wheel.file_name())
        .map(|wheel_file_name| {
            let mut link = OsString::from(format!("{PROJECT_FIRST_PARTY_MODULE_LINKS_DIRECTORY}/"));
            link.push(wheel_file_name);
            link
        })
        .collect();
    let core_nodes_pyproject =
        format!("{PROJECT_IMPORTS_DIRECTORY}/{CORE_PROJECT_IMPORT_FOLDER}/pyproject.toml");
    if packages_the_runtime_unit_carries
        .core_nodes_project_directory
        .is_some()
        && project_directory.join(&core_nodes_pyproject).is_file()
    {
        packages.extend([OsString::from("-r"), OsString::from(core_nodes_pyproject)]);
    }
    if packages.is_empty() {
        return None;
    }
    let mut arguments = the_find_links_arguments_of(packages_the_runtime_unit_carries);
    arguments.push("--python".into());
    arguments.push(the_projects_venv_interpreter(project_directory).into());
    arguments.extend(packages);
    Some(the_uv_runs_tried_in_turn(
        runtime_unit_uv,
        project_directory,
        &["pip", "install"],
        &arguments,
        packages_the_runtime_unit_carries,
    ))
}

/// Install the CPython build the unit carries for the project's `.python-version` from the
/// unit's uv mirror, unless uv finds a matching Python on the machine, and never into the
/// person's own `~/.local/bin` (`--no-bin`). A Python the mirror does not hold is left to the
/// sync, which downloads it; only an interrupt is refused.
fn install_the_carried_python_unless_the_machine_has_one(
    project_directory: &Path,
    runtime_unit_uv: &Path,
    carried_python_downloads_directory: &Path,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
) -> Result<(), ProjectVenvNotMade> {
    let mut find = project_venv_uv_command(runtime_unit_uv, project_directory);
    find.args(["python", "find"]);
    let mut install = project_venv_uv_command(runtime_unit_uv, project_directory);
    install.args(["python", "install", "--no-bin"]).env(
        UV_PYTHON_INSTALL_MIRROR_VARIABLE,
        the_file_url_of(carried_python_downloads_directory),
    );
    let carried_python_downloads_metadata_file =
        carried_python_downloads_metadata_file_in(carried_python_downloads_directory);
    if carried_python_downloads_metadata_file.is_file() {
        install.env(
            UV_PYTHON_DOWNLOADS_JSON_URL_VARIABLE,
            carried_python_downloads_metadata_file,
        );
    }
    for (step, mut command) in [("uv python find", find), ("uv python install", install)] {
        let run = match run_a_child_process_to_its_exit_within(
            &mut command,
            PROJECT_VENV_SYNC_STANDARD_ERROR_LOG_LABEL,
            Duration::MAX,
            is_interrupted_by_the_host,
        ) {
            Ok(run) => run,
            Err(not_started) => {
                tracing::warn!(%not_started, "`{step}` could not be started, so the sync finds its own Python");
                return Ok(());
            }
        };
        if matches!(
            run.ended,
            HowABoundedChildProcessRunEnded::InterruptedByTheHost
        ) {
            return Err(the_sync_was_interrupted(project_directory));
        }
        if run.exited_successfully() {
            return Ok(());
        }
        if step == "uv python install" {
            tracing::warn!(
                "`uv python install` from the runtime unit's {} failed, so the sync finds its own \
                 Python: {}",
                carried_python_downloads_directory.display(),
                run.standard_error_as_a_refusal_quotes_it()
            );
        }
    }
    Ok(())
}

fn the_sync_was_interrupted(project_directory: &Path) -> ProjectVenvNotMade {
    ProjectVenvNotMade::Refused(Error::Runtime(format!(
        "the .venv of {} was not made: {}",
        project_directory.display(),
        what_interrupted_a_load()
    )))
}

/// `uv` names the folder it reads Python downloads from instead of their release with this.
const UV_PYTHON_INSTALL_MIRROR_VARIABLE: &str = "UV_PYTHON_INSTALL_MIRROR";

/// `uv` reads the Python downloads it may install, each with the sha256 it checks, from the file
/// this names instead of the list built into it.
const UV_PYTHON_DOWNLOADS_JSON_URL_VARIABLE: &str = "UV_PYTHON_DOWNLOADS_JSON_URL";

/// `directory` as a `file://` URL.
fn the_file_url_of(directory: &Path) -> String {
    format!("file://{}", directory.display())
}

/// Run each of `runs`, a step name and its command, until one succeeds; the last one's failure,
/// in uv's own words, when none does. An interrupt ends them.
fn run_each_until_one_succeeds(
    runs: Vec<(String, Command)>,
    project_directory: &Path,
    runtime_unit_uv: &Path,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
    report_of_the_venv_sync: Option<&Arc<Mutex<ProjectActionVenvSyncReport>>>,
) -> Result<(), ProjectVenvNotMade> {
    let project = project_directory.display();
    let venv = project_directory.join(".venv");
    let number_of_runs = runs.len();
    for (run_index, (step, mut command)) in runs.into_iter().enumerate() {
        let each_uv_standard_error_line_taken_in = report_of_the_venv_sync.cloned().map(
            |report_of_the_venv_sync| -> Box<dyn FnMut(&str) + Send> {
                Box::new(move |uv_standard_error_line| {
                    if let Ok(mut report_of_the_venv_sync) = report_of_the_venv_sync.lock() {
                        report_of_the_venv_sync
                            .take_in_a_uv_standard_error_line(uv_standard_error_line);
                    }
                })
            },
        );
        let run = run_a_child_process_to_its_exit_within_handing_on_its_standard_error_lines(
            &mut command,
            PROJECT_VENV_SYNC_STANDARD_ERROR_LOG_LABEL,
            Duration::MAX,
            is_interrupted_by_the_host,
            each_uv_standard_error_line_taken_in,
        )
        .map_err(|spawn_failure| ProjectVenvNotMade::Failed {
            failed_because: format!(
                "`{} {}` could not be started in {project}: {spawn_failure}",
                runtime_unit_uv.display(),
                step.trim_start_matches("uv ")
            ),
        })?;
        if run.exited_successfully() {
            return Ok(());
        }
        let quoted_standard_error = run.standard_error_as_a_refusal_quotes_it();
        if matches!(
            run.ended,
            HowABoundedChildProcessRunEnded::InterruptedByTheHost
        ) {
            return Err(the_sync_was_interrupted(project_directory));
        }
        if run_index + 1 < number_of_runs {
            tracing::info!(
                "`{step}` could not sync {}, so the next way is tried: {quoted_standard_error}",
                venv.display()
            );
            continue;
        }
        return Err(ProjectVenvNotMade::Failed {
            failed_because: format!(
                "`{step}` failed for {}: it exited with {}. {quoted_standard_error}",
                venv.display(),
                run.exit_status_rendered()
            ),
        });
    }
    Ok(())
}

/// The file in a project's `.venv` a sync's requirements are read from while it runs.
const REQUIREMENTS_OF_THE_SYNC_FILE_NAME: &str = "tatolab-runtime-sync-requirements.txt";

/// `the_sync_runs` of `project_directory` that leave PyTorch out, then `build` of the PyTorch the
/// sync would have installed. A project that names its own index for PyTorch gets the one it locks.
/// The sync takes an installed PyTorch out, so the stamp goes first: a venv left without one by
/// a failed install is synced again.
fn sync_the_venv_with_the_pytorch_build(
    build: PyTorchBuildForTheMachinesGpu,
    project_directory: &Path,
    runtime_unit_uv: &Path,
    the_sync_runs: &dyn Fn() -> Vec<(String, Command)>,
    run_until_one_succeeds: &dyn Fn(Vec<(String, Command)>) -> Result<(), ProjectVenvNotMade>,
) -> Result<(), ProjectVenvNotMade> {
    let venv = project_directory.join(".venv");
    remove_what_stands_at(&venv.join(PROJECT_VENV_SYNC_STAMP_FILE_NAME))?;
    let mut the_sync_runs_that_leave_pytorch_out = the_sync_runs();
    for (_, sync) in &mut the_sync_runs_that_leave_pytorch_out {
        for distribution in build.distributions_a_sync_leaves_out() {
            sync.args(["--no-install-package", distribution]);
        }
    }
    run_until_one_succeeds(the_sync_runs_that_leave_pytorch_out)?;
    match pytorch_in_the_lock_of(project_directory) {
        PyTorchInTheProjectsLock::NotLocked => return Ok(()),
        PyTorchInTheProjectsLock::FromASourceOfTheProjects => {
            return run_until_one_succeeds(the_sync_runs());
        }
        PyTorchInTheProjectsLock::FromPyPi => {}
    }
    let requirements_file = venv.join(REQUIREMENTS_OF_THE_SYNC_FILE_NAME);
    run_until_one_succeeds(vec![the_uv_run_that_writes_what_a_sync_installs(
        runtime_unit_uv,
        project_directory,
        &requirements_file,
    )])?;
    let exported_requirements =
        std::fs::read_to_string(&requirements_file).map_err(|unreadable| {
            ProjectVenvNotMade::Failed {
                failed_because: format!(
                    "{} could not be read after `uv export`: {unreadable}",
                    requirements_file.display()
                ),
            }
        })?;
    remove_what_stands_at(&requirements_file)?;
    let locked_requirements = the_pytorch_requirements_in(&exported_requirements);
    if locked_requirements.is_empty() {
        return Ok(());
    }
    run_until_one_succeeds(the_uv_runs_that_install_pytorch(
        runtime_unit_uv,
        project_directory,
        build,
        &locked_requirements,
    ))
}

/// `uv sync` in `project_directory`, then the stamp naming what it was made
/// from, taken after the sync since it may write `uv.lock` and before the files
/// uv reads are compared with what they held as it began, and left unwritten
/// when one changed, so the next load syncs again;
/// refused in uv's own words. When the unit carries a Python it is installed first, and when it carries wheels
/// the sync runs offline first and reaches an index only when that fails. The packages the unit
/// carries are installed once the project's own are, and the sync takes them out, so the stamp
/// goes first: a venv left without them by a failed install is synced again.
pub(super) fn sync_the_venv_with_the_runtime_unit_uv(
    project_directory: &Path,
    runtime_unit_uv: &Path,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
    what_a_failed_sync_leaves: WhatAFailedSyncLeaves,
    report_of_the_venv_sync: Option<ProjectActionVenvSyncReport>,
) -> Result<(), ProjectVenvNotMade> {
    let venv = project_directory.join(".venv");
    let what_uv_reads_before_the_sync = the_venv_sync_stamp_with_the_lock_file(
        project_directory,
        packages_the_runtime_unit_carries,
        ProjectLockFileInTheVenvSyncStamp::LeftOut,
    );
    let leave_what_a_failed_sync_leaves = || match what_a_failed_sync_leaves {
        WhatAFailedSyncLeaves::NoVenv => remove_what_stands_at(&venv),
        WhatAFailedSyncLeaves::TheVenvForTheNextSync => Ok(()),
    };
    if let Some(carried_python_downloads_directory) =
        &packages_the_runtime_unit_carries.carried_python_downloads_directory
        && let Err(interrupted) = install_the_carried_python_unless_the_machine_has_one(
            project_directory,
            runtime_unit_uv,
            carried_python_downloads_directory,
            is_interrupted_by_the_host,
        )
    {
        leave_what_a_failed_sync_leaves()?;
        return Err(interrupted);
    }
    let report_of_the_venv_sync_shared_by_each_run =
        report_of_the_venv_sync.map(|report_of_the_venv_sync| {
            report_of_the_venv_sync.hold_the_venv_sync_so_far();
            Arc::new(Mutex::new(report_of_the_venv_sync))
        });
    let run_until_one_succeeds = |runs: Vec<(String, Command)>| {
        run_each_until_one_succeeds(
            runs,
            project_directory,
            runtime_unit_uv,
            is_interrupted_by_the_host,
            report_of_the_venv_sync_shared_by_each_run.as_ref(),
        )
    };
    let modules =
        the_modules_the_runtime_installs_in(project_directory, packages_the_runtime_unit_carries);
    let the_sync_runs = || {
        the_sync_runs_tried_in_turn(
            runtime_unit_uv,
            project_directory,
            &modules,
            packages_the_runtime_unit_carries,
        )
    };
    let carried_packages_installs = the_uv_runs_that_install_the_carried_packages(
        runtime_unit_uv,
        project_directory,
        &modules,
        packages_the_runtime_unit_carries,
    );
    if carried_packages_installs.is_some() {
        remove_what_stands_at(&venv.join(PROJECT_VENV_SYNC_STAMP_FILE_NAME))?;
    }
    let synced = match packages_the_runtime_unit_carries.pytorch_build_for_the_machines_gpu {
        None => run_until_one_succeeds(the_sync_runs()),
        Some(build) => sync_the_venv_with_the_pytorch_build(
            build,
            project_directory,
            runtime_unit_uv,
            &the_sync_runs,
            &run_until_one_succeeds,
        ),
    }
    .and_then(|()| carried_packages_installs.map_or(Ok(()), &run_until_one_succeeds));
    if let Err(not_synced) = synced {
        leave_what_a_failed_sync_leaves()?;
        return Err(not_synced);
    }
    tracing::info!("`uv sync` made {}", venv.display());
    let stamp = venv.join(PROJECT_VENV_SYNC_STAMP_FILE_NAME);
    let sync_stamp_after_the_sync =
        the_venv_sync_stamp_of(project_directory, packages_the_runtime_unit_carries);
    let what_uv_reads_now = the_venv_sync_stamp_with_the_lock_file(
        project_directory,
        packages_the_runtime_unit_carries,
        ProjectLockFileInTheVenvSyncStamp::LeftOut,
    );
    if what_uv_reads_now != what_uv_reads_before_the_sync {
        tracing::info!(
            venv = %venv.display(),
            "a file uv syncs the venv from changed while it synced, so the venv is left \
             unstamped and its next load syncs it again"
        );
        if let Err(not_removed) = remove_a_file_once_no_program_holds_it(&stamp)
            && not_removed.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(
                stamp = %stamp.display(),
                %not_removed,
                "the venv's earlier sync stamp was not removed, so its next load may not sync it"
            );
        }
        return Ok(());
    }
    if let Some(sync_stamp_after_the_sync) = sync_stamp_after_the_sync
        && let Err(not_written) = std::fs::write(&stamp, sync_stamp_after_the_sync)
    {
        tracing::warn!(
            venv = %venv.display(),
            %not_written,
            "the venv's sync stamp was not written, so its next load syncs it again"
        );
    }
    Ok(())
}
