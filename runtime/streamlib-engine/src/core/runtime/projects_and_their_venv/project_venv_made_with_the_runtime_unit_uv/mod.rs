// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Keeping a project's `.venv` current with the uv the runtime unit carries.
//! A venv whose interpreter does not run is removed and made again by
//! `uv sync`, which takes the Python the project's `.python-version` pins from
//! the machine or fetches it; one whose interpreter runs is synced again only
//! when what it was synced from changed. Each first-party module the runtime
//! unit carries is linked into the project's `.tatolab/first-party-imports/`,
//! and installed in the `.venv` once the project's own requirements are synced,
//! with what the Core Nodes project requires. The project's `pyproject.toml`
//! never names them, so opening a project leaves the file as the person wrote
//! it; a `uv sync` a person runs takes them out, and the next load puts them back.
//! When the unit carries third-party wheels and a Python, the project links the
//! wheels into `.tatolab/carried-wheels`, which each uv run of the runtime is
//! given as a find-links source, and each sync installs the carried Python
//! unless the machine has one and syncs offline first, reaching an index only
//! when the offline sync fails.
//! On Windows a project that locks PyTorch gets the build of it the machine's GPU runs.

mod link_to_a_carried_wheel;
mod packages_linked_into_the_project;
mod project_venv_sync_stamp;
mod project_venv_sync_with_the_runtime_unit_uv;
mod pytorch_build_for_the_machines_gpu;

pub(crate) use project_venv_sync_stamp::every_first_party_module_wheel_in;
#[cfg(test)]
pub(crate) use project_venv_sync_stamp::record_the_venv_synced_with_what_the_project_holds_now;
pub(crate) use project_venv_sync_with_the_runtime_unit_uv::the_arguments_that_resolve_beside_the_carried_packages;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use streamlib_project_repository::{
    distribution_names_are_one, remove_a_directory_link, stands_for_a_directory,
};
use streamlib_runtime_client_contract::once_no_program_holds_it::{
    remove_a_file_once_no_program_holds_it, remove_a_folder_once_no_program_holds_it,
};

use crate::core::child_process_lifetime::{
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours,
    give_the_child_no_descriptor_beyond_stdio,
};
use crate::core::compiler::compiler_ops::node_interpreter_spawn_host::{
    HowABoundedChildProcessRunEnded, remove_every_python_variable_named_in,
    run_a_child_process_to_its_exit_within,
};
use crate::core::error::Error;
use crate::core::runtime::projects_loaded_in_this_runtime::each_projects_action_queue::ProjectActionVenvSyncReport;
use crate::core::runtime::what_interrupted_a_load;
use packages_linked_into_the_project::{
    link_each_first_party_module_into_the_project, link_the_carried_wheels_into_the_project,
    link_the_core_nodes_project_into_the_project,
    take_what_an_earlier_runtime_declared_out_of_the_project,
};
use project_venv_sync_stamp::{
    PROJECT_VENV_SYNC_STAMP_FILE_NAME, every_first_party_module_is_installed_in,
    the_distribution_name_of_the_module_wheel, the_venv_sync_stamp_of,
};
use project_venv_sync_with_the_runtime_unit_uv::{
    WhatAFailedSyncLeaves, sync_the_venv_with_the_runtime_unit_uv,
    the_modules_the_runtime_installs_in, the_uv_runs_tried_in_turn,
};
use pytorch_build_for_the_machines_gpu::{
    PyTorchBuildForTheMachinesGpu, PyTorchInTheProjectsLock, a_pytorch_distribution_is_pypis_build,
    pytorch_in_the_lock_of,
};
use streamlib_consumer_rhi::runtime_unit_layout::{
    carried_python_downloads_directory_beside_the_lend, carried_wheels_directory_beside_the_lend,
    core_nodes_project_directory_beside_the_lend, first_party_modules_directory_beside_the_lend,
};

