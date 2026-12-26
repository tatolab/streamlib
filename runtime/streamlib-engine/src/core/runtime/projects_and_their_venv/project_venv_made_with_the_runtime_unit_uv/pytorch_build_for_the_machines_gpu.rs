// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The PyTorch build a project's `.venv` takes on a Windows machine. PyPI's
//! Windows build runs on the CPU alone, and no single CUDA build runs on every GPU, while the
//! project's `uv.lock` is the same on each machine. So the lock names PyTorch's version, and the
//! build that runs on the machine's GPU is installed beside what the lock installs.

use std::path::Path;
use std::process::Command;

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
    #[cfg(windows)]
    pub(crate) fn of_this_machine() -> Option<Self> {
        static OF_THIS_MACHINE: std::sync::OnceLock<PyTorchBuildForTheMachinesGpu> =
            std::sync::OnceLock::new();
        Some(*OF_THIS_MACHINE.get_or_init(|| {
            Self::for_compute_capability(newest_compute_capability_of_this_machines_nvidia_gpus())
        }))
    }

    /// The build for this machine, its GPU asked of the driver once per process; `None` off
    /// Windows, where PyPI's build is the one that runs on the GPU.
    #[cfg(not(windows))]
    pub(crate) fn of_this_machine() -> Option<Self> {
        None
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
    /// The project requires none of them.
    NotLocked,
    /// Each from PyPI, its name and version.
    FromPyPi(Vec<(String, String)>),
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
    let mut from_pypi: Vec<(String, String)> = Vec::new();
    for package in &locked_packages {
        let (Some(name), Some(version)) = (
            package.get("name").and_then(toml::Value::as_str),
            package.get("version").and_then(toml::Value::as_str),
        ) else {
            continue;
        };
        if !DISTRIBUTIONS_WITH_A_BUILD_PER_CUDA_VERSION.contains(&name) {
            continue;
        }
        let registry = package
            .get("source")
            .and_then(|source| source.get("registry"))
            .and_then(toml::Value::as_str);
        if registry != Some(PYPI_REGISTRY) {
            return PyTorchInTheProjectsLock::FromASourceOfTheProjects;
        }
        // A lock with one version per Python lists them oldest first.
        from_pypi.retain(|(already_listed, _)| already_listed != name);
        from_pypi.push((name.to_owned(), version.to_owned()));
    }
    if from_pypi.is_empty() {
        PyTorchInTheProjectsLock::NotLocked
    } else {
        PyTorchInTheProjectsLock::FromPyPi(from_pypi)
    }
}

/// The uv runs that install `build` of `locked_distributions` into the project's `.venv`, tried in
/// turn: the locked versions out of uv's cache, the same from PyTorch's index, and then the
/// newest versions that index holds up to the locked ones, as a build PyTorch publishes no more
/// ends before them.
pub(super) fn the_uv_runs_that_install_pytorch(
    runtime_unit_uv: &Path,
    project_directory: &Path,
    build: PyTorchBuildForTheMachinesGpu,
    locked_distributions: &[(String, String)],
) -> Vec<(String, Command)> {
    [(&["--offline"][..], "=="), (&[][..], "=="), (&[][..], "<=")]
        .into_iter()
        .map(|(offline, version_operator)| {
            let mut command = project_venv_uv_command(runtime_unit_uv, project_directory);
            command
                .args(["pip", "install", "--torch-backend"])
                .arg(build.uv_torch_backend())
                .arg("--python")
                .arg(the_projects_venv_interpreter(project_directory))
                .args(offline)
                .args(
                    locked_distributions
                        .iter()
                        .map(|(name, version)| format!("{name}{version_operator}{version}")),
                );
            let step = ["uv pip install"]
                .into_iter()
                .chain(offline.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            (step, command)
        })
        .collect()
}

/// Whether `venv` holds each of `locked_distributions` in a build of PyTorch's index, whose
/// versions carry a local part such as `+cu126`. A `uv sync` a person runs puts PyPI's in place.
pub(super) fn every_distribution_is_a_build_of_pytorchs_index(
    venv: &Path,
    locked_distributions: &[(String, String)],
) -> bool {
    let installed_dist_info_names = every_installed_dist_info_name_in(venv);
    locked_distributions.iter().all(|(name, _)| {
        let prefix = format!("{name}-");
        installed_dist_info_names
            .iter()
            .any(|installed| installed.starts_with(&prefix) && installed.contains('+'))
    })
}

/// The highest CUDA compute capability among this machine's NVIDIA GPUs, as the driver's
/// management library answers it; `None` where no NVIDIA driver is installed.
#[cfg(windows)]
fn newest_compute_capability_of_this_machines_nvidia_gpus() -> Option<(i32, i32)> {
    use std::ffi::{c_int, c_uint, c_void};

    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library, Symbol};

    const NVML_SUCCESS: c_int = 0;
    type NvmlDevice = *mut c_void;

    // SAFETY: NVIDIA's driver installs the library in the system folder, the only one it is
    // looked for in, and each entry point has the signature nvml.h declares. A pointer passed
    // is to a live local, and a device handle is used between init and shutdown.
    unsafe {
        let library = Library::load_with_flags("nvml.dll", LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let init: Symbol<unsafe extern "C" fn() -> c_int> = library.get(b"nvmlInit_v2\0").ok()?;
        let shutdown: Symbol<unsafe extern "C" fn() -> c_int> =
            library.get(b"nvmlShutdown\0").ok()?;
        let device_count: Symbol<unsafe extern "C" fn(*mut c_uint) -> c_int> =
            library.get(b"nvmlDeviceGetCount_v2\0").ok()?;
        let device_at: Symbol<unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> c_int> =
            library.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
        let compute_capability_of: Symbol<
            unsafe extern "C" fn(NvmlDevice, *mut c_int, *mut c_int) -> c_int,
        > = library.get(b"nvmlDeviceGetCudaComputeCapability\0").ok()?;
        if init() != NVML_SUCCESS {
            return None;
        }
        let mut count: c_uint = 0;
        if device_count(&mut count) != NVML_SUCCESS {
            count = 0;
        }
        let newest = (0..count)
            .filter_map(|index| {
                let mut device: NvmlDevice = std::ptr::null_mut();
                let (mut major, mut minor): (c_int, c_int) = (0, 0);
                (device_at(index, &mut device) == NVML_SUCCESS
                    && compute_capability_of(device, &mut major, &mut minor) == NVML_SUCCESS)
                    .then_some((major, minor))
            })
            .max();
        shutdown();
        newest
    }
}
