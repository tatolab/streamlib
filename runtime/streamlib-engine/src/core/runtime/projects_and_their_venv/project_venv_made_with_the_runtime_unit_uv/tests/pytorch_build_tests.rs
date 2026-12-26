// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The PyTorch build a project's `.venv` takes for the machine's GPU: which one, how it is
//! installed beside what the lock installs, and when a venv that lost it is synced again.

use super::super::pytorch_build_for_the_machines_gpu::PyTorchBuildForTheMachinesGpu;
use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

/// A stub uv body for which a project installs the PyTorch [`a_lock_with_torch_from`] locks,
/// torchaudio on Linux alone.
const EXPORTS_THE_LOCKED_PYTORCH: &str = r#"case "$1" in export) for last; do :; done
printf 'six==1.17.0\ntorch==2.15.0\ntorchvision==0.30.0 ; python_full_version < "3.15"\n' > "$last";; esac"#;

const A_GTX_1080: Option<(i32, i32)> = Some((6, 1));
const AN_RTX_3090: Option<(i32, i32)> = Some((8, 6));
const NO_NVIDIA_GPU: Option<(i32, i32)> = None;

fn a_lock_with_torch_from(registry: &str) -> String {
    format!(
        "version = 1\n\n\
         [[package]]\nname = \"six\"\nversion = \"1.17.0\"\n\
         source = {{ registry = \"https://pypi.org/simple\" }}\n\n\
         [[package]]\nname = \"torch\"\nversion = \"2.15.0\"\n\
         source = {{ registry = \"{registry}\" }}\n\n\
         [[package]]\nname = \"torchvision\"\nversion = \"0.30.0\"\n\
         source = {{ registry = \"https://pypi.org/simple\" }}\n"
    )
}

fn given_a_lock_with_torch_from(project: &ProjectAndAStubUv, registry: &str) {
    std::fs::write(
        project.project_directory.join("uv.lock"),
        a_lock_with_torch_from(registry),
    )
    .expect("the project's uv.lock");
}

fn make_the_venv_on_a_machine_with(
    project: &ProjectAndAStubUv,
    compute_capability: Option<(i32, i32)>,
) -> Result<(), ProjectVenvNotMade> {
    make_the_projects_venv_current_with_the_runtime_unit_uv(
        &project.project_directory,
        Some(&project.stub_uv),
        &PackagesTheRuntimeUnitCarries {
            pytorch_build_for_the_machines_gpu: Some(
                PyTorchBuildForTheMachinesGpu::for_compute_capability(compute_capability),
            ),
            ..PackagesTheRuntimeUnitCarries::default()
        },
        &|| false,
        None,
    )
}

/// The stub uv's runs without the working directory each ends with.
fn the_arguments_of_each_uv_run(project: &ProjectAndAStubUv) -> Vec<String> {
    project
        .uv_runs()
        .iter()
        .map(|run| run.rsplit_once(" in ").expect("a run").0.to_owned())
        .collect()
}

const A_SYNC_THAT_LEAVES_PYTORCH_OUT: &str = "sync --no-install-package torch \
     --no-install-package torchvision --no-install-package torchaudio";

/// [`A_SYNC_THAT_LEAVES_PYTORCH_OUT`] on a machine TensorRT can't run on.
fn a_sync_that_leaves_pytorch_and_tensorrt_out() -> String {
    format!(
        "{A_SYNC_THAT_LEAVES_PYTORCH_OUT} --no-install-package tensorrt \
         --no-install-package tensorrt-cu13 --no-install-package tensorrt-cu13-bindings \
         --no-install-package tensorrt-cu13-libs"
    )
}

fn the_export_of_what_a_sync_installs(project: &ProjectAndAStubUv) -> String {
    format!(
        "export --quiet --frozen --no-hashes --no-annotate --output-file {}",
        project
            .venv()
            .join("tatolab-runtime-sync-requirements.txt")
            .display()
    )
}

fn a_pytorch_install(
    project: &ProjectAndAStubUv,
    backend: &str,
    offline: &str,
    version_operator: &str,
) -> String {
    format!(
        "pip install --torch-backend {backend} --python {}{offline} torch{version_operator}2.15.0 \
         torchvision{version_operator}0.30.0 ; python_full_version < \"3.15\"",
        project.interpreter().display()
    )
}

#[test]
fn a_gpu_older_than_cuda_13_takes_the_newest_cuda_12_6_build_up_to_the_locked_version() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}\n{EXPORTS_THE_LOCKED_PYTORCH}\ncase \"$*\" in *==*|*--offline*) exit 1;; esac"
    ));
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");

    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project),
        [
            a_sync_that_leaves_pytorch_and_tensorrt_out(),
            the_export_of_what_a_sync_installs(&project),
            a_pytorch_install(&project, "cu126", " --offline", "=="),
            a_pytorch_install(&project, "cu126", "", "=="),
            a_pytorch_install(&project, "cu126", "", "<="),
        ]
    );
}

#[test]
fn with_no_network_the_older_build_is_taken_out_of_uvs_cache() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}\n{EXPORTS_THE_LOCKED_PYTORCH}\n\
         case \"$*\" in pip*--offline*\"<=\"*) ;; pip*) exit 1;; esac"
    ));
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");

    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project)[2..],
        [
            a_pytorch_install(&project, "cu126", " --offline", "=="),
            a_pytorch_install(&project, "cu126", "", "=="),
            a_pytorch_install(&project, "cu126", "", "<="),
            a_pytorch_install(&project, "cu126", " --offline", "<="),
        ]
    );
}