/// What the runtime unit carries for every project's `.venv`, found beside its lend, and the
/// PyTorch build it gives each one for the machine's GPU.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PackagesTheRuntimeUnitCarries {
    /// Each first-party module wheel, in name order.
    pub(crate) first_party_module_wheels: Vec<PathBuf>,
    /// The folder of third-party wheels the core modules require, when the unit carries one.
    pub(crate) carried_wheels_directory: Option<PathBuf>,
    /// The uv Python mirror holding the CPython build the unit carries, when it carries one.
    pub(crate) carried_python_downloads_directory: Option<PathBuf>,
    /// The Core Nodes project every project resolves as an import, when the unit carries it.
    pub(crate) core_nodes_project_directory: Option<PathBuf>,
    /// The PyTorch build a project that locks PyTorch takes in place of PyPI's; `None` where
    /// PyPI's is the one to run.
    pub(crate) pytorch_build_for_the_machines_gpu: Option<PyTorchBuildForTheMachinesGpu>,
}

impl PackagesTheRuntimeUnitCarries {
    /// Whether one of the first-party module wheels installs `distribution_name`.
    pub(crate) fn carries_the_distribution(&self, distribution_name: &str) -> bool {
        self.first_party_module_wheels
            .iter()
            .filter_map(|module_wheel| the_distribution_name_of_the_module_wheel(module_wheel))
            .any(|carried| distribution_names_are_one(&carried, distribution_name))
    }

    /// What the unit whose lend is at `lend_directory` carries beside it.
    pub(crate) fn beside_the_lend(lend_directory: &Path) -> Self {
        let a_directory_that_is_there =
            |directory: Option<PathBuf>| directory.filter(|directory| directory.is_dir());
        Self {
            first_party_module_wheels: first_party_modules_directory_beside_the_lend(
                lend_directory,
            )
            .map(|directory| every_first_party_module_wheel_in(&directory))
            .unwrap_or_default(),
            carried_wheels_directory: a_directory_that_is_there(
                carried_wheels_directory_beside_the_lend(lend_directory),
            ),
            carried_python_downloads_directory: a_directory_that_is_there(
                carried_python_downloads_directory_beside_the_lend(lend_directory),
            ),
            core_nodes_project_directory: a_directory_that_is_there(
                core_nodes_project_directory_beside_the_lend(lend_directory),
            ),
            pytorch_build_for_the_machines_gpu: PyTorchBuildForTheMachinesGpu::of_this_machine(),
        }
    }
}

/// Where a venv holds its interpreter, from the venv's own directory.
pub(crate) const INTERPRETER_IN_A_VENV: &str = if cfg!(windows) {
    r"Scripts\python.exe"
} else {
    "bin/python"
};

/// The interpreter a project's comps run in: `<project>/.venv/bin/python`, or
/// `<project>\.venv\Scripts\python.exe` on Windows, taken as it is spelled,
/// never resolved through its symlink.
pub(crate) fn the_projects_venv_interpreter(project_directory: &Path) -> PathBuf {
    project_directory.join(".venv").join(INTERPRETER_IN_A_VENV)
}

/// Refuse `project_directory` unless it is an absolute path: a project is
/// named by its absolute path.
fn refuse_a_project_directory_not_named_by_its_absolute_path(
    project_directory: &Path,
) -> Result<(), Error> {
    if !project_directory.is_absolute() {
        return Err(Error::Configuration(format!(
            "the project directory `{}` is not an absolute path; a project is named by its \
             absolute path",
            project_directory.display()
        )));
    }
    Ok(())
}

/// Refuse `project_directory` as one no `.venv` is made in: one not named by its absolute
/// path, or one that does not exist.
pub(crate) fn refuse_a_project_directory_no_venv_is_made_in(
    project_directory: &Path,
) -> Result<(), ProjectVenvNotMade> {
    refuse_a_project_directory_not_named_by_its_absolute_path(project_directory)
        .map_err(ProjectVenvNotMade::Refused)?;
    if !project_directory.is_dir() {
        return Err(ProjectVenvNotMade::Refused(Error::Configuration(format!(
            "the project directory {} does not exist",
            project_directory.display()
        ))));
    }
    Ok(())
}

