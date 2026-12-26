// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The PyTorch build a project's `.venv` takes on a Windows machine. PyPI's
//! Windows build runs on the CPU alone, and no single CUDA build runs on every GPU, while the
//! project's `uv.lock` is the same on each machine. So the lock names PyTorch's version, and the
//! build that runs on the machine's GPU is installed beside what the lock installs.

use std::path::Path;
use std::process::{Command, Stdio};

use super::project_venv_sync_stamp::every_installed_dist_info_name_in;
use super::{project_venv_uv_command, the_projects_venv_interpreter};

/// The distributions PyTorch publishes one build of per CUDA version.
const DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION: [&str; 3] =
    ["torch", "torchvision", "torchaudio"];

/// TensorRT's distributions, gigabytes that run on no GPU [`PyTorchBuildForTheMachinesGpu`] gives
/// another build than its newest.
const TENSORRT_DISTRIBUTIONS: [&str; 4] = [
    "tensorrt",
    "tensorrt-cu13",
    "tensorrt-cu13-bindings",
    "tensorrt-cu13-libs",
];

/// The oldest CUDA compute capability the CUDA 13 builds and TensorRT run on: the GTX 16 and
/// RTX 20 series.
const OLDEST_COMPUTE_CAPABILITY_CUDA_13_RUNS_ON: (i32, i32) = (7, 5);

/// The registry `uv.lock` names for a distribution the project gives no index of its own.
const PYPI_REGISTRY: &str = "https://pypi.org/simple";

/// Which of PyTorch's builds runs on the machine's GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PyTorchBuildForTheMachinesGpu {
    /// The last build for the GTX 9 and GTX 10 series, which PyTorch published up to 2.14.
    ForCuda12_6,
    /// The newest build the installed driver runs, as uv finds it.
    TheNewestTheDriverRuns,
    /// The build for a machine with no NVIDIA GPU.
    ForTheCpu,
}

impl PyTorchBuildForTheMachinesGpu {
    /// The build for an NVIDIA GPU of `compute_capability`, major then minor, or for a machine
    /// with none.
    pub(super) fn for_compute_capability(compute_capability: Option<(i32, i32)>) -> Self {
        match compute_capability {
            None => Self::ForTheCpu,
            Some(older) if older < OLDEST_COMPUTE_CAPABILITY_CUDA_13_RUNS_ON => Self::ForCuda12_6,
            Some(_) => Self::TheNewestTheDriverRuns,
        }
    }

    /// The build for this machine, its GPU asked of the driver once per process; `None` off
    /// Windows, where PyPI's build is the one that runs on the GPU.
    pub(crate) fn of_this_machine() -> Option<Self> {
        static OF_THIS_MACHINE: std::sync::OnceLock<PyTorchBuildForTheMachinesGpu> =
            std::sync::OnceLock::new();
        cfg!(windows).then(|| {
            *OF_THIS_MACHINE.get_or_init(|| {
                let compute_capability = newest_compute_capability_of_this_machines_nvidia_gpus()
                    .unwrap_or_else(|no_answer| {
                        tracing::warn!(
                            %no_answer,
                            "the NVIDIA driver did not say which GPU this machine has, so \
                             projects take the PyTorch build for the CPU until the runtime \
                             starts again"
                        );
                        None
                    });
                Self::for_compute_capability(compute_capability)
            })
        })
    }

    /// The distributions `uv sync` leaves out of the `.venv`: those this build is installed in
    /// place of, and TensorRT's where it can't run.
    pub(super) fn distributions_a_sync_leaves_out(self) -> Vec<&'static str> {
        let mut left_out = DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION.to_vec();
        if self != Self::TheNewestTheDriverRuns {
            left_out.extend(TENSORRT_DISTRIBUTIONS);
        }
        left_out
    }

    /// The build as uv's `--torch-backend` names it.
    pub(super) fn uv_torch_backend(self) -> &'static str {
        match self {
            Self::ForCuda12_6 => "cu126",
            Self::TheNewestTheDriverRuns => "auto",
            Self::ForTheCpu => "cpu",
        }
    }
}