#[test]
fn a_gpu_cuda_13_runs_on_takes_the_locked_version_in_the_newest_build_its_driver_runs() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}\n{EXPORTS_THE_LOCKED_PYTORCH}"
    ));
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");

    make_the_venv_on_a_machine_with(&project, AN_RTX_3090).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project),
        [
            A_SYNC_THAT_LEAVES_PYTORCH_OUT.to_owned(),
            the_export_of_what_a_sync_installs(&project),
            a_pytorch_install(&project, "auto", " --offline", "=="),
        ]
    );
}

#[test]
fn a_project_that_locks_no_pytorch_installs_none() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);

    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project),
        [a_sync_that_leaves_pytorch_and_tensorrt_out()]
    );
}

#[test]
fn a_machine_with_no_nvidia_gpu_takes_the_build_for_the_cpu() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}\n{EXPORTS_THE_LOCKED_PYTORCH}"
    ));
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");

    make_the_venv_on_a_machine_with(&project, NO_NVIDIA_GPU).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project),
        [
            a_sync_that_leaves_pytorch_and_tensorrt_out(),
            the_export_of_what_a_sync_installs(&project),
            a_pytorch_install(&project, "cpu", " --offline", "=="),
        ]
    );
}

#[test]
fn a_project_that_names_pytorchs_index_itself_keeps_the_build_it_locked() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    given_a_lock_with_torch_from(&project, "https://download.pytorch.org/whl/cu128");

    make_the_venv_on_a_machine_with(&project, AN_RTX_3090).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project),
        [A_SYNC_THAT_LEAVES_PYTORCH_OUT, "sync"]
    );
}

#[test]
fn a_venv_a_sync_outside_the_runtime_gave_pypis_pytorch_is_synced_again() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{EXPORTS_THE_LOCKED_PYTORCH}\ncase \"$1\" in pip) rm -rf .venv/lib/python3.12/site-packages/*; \
         mkdir -p .venv/lib/python3.12/site-packages/torch-2.14.0+cu126.dist-info \
         .venv/lib/python3.12/site-packages/torchvision-0.29.0+cu126.dist-info;; esac",
    ));
    project.given_a_venv_interpreter_running("exit 0");
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");
    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the first sync");
    let runs_of_the_first_sync = project.uv_runs().len();

    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("nothing to sync");
    assert_eq!(project.uv_runs().len(), runs_of_the_first_sync);

    let site_packages = project.venv().join("lib/python3.12/site-packages");
    std::fs::remove_dir(site_packages.join("torch-2.14.0+cu126.dist-info")).unwrap();
    create_directory_and_its_missing_parents_at_the_process_umask(
        site_packages.join("torch-2.15.0.dist-info"),
    )
    .unwrap();
    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the second sync");
    assert_eq!(project.uv_runs().len(), 2 * runs_of_the_first_sync);
}

#[test]
fn a_lock_that_holds_pytorch_only_for_an_extra_installs_none() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}\ncase \"$1\" in export) \
         for last; do :; done; echo six==1.17.0 > \"$last\";; esac"
    ));
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");

    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the venv is made");

    assert_eq!(
        the_arguments_of_each_uv_run(&project),
        [
            a_sync_that_leaves_pytorch_and_tensorrt_out(),
            the_export_of_what_a_sync_installs(&project),
        ]
    );
}

#[test]
fn a_venv_a_failed_install_left_without_pytorch_is_synced_again() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "{EXPORTS_THE_LOCKED_PYTORCH}\ncase \"$1\" in pip) \
         test ! -e ../pytorchs-index-is-out-of-reach || exit 1;; esac"
    ));
    project.given_a_venv_interpreter_running("exit 0");
    given_a_lock_with_torch_from(&project, "https://pypi.org/simple");
    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the first sync");
    let pypis_torch = project
        .venv()
        .join("lib/python3.12/site-packages/torch-2.15.0.dist-info");
    create_directory_and_its_missing_parents_at_the_process_umask(&pypis_torch).unwrap();
    let out_of_reach = project
        .project_directory
        .join("../pytorchs-index-is-out-of-reach");
    std::fs::write(&out_of_reach, "").unwrap();
    let failed_because =
        the_reason_it_failed(make_the_venv_on_a_machine_with(&project, A_GTX_1080));
    assert!(
        failed_because.contains("uv pip install"),
        "{failed_because}"
    );
    std::fs::remove_dir(&pypis_torch).unwrap();
    std::fs::remove_file(&out_of_reach).unwrap();
    let runs_so_far = project.uv_runs().len();

    make_the_venv_on_a_machine_with(&project, A_GTX_1080).expect("the venv is made");

    assert!(project.uv_runs().len() > runs_so_far);
}

#[test]
fn compute_capability_7_5_is_the_oldest_that_takes_the_newest_build() {
    assert_eq!(
        [(7, 0), (7, 5)].map(|compute_capability| {
            PyTorchBuildForTheMachinesGpu::for_compute_capability(Some(compute_capability))
        }),
        [
            PyTorchBuildForTheMachinesGpu::ForCuda12_6,
            PyTorchBuildForTheMachinesGpu::TheNewestTheDriverRuns
        ]
    );
}