/// How long `.venv/bin/python -I -c ""` may take to show that the venv's
/// interpreter runs.
pub(crate) const PROJECT_VENV_INTERPRETER_PROBE_BOUND: Duration = Duration::from_secs(10);

/// Why a venv is not made by a runtime given no uv.
pub(crate) const THE_RUNTIME_UNIT_CARRIES_NO_UV: &str =
    "the runtime unit carries no uv; rebuild it with `cargo xtask build-runtime`";

/// The variables besides `PYTHON*` a sync is started without, so uv makes the
/// project's own `.venv` from its `.python-version`.
const VARIABLES_A_PROJECT_VENV_SYNC_IS_STARTED_WITHOUT: [&str; 2] =
    ["VIRTUAL_ENV", "UV_PROJECT_ENVIRONMENT"];

/// `uv` lists each Python it installs in the Windows registry unless this is `0`. The entry would
/// offer the runtime's own Python to other programs, and outlive its files.
const UV_PYTHON_INSTALL_REGISTRY_VARIABLE: &str = "UV_PYTHON_INSTALL_REGISTRY";

/// What a sync's standard-error lines are logged under.
const PROJECT_VENV_SYNC_STANDARD_ERROR_LOG_LABEL: &str = "project-venv-uv-sync";

/// The file that makes a folder a Python venv.
const PYVENV_CONFIG_FILE_NAME: &str = "pyvenv.cfg";

/// What the probe of a venv's interpreter is named in the runtime's log.
const PROJECT_VENV_INTERPRETER_PROBE_LOG_LABEL: &str = "project-venv-interpreter-probe";

/// Why a project's `.venv` was not made.
#[derive(Debug)]
pub(crate) enum ProjectVenvNotMade {
    /// Refused for the directory the caller gave, or cut short by the
    /// runtime's shutdown: nothing is recorded for it.
    Refused(Error),
    /// The venv could not be made; the project is recorded failed for this.
    Failed {
        /// uv's own words, or why uv never ran.
        failed_because: String,
    },
}

impl From<ProjectVenvNotMade> for Error {
    fn from(venv_not_made: ProjectVenvNotMade) -> Self {
        match venv_not_made {
            ProjectVenvNotMade::Refused(refusal) => refusal,
            ProjectVenvNotMade::Failed { failed_because } => Error::Runtime(failed_because),
        }
    }
}

/// Make the `.venv` of the project in `project_directory` current with
/// `runtime_unit_uv`: one whose interpreter does not run is removed and made
/// again by `uv sync`, one whose interpreter runs is synced again when the
/// project's `pyproject.toml` or `uv.lock`, the runtime's version or the
/// first-party modules it carries changed since its last sync. Each wheel of
/// `first_party_module_wheels` is linked into the project first, and installed
/// from its link after the sync.
/// A sync is unbounded — uv's own network timeouts end a stalled download —
/// cut short whenever `is_interrupted_by_the_host` reports true, and reported
/// line by line to `report_of_the_venv_sync` when one is given. A load makes these three
/// steps itself, its move of the project's first-party packages between the second and the
/// third.
#[cfg(test)]
pub(crate) fn make_the_projects_venv_current_with_the_runtime_unit_uv(
    project_directory: &Path,
    runtime_unit_uv: Option<&Path>,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
    report_of_the_venv_sync: Option<ProjectActionVenvSyncReport>,
) -> Result<(), ProjectVenvNotMade> {
    refuse_a_project_directory_no_venv_is_made_in(project_directory)?;
    link_what_the_runtime_unit_carries_into_the_project(
        project_directory,
        packages_the_runtime_unit_carries,
    )?;
    make_the_linked_projects_venv_current_with_the_runtime_unit_uv(
        project_directory,
        runtime_unit_uv,
        packages_the_runtime_unit_carries,
        is_interrupted_by_the_host,
        report_of_the_venv_sync,
    )
}