/// How `uv.lock` holds [`DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION`].
#[derive(Debug, PartialEq, Eq)]
pub(super) enum PyTorchInTheProjectsLock {
    /// The lock lists none of them.
    NotLocked,
    /// Each it lists is from PyPI, for this machine or for another.
    FromPyPi,
    /// One from an index or path the project names, so the project chose its build.
    FromASourceOfTheProjects,
}

/// How the `uv.lock` of the project in `project_directory` holds PyTorch; as not locked where
/// the file is missing or is not a lock.
pub(super) fn pytorch_in_the_lock_of(project_directory: &Path) -> PyTorchInTheProjectsLock {
    let locked_packages = std::fs::read_to_string(project_directory.join("uv.lock"))
        .ok()
        .and_then(|lock| lock.parse::<toml::Table>().ok())
        .and_then(|lock| lock.get("package")?.as_array().cloned())
        .unwrap_or_default();
    let mut registries_of_pytorch = locked_packages
        .iter()
        .filter(|package| {
            package
                .get("name")
                .and_then(toml::Value::as_str)
                .is_some_and(|name| DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION.contains(&name))
        })
        .map(|package| package.get("source")?.get("registry")?.as_str())
        .peekable();
    if registries_of_pytorch.peek().is_none() {
        PyTorchInTheProjectsLock::NotLocked
    } else if registries_of_pytorch.all(|registry| registry == Some(PYPI_REGISTRY)) {
        PyTorchInTheProjectsLock::FromPyPi
    } else {
        PyTorchInTheProjectsLock::FromASourceOfTheProjects
    }
}

/// The uv run that writes to `requirements_file` what a `uv sync` of the project installs, one
/// `name==version ; marker` a line: `uv.lock` also lists what only an extra or a group asks for.
pub(super) fn the_uv_run_that_writes_what_a_sync_installs(
    runtime_unit_uv: &Path,
    project_directory: &Path,
    requirements_file: &Path,
) -> (String, Command) {
    let mut command = project_venv_uv_command(runtime_unit_uv, project_directory);
    command
        .args([
            "export",
            "--quiet",
            "--frozen",
            "--no-hashes",
            "--no-annotate",
        ])
        .arg("--output-file")
        .arg(requirements_file)
        .stdout(Stdio::null());
    ("uv export".to_owned(), command)
}

/// The lines of `exported_requirements` that require PyTorch's distributions.
pub(super) fn the_pytorch_requirements_in(exported_requirements: &str) -> Vec<String> {
    exported_requirements
        .lines()
        .filter(|requirement| {
            requirement.split_once("==").is_some_and(|(name, _)| {
                DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION.contains(&name)
            })
        })
        .map(str::to_owned)
        .collect()
}

/// The uv runs that install `build` of `locked_requirements` into the project's `.venv`, tried in
/// turn. A build PyTorch publishes no more ends before the locked versions, and then the newest
/// ones up to them are taken, out of uv's cache only once the index is out of reach.
pub(super) fn the_uv_runs_that_install_pytorch(
    runtime_unit_uv: &Path,
    project_directory: &Path,
    build: PyTorchBuildForTheMachinesGpu,
    locked_requirements: &[String],
) -> Vec<(String, Command)> {
    [
        ("uv pip install --offline", &["--offline"][..], "=="),
        ("uv pip install", &[][..], "=="),
        ("uv pip install up to the locked version", &[][..], "<="),
        (
            "uv pip install --offline up to the locked version",
            &["--offline"][..],
            "<=",
        ),
    ]
    .into_iter()
    .map(|(step, offline, version_operator)| {
        let mut command = project_venv_uv_command(runtime_unit_uv, project_directory);
        command
            .args(["pip", "install", "--torch-backend"])
            .arg(build.uv_torch_backend())
            .arg("--python")
            .arg(the_projects_venv_interpreter(project_directory))
            .args(offline)
            .args(
                locked_requirements
                    .iter()
                    .map(|requirement| requirement.replacen("==", version_operator, 1)),
            );
        (step.to_owned(), command)
    })
    .collect()
}