/// [`make_the_projects_venv_current_with_the_runtime_unit_uv`] for a project directory its
/// caller has refused as [`refuse_a_project_directory_no_venv_is_made_in`] does and linked
/// what the runtime unit carries into, as
/// [`link_what_the_runtime_unit_carries_into_the_project`] does.
pub(crate) fn make_the_linked_projects_venv_current_with_the_runtime_unit_uv(
    project_directory: &Path,
    runtime_unit_uv: Option<&Path>,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
    report_of_the_venv_sync: Option<ProjectActionVenvSyncReport>,
) -> Result<(), ProjectVenvNotMade> {
    let project = project_directory.display();
    let an_interrupt_refusal = || {
        ProjectVenvNotMade::Refused(Error::Runtime(format!(
            "the .venv of {project} was not made: {}",
            what_interrupted_a_load()
        )))
    };
    let interpreter = the_projects_venv_interpreter(project_directory);
    let venv = project_directory.join(".venv");
    let why_the_interpreter_does_not_run = match probe_the_venv_interpreter(
        &interpreter,
        project_directory,
        is_interrupted_by_the_host,
    ) {
        VenvInterpreterProbe::Runs => None,
        VenvInterpreterProbe::CutShortByTheHost => return Err(an_interrupt_refusal()),
        VenvInterpreterProbe::DoesNotRun { why } => Some(why),
    };
    let sync_stamp_now =
        the_venv_sync_stamp_of(project_directory, packages_the_runtime_unit_carries);
    let Some(why_the_interpreter_does_not_run) = why_the_interpreter_does_not_run else {
        let synced_with_what_it_holds_now = sync_stamp_now.as_deref()
            == std::fs::read_to_string(venv.join(PROJECT_VENV_SYNC_STAMP_FILE_NAME))
                .ok()
                .as_deref();
        let Some(runtime_unit_uv) = runtime_unit_uv.filter(|uv| uv.is_file()) else {
            return Ok(());
        };
        let current = synced_with_what_it_holds_now
            && every_first_party_module_is_installed_in(
                &venv,
                &the_modules_the_runtime_installs_in(
                    project_directory,
                    packages_the_runtime_unit_carries,
                )
                .into_iter()
                .map(|module| module.wheel)
                .collect::<Vec<_>>(),
            )
            && the_venv_holds_the_pytorch_build_the_machines_gpu_runs(
                project_directory,
                packages_the_runtime_unit_carries,
            );
        if current || sync_stamp_now.is_none() {
            return Ok(());
        }
        tracing::info!(
            "{} was synced with another pyproject.toml, uv.lock, runtime or first-party \
             module, or a sync outside the runtime took a first-party module or its PyTorch \
             build out, so it is synced again with {}",
            venv.display(),
            runtime_unit_uv.display()
        );
        return sync_the_venv_with_the_runtime_unit_uv(
            project_directory,
            runtime_unit_uv,
            packages_the_runtime_unit_carries,
            is_interrupted_by_the_host,
            WhatAFailedSyncLeaves::TheVenvForTheNextSync,
            report_of_the_venv_sync,
        );
    };
    let Some(runtime_unit_uv) = runtime_unit_uv.filter(|uv| uv.is_file()) else {
        return Err(ProjectVenvNotMade::Failed {
            failed_because: format!(
                "{why_the_interpreter_does_not_run}, and {THE_RUNTIME_UNIT_CARRIES_NO_UV}"
            ),
        });
    };
    if sync_stamp_now.is_none() {
        return Err(ProjectVenvNotMade::Failed {
            failed_because: format!(
                "{why_the_interpreter_does_not_run}, and {project} holds no pyproject.toml to \
                 make its .venv from: uv makes a project's .venv from the project's own \
                 pyproject.toml, and in a folder without one it would sync the project above it"
            ),
        });
    }
    if is_interrupted_by_the_host() {
        return Err(an_interrupt_refusal());
    }
    tracing::info!(
        "{why_the_interpreter_does_not_run}, so {} is made again with {}",
        venv.display(),
        runtime_unit_uv.display()
    );
    remove_the_venv_that_stands_at(&venv)?;
    sync_the_venv_with_the_runtime_unit_uv(
        project_directory,
        runtime_unit_uv,
        packages_the_runtime_unit_carries,
        is_interrupted_by_the_host,
        WhatAFailedSyncLeaves::NoVenv,
        report_of_the_venv_sync,
    )
}