/// Whether `venv` holds one of PyTorch's distributions as PyPI builds it, as a `uv sync` a
/// person runs installs it: a build of PyTorch's index has a local version part such as `+cu126`.
pub(super) fn a_pytorch_distribution_is_pypis_build(venv: &Path) -> bool {
    every_installed_dist_info_name_in(venv)
        .iter()
        .any(|installed| {
            !installed.contains('+')
                && installed.split_once('-').is_some_and(|(name, _)| {
                    DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION.contains(&name)
                })
        })
}

/// The highest CUDA compute capability among this machine's NVIDIA GPUs; `Ok(None)` where it has
/// none, and `Err` where the driver's management library is there and answers for none of them.
#[cfg(windows)]
fn newest_compute_capability_of_this_machines_nvidia_gpus() -> Result<Option<(i32, i32)>, String> {
    use std::ffi::{c_int, c_uint, c_void};

    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library, Symbol};

    const NVML_SUCCESS: c_int = 0;
    /// What a machine whose NVIDIA GPU was taken out answers, its driver still installed.
    const NVML_ERROR_DRIVER_NOT_LOADED: c_int = 9;
    type NvmlDevice = *mut c_void;

    let refusal_of = |call: &str, answer: c_int| {
        if answer == NVML_SUCCESS {
            Ok(())
        } else {
            Err(format!("{call} answered {answer}"))
        }
    };

    // SAFETY: NVIDIA's driver installs the library in the system folder, the only one it is
    // looked for in, and each entry point has the signature nvml.h declares. A pointer passed
    // is to a live local, and a device handle is used between init and shutdown.
    unsafe {
        let Ok(library) = Library::load_with_flags("nvml.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) else {
            return Ok(None);
        };
        let missing = |not_there: libloading::Error| format!("nvml.dll: {not_there}");
        let init: Symbol<unsafe extern "C" fn() -> c_int> =
            library.get(b"nvmlInit_v2\0").map_err(missing)?;
        let shutdown: Symbol<unsafe extern "C" fn() -> c_int> =
            library.get(b"nvmlShutdown\0").map_err(missing)?;
        let device_count: Symbol<unsafe extern "C" fn(*mut c_uint) -> c_int> =
            library.get(b"nvmlDeviceGetCount_v2\0").map_err(missing)?;
        let device_at: Symbol<unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> c_int> = library
            .get(b"nvmlDeviceGetHandleByIndex_v2\0")
            .map_err(missing)?;
        let compute_capability_of: Symbol<
            unsafe extern "C" fn(NvmlDevice, *mut c_int, *mut c_int) -> c_int,
        > = library
            .get(b"nvmlDeviceGetCudaComputeCapability\0")
            .map_err(missing)?;

        match init() {
            NVML_ERROR_DRIVER_NOT_LOADED => return Ok(None),
            answer => refusal_of("nvmlInit", answer)?,
        }
        let mut count: c_uint = 0;
        let newest = refusal_of("nvmlDeviceGetCount", device_count(&mut count)).and_then(|()| {
            let (answered, refused): (Vec<_>, Vec<_>) = (0..count)
                .map(|index| {
                    let mut device: NvmlDevice = std::ptr::null_mut();
                    let (mut major, mut minor): (c_int, c_int) = (0, 0);
                    refusal_of("nvmlDeviceGetHandleByIndex", device_at(index, &mut device))?;
                    refusal_of(
                        "nvmlDeviceGetCudaComputeCapability",
                        compute_capability_of(device, &mut major, &mut minor),
                    )?;
                    Ok::<_, String>((major, minor))
                })
                .partition(Result::is_ok);
            match answered.into_iter().flatten().max() {
                Some(newest) => Ok(Some(newest)),
                None => refused.into_iter().next().transpose(),
            }
        });
        shutdown();
        newest
    }
}

#[cfg(not(windows))]
fn newest_compute_capability_of_this_machines_nvidia_gpus() -> Result<Option<(i32, i32)>, String> {
    Ok(None)
}