/// Whether no PyTorch of the project's `.venv` is PyPI's build where this machine takes another.
fn the_venv_holds_the_pytorch_build_the_machines_gpu_runs(
    project_directory: &Path,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> bool {
    if packages_the_runtime_unit_carries
        .pytorch_build_for_the_machines_gpu
        .is_none()
    {
        return true;
    }
    pytorch_in_the_lock_of(project_directory) != PyTorchInTheProjectsLock::FromPyPi
        || !a_pytorch_distribution_is_pypis_build(&project_directory.join(".venv"))
}

/// Link each package of `packages_the_runtime_unit_carries` into the project at
/// `project_directory`: its first-party modules, the Core Nodes project and its carried wheels.
/// The project's `pyproject.toml` names none of them, and a runtime that carries first-party
/// modules takes out what an earlier one declared there.
pub(crate) fn link_what_the_runtime_unit_carries_into_the_project(
    project_directory: &Path,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Result<(), ProjectVenvNotMade> {
    link_each_first_party_module_into_the_project(
        project_directory,
        &packages_the_runtime_unit_carries.first_party_module_wheels,
    )?;
    link_the_core_nodes_project_into_the_project(
        project_directory,
        packages_the_runtime_unit_carries
            .core_nodes_project_directory
            .as_deref(),
    )?;
    link_the_carried_wheels_into_the_project(
        project_directory,
        packages_the_runtime_unit_carries
            .carried_wheels_directory
            .as_deref(),
    )?;
    if packages_the_runtime_unit_carries
        .first_party_module_wheels
        .is_empty()
    {
        return Ok(());
    }
    take_what_an_earlier_runtime_declared_out_of_the_project(project_directory)
}

/// Fail a from-scratch making of the `.venv` of the project in `project_directory` by a
/// runtime given no uv, before anything of the project is removed.
pub(crate) fn fail_a_from_scratch_making_by_a_runtime_given_no_uv(
    project_directory: &Path,
    runtime_unit_uv: Option<&Path>,
) -> Result<(), ProjectVenvNotMade> {
    if runtime_unit_uv.is_some_and(Path::is_file) {
        return Ok(());
    }
    Err(ProjectVenvNotMade::Failed {
        failed_because: format!(
            "{} was not brought to this runtime from scratch: {THE_RUNTIME_UNIT_CARRIES_NO_UV}",
            project_directory.display()
        ),
    })
}

/// Make the `.venv` of the project in `project_directory` again from nothing with
/// `runtime_unit_uv`: what stands at `.venv` is removed, whether or not its interpreter runs,
/// and [`make_the_linked_projects_venv_current_with_the_runtime_unit_uv`] makes it, so its
/// caller has refused and linked as that function asks, and failed a runtime given no uv as
/// [`fail_a_from_scratch_making_by_a_runtime_given_no_uv`] does.
pub(crate) fn make_the_linked_projects_venv_from_scratch_with_the_runtime_unit_uv(
    project_directory: &Path,
    runtime_unit_uv: Option<&Path>,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
    report_of_the_venv_sync: Option<ProjectActionVenvSyncReport>,
) -> Result<(), ProjectVenvNotMade> {
    remove_the_venv_that_stands_at(&project_directory.join(".venv"))?;
    make_the_linked_projects_venv_current_with_the_runtime_unit_uv(
        project_directory,
        runtime_unit_uv,
        packages_the_runtime_unit_carries,
        is_interrupted_by_the_host,
        report_of_the_venv_sync,
    )
}

/// `<runtime_unit_uv> lock` in `project_directory`, each package the unit carries linked
/// into the project first, offline first when the unit carries wheels; refused in uv's own words
/// when the requirements its `pyproject.toml` declares cannot be resolved.
pub(crate) fn lock_the_projects_python_requirements_with_the_runtime_unit_uv(
    project_directory: &Path,
    runtime_unit_uv: &Path,
    packages_the_runtime_unit_carries: &PackagesTheRuntimeUnitCarries,
) -> Result<(), String> {
    link_what_the_runtime_unit_carries_into_the_project(
        project_directory,
        packages_the_runtime_unit_carries,
    )
    .map_err(|not_linked| Error::from(not_linked).to_string())?;
    let runs = the_uv_runs_tried_in_turn(
        runtime_unit_uv,
        project_directory,
        &["lock"],
        &the_arguments_that_resolve_beside_the_carried_packages(
            project_directory,
            packages_the_runtime_unit_carries,
        ),
        packages_the_runtime_unit_carries,
    );
    let last_run = runs.len() - 1;
    for (run_index, (step, mut command)) in runs.into_iter().enumerate() {
        let run = run_a_child_process_to_its_exit_within(
            &mut command,
            PROJECT_VENV_SYNC_STANDARD_ERROR_LOG_LABEL,
            Duration::MAX,
            &|| false,
        )
        .map_err(|spawn_failure| {
            format!(
                "`{} {}` could not be started in {}: {spawn_failure}",
                runtime_unit_uv.display(),
                step.trim_start_matches("uv "),
                project_directory.display()
            )
        })?;
        if run.exited_successfully() {
            return Ok(());
        }
        if run_index < last_run {
            tracing::info!(
                "`{step}` could not lock {} from what the runtime carries and uv's cache, so it \
                 locks from the project's indexes: {}",
                project_directory.display(),
                run.standard_error_as_a_refusal_quotes_it()
            );
            continue;
        }
        return Err(format!(
            "`{step}` failed in {}: it exited with {}. {}",
            project_directory.display(),
            run.exit_status_rendered(),
            run.standard_error_as_a_refusal_quotes_it()
        ));
    }
    Ok(())
}

/// What a probe of a venv's interpreter found.
enum VenvInterpreterProbe {
    /// It started and exited successfully within the probe's bound.
    Runs,
    /// It did not, for `why`.
    DoesNotRun { why: String },
    /// The runtime's host interrupted the probe, which found nothing.
    CutShortByTheHost,
}

/// Whether `interpreter` belongs to a venv that holds its [`PYVENV_CONFIG_FILE_NAME`], without which
/// it runs and finds none of the venv's packages, and starts and exits successfully within
/// [`PROJECT_VENV_INTERPRETER_PROBE_BOUND`].
fn probe_the_venv_interpreter(
    interpreter: &Path,
    project_directory: &Path,
    is_interrupted_by_the_host: &dyn Fn() -> bool,
) -> VenvInterpreterProbe {
    let pyvenv_config = project_directory
        .join(".venv")
        .join(PYVENV_CONFIG_FILE_NAME);
    if interpreter.is_file() && !pyvenv_config.is_file() {
        return VenvInterpreterProbe::DoesNotRun {
            why: format!("{} is missing", pyvenv_config.display()),
        };
    }
    let mut command = a_command_detached_from_the_terminal_in(interpreter, project_directory);
    command.args(["-I", "-c", ""]).stderr(Stdio::null());
    let interpreter = interpreter.display();
    let probe = match run_a_child_process_to_its_exit_within(
        &mut command,
        PROJECT_VENV_INTERPRETER_PROBE_LOG_LABEL,
        PROJECT_VENV_INTERPRETER_PROBE_BOUND,
        is_interrupted_by_the_host,
    ) {
        Ok(probe) => probe,
        Err(not_started) => {
            return VenvInterpreterProbe::DoesNotRun {
                why: format!("{interpreter} does not start: {not_started}"),
            };
        }
    };
    if probe.exited_successfully() {
        return VenvInterpreterProbe::Runs;
    }
    let why = match probe.ended {
        HowABoundedChildProcessRunEnded::Exited => {
            format!("{interpreter} exits with {}", probe.exit_status_rendered())
        }
        HowABoundedChildProcessRunEnded::BoundElapsed => format!(
            "{interpreter} did not exit within {}s",
            PROJECT_VENV_INTERPRETER_PROBE_BOUND.as_secs_f64()
        ),
        HowABoundedChildProcessRunEnded::InterruptedByTheHost => {
            return VenvInterpreterProbe::CutShortByTheHost;
        }
    };
    VenvInterpreterProbe::DoesNotRun { why }
}

/// `program` started in `project_directory` with nothing on its standard
/// input or output, in a process group of its own and given no descriptor
/// beyond its standard streams.
fn a_command_detached_from_the_terminal_in(program: &Path, project_directory: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .current_dir(project_directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    detach_child_from_the_terminal_and_bind_its_lifetime_to_ours(&mut command);
    give_the_child_no_descriptor_beyond_stdio(&mut command);
    command
}

/// `runtime_unit_uv` started in `project_directory` without the variables
/// that would point it at another Python or another venv, and listing no Python it installs in the
/// Windows registry.
pub(crate) fn project_venv_uv_command(runtime_unit_uv: &Path, project_directory: &Path) -> Command {
    let mut command = a_command_detached_from_the_terminal_in(runtime_unit_uv, project_directory);
    command.stderr(Stdio::piped());
    remove_every_python_variable_named_in(
        &mut command,
        std::env::vars_os().map(|(variable_name, _)| variable_name),
    );
    for variable_name in VARIABLES_A_PROJECT_VENV_SYNC_IS_STARTED_WITHOUT {
        command.env_remove(variable_name);
    }
    command.env(UV_PYTHON_INSTALL_REGISTRY_VARIABLE, "0");
    command
}

/// Remove what stands at `venv`, the file that makes it a venv first, so one whose removal is cut
/// short is made again rather than taken for whole.
fn remove_the_venv_that_stands_at(venv: &Path) -> Result<(), ProjectVenvNotMade> {
    let is_a_folder_of_its_own = venv
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir() && !stands_for_a_directory(&metadata));
    if is_a_folder_of_its_own {
        remove_what_stands_at(&venv.join(PYVENV_CONFIG_FILE_NAME))?;
    }
    remove_what_stands_at(venv)
}

/// Remove what stands at `path` — a directory, a file or a link, never what a
/// link points at — when it is there.
fn remove_what_stands_at(path: &Path) -> Result<(), ProjectVenvNotMade> {
    let removed = match path.symlink_metadata() {
        Err(not_there) if not_there.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(unreadable) => Err(unreadable),
        Ok(metadata) if stands_for_a_directory(&metadata) => remove_a_directory_link(path),
        Ok(metadata) if metadata.is_dir() => remove_a_folder_once_no_program_holds_it(path),
        Ok(_) => remove_a_file_once_no_program_holds_it(path),
    };
    removed.map_err(|not_removed| ProjectVenvNotMade::Failed {
        failed_because: format!("{} could not be removed: {not_removed}", path.display()),
    })
}

#[cfg(test)]
mod tests;
