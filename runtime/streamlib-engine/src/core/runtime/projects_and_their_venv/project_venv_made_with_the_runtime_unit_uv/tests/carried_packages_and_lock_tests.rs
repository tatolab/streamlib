// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The packages the runtime unit carries linked into the project and installed beside its own, the carried Python and wheels a sync uses, and `uv lock`.

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::{
    create_directory_and_its_missing_parents_at_the_process_umask,
    create_directory_at_the_process_umask,
};

fn first_party_modules_only(
    first_party_module_wheels: &[PathBuf],
) -> PackagesTheRuntimeUnitCarries {
    PackagesTheRuntimeUnitCarries {
        first_party_module_wheels: first_party_module_wheels.to_vec(),
        ..PackagesTheRuntimeUnitCarries::default()
    }
}

/// A first-party module's wheel beside the project, of `distribution_name`.
fn a_first_party_module_beside(project: &ProjectAndAStubUv, distribution_name: &str) -> PathBuf {
    let imports_directory = project
        .project_directory
        .parent()
        .unwrap()
        .join("runtime-unit-imports");
    create_directory_and_its_missing_parents_at_the_process_umask(&imports_directory).unwrap();
    let module_wheel = imports_directory.join(format!(
        "{}-0.68.51-py3-none-any.whl",
        distribution_name.replace('-', "_")
    ));
    std::fs::write(&module_wheel, "a wheel").unwrap();
    module_wheel
}

fn the_projects_pyproject(project: &ProjectAndAStubUv) -> toml::Table {
    std::fs::read_to_string(project.project_directory.join("pyproject.toml"))
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn each_first_party_module_is_linked_and_installed_once_the_projects_own_requirements_are_synced() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");

    project
        .make_the_venv_with_the_first_party_modules(std::slice::from_ref(&compositor))
        .expect("the venv is made");

    let pyproject_as_written =
        std::fs::read_to_string(project.project_directory.join("pyproject.toml")).unwrap();
    assert_eq!(
        project.uv_runs(),
        the_uv_runs_installing_tatolab_compositor_in(&project)
    );
    assert_eq!(pyproject_as_written, "[project]\nname = \"p\"\n");
    assert!(link_to_a_carried_wheel::a_link_stands_for_the_wheel(
        &project
            .project_directory
            .join(".tatolab/first-party-imports/tatolab_compositor-0.68.51-py3-none-any.whl"),
        &compositor
    ));
}

/// A sync that leaves `tatolab-compositor` out, then its install from the project's link.
fn the_uv_runs_installing_tatolab_compositor_in(project: &ProjectAndAStubUv) -> Vec<String> {
    let project_resolved = project.the_project_directory_resolved();
    vec![
        format!(
            "sync --find-links .tatolab/first-party-imports \
             --upgrade-package tatolab-compositor==0.68.51 \
             --no-install-package tatolab-compositor in {project_resolved}"
        ),
        format!(
            "pip install --find-links .tatolab/first-party-imports --python {} \
             .tatolab/first-party-imports/tatolab_compositor-0.68.51-py3-none-any.whl \
             in {project_resolved}",
            project.interpreter().display()
        ),
    ]
}

#[test]
fn a_projects_pyproject_is_left_to_the_byte_by_each_runtime_that_opens_it() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    let pyproject_path = project.project_directory.join("pyproject.toml");
    let as_written = "[project]\nname = \"p\"  # the show\n\
                      dependencies = [ \"tatolab-sdk>=0.68\", \"tatolab-compositor\" ]\n";
    std::fs::write(&pyproject_path, as_written).unwrap();
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");
    let compositor_of_a_newer_runtime =
        compositor.with_file_name("tatolab_compositor-0.73.228-py3-none-any.whl");
    std::fs::write(&compositor_of_a_newer_runtime, "a wheel").unwrap();

    for carried in [compositor, compositor_of_a_newer_runtime] {
        project
            .make_the_venv_with_the_first_party_modules(&[carried])
            .expect("the venv is made");
        assert_eq!(
            std::fs::read_to_string(&pyproject_path).unwrap(),
            as_written
        );
    }
}

#[test]
fn what_an_earlier_runtime_declared_is_taken_out_of_the_pyproject() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    std::fs::write(
        project.project_directory.join("pyproject.toml"),
        "[project]\nname = \"p\"\ndependencies = [\"numpy>=2.1\", \"tatolab-compositor\"]\n\n\
         [tool.uv]\nfind-links = [\".tatolab/carried-wheels\"]\n\n\
         [tool.uv.sources]\ntatolab-compositor = { path = \
         \".tatolab/first-party-imports/tatolab_compositor-0.68.41-py3-none-any.whl\" }\n",
    )
    .unwrap();
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");

    project
        .make_the_venv_with_the_first_party_modules(&[compositor])
        .expect("the venv is made");

    let pyproject = the_projects_pyproject(&project);
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["numpy>=2.1"]).unwrap()
    );
    assert!(pyproject.get("tool").is_none(), "{pyproject}");
    assert_eq!(
        project.uv_runs(),
        the_uv_runs_installing_tatolab_compositor_in(&project)
    );
}

#[test]
fn a_first_party_module_the_project_gives_a_source_of_its_own_is_left_to_its_sync() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    std::fs::write(
        project.project_directory.join("pyproject.toml"),
        "[project]\nname = \"p\"\ndependencies = [\"tatolab-compositor\"]\n\n\
         [tool.uv.sources]\ntatolab_compositor = { path = \"../checkout/tatolab-compositor\" }\n",
    )
    .unwrap();
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");

    project
        .make_the_venv_with_the_first_party_modules(&[compositor])
        .expect("the venv is made");

    assert_eq!(
        project.uv_runs(),
        [format!(
            "sync --find-links .tatolab/first-party-imports in {}",
            project.the_project_directory_resolved()
        )]
    );
}

#[test]
fn a_carried_package_that_does_not_install_fails_the_sync_and_leaves_no_stamp() {
    let project = ProjectAndAStubUv::whose_uv_runs(
        "[ \"$1\" = pip ] && { echo 'the wheel is not valid' >&2; exit 1; }\nexit 0",
    );
    project.given_a_venv_interpreter_running("exit 0");
    project.given_the_venv_synced_with_what_the_project_holds_now();
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");

    let failed_because =
        the_reason_it_failed(project.make_the_venv_with_the_first_party_modules(&[compositor]));

    assert!(
        failed_because.contains("`uv pip install` failed")
            && failed_because.contains("the wheel is not valid"),
        "{failed_because}"
    );
    assert!(
        !project
            .venv()
            .join(PROJECT_VENV_SYNC_STAMP_FILE_NAME)
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn a_link_to_another_runtimes_module_is_relinked_and_a_module_the_runtime_dropped_is_taken_out() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");
    let dropped = a_first_party_module_beside(&project, "tatolab-dropped");
    project
        .make_the_venv_with_the_first_party_modules(&[dropped.clone(), compositor.clone()])
        .expect("the venv is made");
    let compositor_link = project
        .project_directory
        .join(".tatolab/first-party-imports/tatolab_compositor-0.68.51-py3-none-any.whl");
    std::fs::remove_file(&compositor_link).unwrap();
    std::os::unix::fs::symlink(
        "/an/older/runtime/imports/tatolab_compositor-0.68.51-py3-none-any.whl",
        &compositor_link,
    )
    .unwrap();

    project
        .make_the_venv_with_the_first_party_modules(std::slice::from_ref(&compositor))
        .expect("the venv is synced again");

    assert_eq!(std::fs::read_link(&compositor_link).unwrap(), compositor);
    assert!(
        !project
            .project_directory
            .join(".tatolab/first-party-imports/tatolab_dropped-0.68.51-py3-none-any.whl")
            .exists()
    );
    assert_eq!(
        project.uv_runs()[2..],
        the_uv_runs_installing_tatolab_compositor_in(&project)
    );
}

/// Give the project an import at `imports_path` whose `pyproject.toml` names each wheel file
/// of `named_wheels` as a source through its own first-party module links.
fn an_import_naming_first_party_modules(
    project: &ProjectAndAStubUv,
    imports_path: &str,
    named_wheels: &[(&str, &str)],
) -> (PathBuf, String) {
    let import_folder = project.project_directory.join(imports_path);
    create_directory_and_its_missing_parents_at_the_process_umask(&import_folder).unwrap();
    let mut import_pyproject = String::from("[project]\nname = \"lib\"\n\n[tool.uv.sources]\n");
    for (distribution_name, wheel_file_name) in named_wheels {
        import_pyproject.push_str(&format!(
            "{distribution_name} = {{ path = \".tatolab/first-party-imports/{wheel_file_name}\" }}\n"
        ));
    }
    std::fs::write(import_folder.join("pyproject.toml"), &import_pyproject).unwrap();
    (import_folder, import_pyproject)
}

#[cfg(unix)]
#[test]
fn each_first_party_module_an_import_names_is_linked_in_the_import_and_its_files_are_untouched() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    let loaded_project = a_first_party_module_beside(&project, "tatolab-sdk");
    let (import_folder, import_pyproject) = an_import_naming_first_party_modules(
        &project,
        "imports/lib",
        &[
            ("tatolab-sdk", "tatolab_sdk-0.68.50-py3-none-any.whl"),
            (
                "tatolab-not-carried",
                "tatolab_not_carried-0.68.50-py3-none-any.whl",
            ),
        ],
    );
    let (nested_import_folder, _) = an_import_naming_first_party_modules(
        &project,
        "imports/lib/imports/base",
        &[("tatolab_sdk", "tatolab_sdk-0.68.51-py3-none-any.whl")],
    );
    let stale_link = import_folder.join(".tatolab/first-party-imports/tatolab_gone.whl");
    create_directory_and_its_missing_parents_at_the_process_umask(stale_link.parent().unwrap())
        .unwrap();
    std::os::unix::fs::symlink("/an/older/runtime/tatolab_gone.whl", &stale_link).unwrap();

    project
        .make_the_venv_with_the_first_party_modules(std::slice::from_ref(&loaded_project))
        .expect("the venv is made");

    assert_eq!(
        std::fs::read_link(
            import_folder.join(".tatolab/first-party-imports/tatolab_sdk-0.68.50-py3-none-any.whl")
        )
        .unwrap(),
        loaded_project,
        "uv finds the wheel at the path the import names, relative to the import"
    );
    assert_eq!(
        std::fs::read_link(
            nested_import_folder
                .join(".tatolab/first-party-imports/tatolab_sdk-0.68.51-py3-none-any.whl")
        )
        .unwrap(),
        loaded_project
    );
    assert!(
        std::fs::symlink_metadata(
            import_folder
                .join(".tatolab/first-party-imports/tatolab_not_carried-0.68.50-py3-none-any.whl")
        )
        .is_err()
    );
    assert!(std::fs::symlink_metadata(&stale_link).is_err());
    assert_eq!(
        std::fs::read_to_string(import_folder.join("pyproject.toml")).unwrap(),
        import_pyproject
    );
}

#[cfg(unix)]
#[test]
fn a_lock_links_each_first_party_module_an_import_names_before_uv_locks() {
    let project = ProjectAndAStubUv::whose_uv_runs("exit 0");
    let loaded_project = a_first_party_module_beside(&project, "tatolab-sdk");
    let (import_folder, _) = an_import_naming_first_party_modules(
        &project,
        "imports/lib",
        &[("tatolab-sdk", "tatolab_sdk-0.68.51-py3-none-any.whl")],
    );

    lock_the_projects_python_requirements_with_the_runtime_unit_uv(
        &project.project_directory,
        &project.stub_uv,
        &first_party_modules_only(std::slice::from_ref(&loaded_project)),
    )
    .unwrap();

    assert_eq!(
        std::fs::read_link(
            import_folder.join(".tatolab/first-party-imports/tatolab_sdk-0.68.51-py3-none-any.whl")
        )
        .unwrap(),
        loaded_project
    );
}

#[test]
fn a_runtime_carrying_no_first_party_module_leaves_the_pyproject_as_it_is() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);

    project.make_the_venv().expect("the venv is made");

    assert_eq!(
        std::fs::read_to_string(project.project_directory.join("pyproject.toml")).unwrap(),
        "[project]\nname = \"p\"\n"
    );
    assert!(!project.project_directory.join(".tatolab").exists());
}

#[test]
fn the_core_nodes_project_is_linked_as_an_import_and_what_it_requires_is_installed() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    let project_file = TatolabProjectFile::of_a_new_project("show");
    std::fs::write(
        project.project_directory.join("tatolab-project.json"),
        project_file.canonical_bytes().unwrap(),
    )
    .unwrap();
    let core_nodes_project_directory = project
        .project_directory
        .parent()
        .unwrap()
        .join("core-projects/tatolab-core-nodes");
    create_directory_and_its_missing_parents_at_the_process_umask(&core_nodes_project_directory)
        .unwrap();
    std::fs::write(
        core_nodes_project_directory.join("tatolab-project.json"),
        TatolabProjectFile::of_a_new_project("Core Nodes")
            .canonical_bytes()
            .unwrap(),
    )
    .unwrap();
    std::fs::write(
        core_nodes_project_directory.join("pyproject.toml"),
        "[project]\nname = \"tatolab-core-nodes\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    for _each_load in 0..2 {
        make_the_projects_venv_current_with_the_runtime_unit_uv(
            &project.project_directory,
            Some(&project.stub_uv),
            &PackagesTheRuntimeUnitCarries {
                core_nodes_project_directory: Some(core_nodes_project_directory.clone()),
                ..PackagesTheRuntimeUnitCarries::default()
            },
            &|| false,
            None,
        )
        .expect("the venv is current");
    }

    assert_eq!(
        std::fs::read_link(project.project_directory.join("imports/core-nodes")).unwrap(),
        core_nodes_project_directory
    );
    let project_resolved = project.the_project_directory_resolved();
    assert_eq!(
        project.uv_runs(),
        [
            format!("sync in {project_resolved}"),
            format!(
                "pip install --python {} -r imports/core-nodes/pyproject.toml \
                 in {project_resolved}",
                project.interpreter().display()
            ),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(project.project_directory.join("pyproject.toml")).unwrap(),
        "[project]\nname = \"p\"\n"
    );
    assert_eq!(
        TatolabProjectFile::read_from_project_directory(&project.project_directory).unwrap(),
        project_file,
        "the project file never records the core project"
    );
}

#[test]
fn a_running_venv_is_synced_again_once_a_first_party_module_changes() {
    let project = ProjectAndAStubUv::whose_uv_runs("exit 0");
    project.given_a_venv_interpreter_running("exit 0");
    project.given_the_venv_synced_with_what_the_project_holds_now();
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");

    project
        .make_the_venv_with_the_first_party_modules(&[compositor])
        .expect("the venv is synced again");

    assert_eq!(
        project.uv_runs(),
        the_uv_runs_installing_tatolab_compositor_in(&project)
    );
}

#[test]
fn a_running_venv_a_command_outside_the_runtime_took_a_first_party_module_out_of_is_synced_again() {
    let project = ProjectAndAStubUv::whose_uv_runs("exit 0");
    project.given_a_venv_interpreter_running("exit 0");
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");
    let site_packages = project.venv().join(SITE_PACKAGES_IN_A_VENV);
    create_directory_and_its_missing_parents_at_the_process_umask(
        site_packages.join("tatolab_compositor-0.68.41.dist-info"),
    )
    .unwrap();
    link_each_first_party_module_into_the_project(
        &project.project_directory,
        std::slice::from_ref(&compositor),
    )
    .unwrap();
    std::fs::write(
        project.venv().join(PROJECT_VENV_SYNC_STAMP_FILE_NAME),
        the_venv_sync_stamp_of(
            &project.project_directory,
            &first_party_modules_only(std::slice::from_ref(&compositor)),
        )
        .unwrap(),
    )
    .unwrap();

    project
        .make_the_venv_with_the_first_party_modules(std::slice::from_ref(&compositor))
        .expect("the venv is current");
    assert!(project.uv_runs().is_empty(), "{:?}", project.uv_runs());

    std::fs::remove_dir(site_packages.join("tatolab_compositor-0.68.41.dist-info")).unwrap();
    project
        .make_the_venv_with_the_first_party_modules(&[compositor])
        .expect("the venv is synced again");
    assert_eq!(
        project.uv_runs(),
        the_uv_runs_installing_tatolab_compositor_in(&project)
    );
}

#[test]
fn the_first_party_modules_are_each_wheel_in_name_order() {
    let modules = a_temporary_directory_at_owner_only_mode().unwrap();
    for file_name in [
        "tatolab_compositor-0.68.51-py3-none-any.whl",
        "tatolab_h264-0.68.51-cp312-abi3-manylinux_2_28_x86_64.whl",
        "README.md",
    ] {
        std::fs::write(modules.path().join(file_name), "").unwrap();
    }
    create_directory_at_the_process_umask(modules.path().join("tatolab-camera")).unwrap();

    assert_eq!(
        every_first_party_module_wheel_in(modules.path()),
        [
            modules
                .path()
                .join("tatolab_compositor-0.68.51-py3-none-any.whl"),
            modules
                .path()
                .join("tatolab_h264-0.68.51-cp312-abi3-manylinux_2_28_x86_64.whl")
        ]
    );
    assert!(every_first_party_module_wheel_in(&modules.path().join("missing")).is_empty());
}

#[test]
fn a_wheel_names_its_distribution_and_its_dist_info_prefix() {
    let module_wheel =
        Path::new("/imports/tatolab_h264-0.68.51-cp312-abi3-manylinux_2_28_x86_64.whl");
    assert_eq!(
        the_distribution_name_of_the_module_wheel(module_wheel).as_deref(),
        Some("tatolab-h264")
    );
    assert_eq!(
        the_dist_info_prefix_of_the_module_wheel(module_wheel).as_deref(),
        Some("tatolab_h264-")
    );
}

#[test]
fn a_running_venv_is_synced_again_once_a_first_party_wheel_is_rebuilt() {
    let project = ProjectAndAStubUv::whose_uv_runs("exit 0");
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");
    let stamp_before = the_venv_sync_stamp_of(
        &project.project_directory,
        &first_party_modules_only(std::slice::from_ref(&compositor)),
    );
    std::fs::write(&compositor, "a rebuilt wheel of another size").unwrap();
    assert_ne!(
        the_venv_sync_stamp_of(
            &project.project_directory,
            &first_party_modules_only(std::slice::from_ref(&compositor))
        ),
        stamp_before
    );
}

/// A runtime unit's carried wheels folder and Python mirror beside the project.
fn carried_packages_beside(project: &ProjectAndAStubUv) -> PackagesTheRuntimeUnitCarries {
    let unit_lib = project.project_directory.parent().unwrap().join("unit-lib");
    let carried_wheels_directory = unit_lib.join("carried-wheels");
    let carried_python_downloads_directory = unit_lib.join("python-downloads");
    create_directory_and_its_missing_parents_at_the_process_umask(&carried_wheels_directory)
        .unwrap();
    std::fs::write(
        carried_wheels_directory.join("numpy-2.5.4-cp312-cp312-manylinux_2_28_x86_64.whl"),
        "a wheel",
    )
    .unwrap();
    create_directory_and_its_missing_parents_at_the_process_umask(
        carried_python_downloads_directory.join("20261013"),
    )
    .unwrap();
    std::fs::write(
        carried_python_downloads_metadata_file_in(&carried_python_downloads_directory),
        "{}",
    )
    .unwrap();
    PackagesTheRuntimeUnitCarries {
        first_party_module_wheels: Vec::new(),
        carried_wheels_directory: Some(carried_wheels_directory),
        carried_python_downloads_directory: Some(carried_python_downloads_directory),
        core_nodes_project_directory: None,
        pytorch_build_for_the_machines_gpu: None,
    }
}

/// A stub uv body that finds no Python, installs one, and runs `sync_body` for a sync.
fn a_uv_finding_no_python_and_syncing_with(sync_body: &str) -> String {
    format!(
        "case \"$1 $2\" in\n\
         'python find') exit 2 ;;\n\
         'python install') echo \"mirror=$UV_PYTHON_INSTALL_MIRROR downloads=$UV_PYTHON_DOWNLOADS_JSON_URL registry=$UV_PYTHON_INSTALL_REGISTRY\" >> \"$(dirname \"$0\")/uv-environment\"; exit 0 ;;\n\
         esac\n{sync_body}"
    )
}

#[test]
fn a_unit_carrying_wheels_and_python_installs_its_python_then_syncs_offline_from_its_link() {
    let project = ProjectAndAStubUv::whose_uv_runs(&a_uv_finding_no_python_and_syncing_with(
        MAKES_A_VENV_WHOSE_INTERPRETER_RUNS,
    ));
    let carried = carried_packages_beside(&project);

    make_the_projects_venv_current_with_the_runtime_unit_uv(
        &project.project_directory,
        Some(&project.stub_uv),
        &carried,
        &|| false,
        None,
    )
    .expect("the venv is made");

    let project_resolved = project.the_project_directory_resolved();
    assert_eq!(
        project.uv_runs(),
        [
            format!("python find in {project_resolved}"),
            format!("python install --no-bin in {project_resolved}"),
            format!("sync --offline --find-links .tatolab/carried-wheels in {project_resolved}"),
        ]
    );
    assert_eq!(
        std::fs::read_to_string(project.stub_uv.parent().unwrap().join("uv-environment"))
            .unwrap()
            .trim(),
        format!(
            "mirror=file://{} downloads={} registry=0",
            carried
                .carried_python_downloads_directory
                .as_ref()
                .unwrap()
                .display(),
            carried_python_downloads_metadata_file_in(
                carried.carried_python_downloads_directory.as_ref().unwrap()
            )
            .display()
        ),
        "uv reads the carried Python's sha256 from the unit's metadata, not its own list"
    );
    assert_eq!(
        std::fs::read_link(project.project_directory.join(".tatolab/carried-wheels")).unwrap(),
        *carried.carried_wheels_directory.as_ref().unwrap()
    );
}

#[test]
fn a_python_the_machine_has_is_used_and_none_is_installed() {
    let project = ProjectAndAStubUv::whose_uv_runs(&format!(
        "[ \"$1 $2\" = 'python find' ] && exit 0\n{MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}"
    ));
    let carried = carried_packages_beside(&project);

    make_the_projects_venv_current_with_the_runtime_unit_uv(
        &project.project_directory,
        Some(&project.stub_uv),
        &carried,
        &|| false,
        None,
    )
    .expect("the venv is made");

    let project_resolved = project.the_project_directory_resolved();
    assert_eq!(
        project.uv_runs(),
        [
            format!("python find in {project_resolved}"),
            format!("sync --offline --find-links .tatolab/carried-wheels in {project_resolved}"),
        ]
    );
}

#[test]
fn a_failed_offline_sync_is_followed_by_one_that_reaches_the_projects_indexes() {
    let project = ProjectAndAStubUv::whose_uv_runs(&a_uv_finding_no_python_and_syncing_with(
        &format!(
            "[ \"$2\" = '--offline' ] && {{ echo 'robot-arm was not found in the cache' >&2; exit 1; }}\n\
             {MAKES_A_VENV_WHOSE_INTERPRETER_RUNS}"
        ),
    ));
    let carried = carried_packages_beside(&project);

    make_the_projects_venv_current_with_the_runtime_unit_uv(
        &project.project_directory,
        Some(&project.stub_uv),
        &carried,
        &|| false,
        None,
    )
    .expect("the venv is made from the indexes");

    let project_resolved = project.the_project_directory_resolved();
    assert_eq!(
        project.uv_runs()[2..],
        [
            format!("sync --offline --find-links .tatolab/carried-wheels in {project_resolved}"),
            format!("sync --find-links .tatolab/carried-wheels in {project_resolved}"),
        ]
    );
    assert!(project.interpreter().is_file());
}

#[test]
fn a_sync_that_fails_offline_and_from_the_indexes_is_refused_in_the_second_ones_words() {
    let project = ProjectAndAStubUv::whose_uv_runs(&a_uv_finding_no_python_and_syncing_with(
        "[ \"$2\" = '--offline' ] && { echo 'not in the cache' >&2; exit 1; }\n\
         echo 'robot-arm was not found in the package registry' >&2\nexit 1",
    ));
    let carried = carried_packages_beside(&project);

    let failed_because =
        the_reason_it_failed(make_the_projects_venv_current_with_the_runtime_unit_uv(
            &project.project_directory,
            Some(&project.stub_uv),
            &carried,
            &|| false,
            None,
        ));

    assert!(
        failed_because.contains("`uv sync` failed"),
        "{failed_because}"
    );
    assert!(
        failed_because.contains("robot-arm was not found in the package registry"),
        "{failed_because}"
    );
    assert!(
        !failed_because.contains("not in the cache"),
        "{failed_because}"
    );
    assert!(!project.venv().exists(), "the half-made venv is removed");
}

#[test]
fn a_running_venv_is_synced_again_once_the_carried_wheels_change() {
    let project = ProjectAndAStubUv::whose_uv_runs(MAKES_A_VENV_WHOSE_INTERPRETER_RUNS);
    let carried = carried_packages_beside(&project);
    let stamp_before = the_venv_sync_stamp_of(&project.project_directory, &carried).unwrap();

    std::fs::write(
        carried
            .carried_wheels_directory
            .as_ref()
            .unwrap()
            .join("pillow-13.0.0-cp312-cp312-manylinux_2_28_x86_64.whl"),
        "a wheel",
    )
    .unwrap();

    assert_ne!(
        the_venv_sync_stamp_of(&project.project_directory, &carried).unwrap(),
        stamp_before
    );
}

#[test]
fn a_unit_that_stops_carrying_wheels_takes_the_link_out() {
    let project = ProjectAndAStubUv::whose_uv_runs(&a_uv_finding_no_python_and_syncing_with(
        MAKES_A_VENV_WHOSE_INTERPRETER_RUNS,
    ));
    let carried = carried_packages_beside(&project);
    make_the_projects_venv_current_with_the_runtime_unit_uv(
        &project.project_directory,
        Some(&project.stub_uv),
        &carried,
        &|| false,
        None,
    )
    .expect("the venv is made");

    project
        .make_the_venv()
        .expect("the venv is synced again with nothing carried");

    assert!(
        project
            .project_directory
            .join(".tatolab/carried-wheels")
            .symlink_metadata()
            .is_err()
    );
}

#[test]
fn a_lock_with_carried_wheels_runs_offline_first_then_from_the_indexes() {
    let project = ProjectAndAStubUv::whose_uv_runs(
        "[ \"$2\" = '--offline' ] && { echo 'not in the cache' >&2; exit 1; }\nexit 0",
    );
    let carried = carried_packages_beside(&project);

    lock_the_projects_python_requirements_with_the_runtime_unit_uv(
        &project.project_directory,
        &project.stub_uv,
        &carried,
    )
    .unwrap();

    let project_resolved = project.the_project_directory_resolved();
    assert_eq!(
        project.uv_runs(),
        [
            format!("lock --offline --find-links .tatolab/carried-wheels in {project_resolved}"),
            format!("lock --find-links .tatolab/carried-wheels in {project_resolved}"),
        ]
    );
}

#[test]
fn a_lock_runs_uv_lock_in_the_project() {
    let project = ProjectAndAStubUv::whose_uv_runs("exit 0");
    lock_the_projects_python_requirements_with_the_runtime_unit_uv(
        &project.project_directory,
        &project.stub_uv,
        &PackagesTheRuntimeUnitCarries::default(),
    )
    .unwrap();
    assert_eq!(
        project.uv_runs(),
        vec![format!(
            "lock in {}",
            project.the_project_directory_resolved()
        )]
    );
}

#[test]
fn a_lock_links_each_first_party_module_before_uv_locks() {
    let project = ProjectAndAStubUv::whose_uv_runs("exit 0");
    let compositor = a_first_party_module_beside(&project, "tatolab-compositor");

    lock_the_projects_python_requirements_with_the_runtime_unit_uv(
        &project.project_directory,
        &project.stub_uv,
        &first_party_modules_only(&[compositor]),
    )
    .unwrap();

    assert!(
        project
            .project_directory
            .join(".tatolab/first-party-imports/tatolab_compositor-0.68.51-py3-none-any.whl")
            .is_file()
    );
    assert_eq!(
        project.uv_runs(),
        [format!(
            "lock --find-links .tatolab/first-party-imports \
             --upgrade-package tatolab-compositor==0.68.51 in {}",
            project.the_project_directory_resolved()
        )]
    );
}

#[test]
fn a_lock_uv_cannot_resolve_is_refused_in_uvs_own_words() {
    let project = ProjectAndAStubUv::whose_uv_runs(
        "echo 'No solution found when resolving dependencies' >&2\nexit 1",
    );
    let refusal = lock_the_projects_python_requirements_with_the_runtime_unit_uv(
        &project.project_directory,
        &project.stub_uv,
        &PackagesTheRuntimeUnitCarries::default(),
    )
    .unwrap_err();
    assert!(refusal.contains("`uv lock` failed"), "{refusal}");
    assert!(
        refusal.contains("No solution found when resolving dependencies"),
        "{refusal}"
    );
}

#[test]
fn a_project_another_runtime_opened_is_linked_to_the_wheels_this_one_carries() {
    let scratch = crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let project = scratch.path().join("project");
    let wheels_of_a_runtime_since_removed = scratch.path().join("another-runtime");
    let wheels_this_runtime_carries = scratch.path().join("this-runtime");
    for directory in [
        &project,
        &wheels_of_a_runtime_since_removed,
        &wheels_this_runtime_carries,
    ] {
        create_directory_and_its_missing_parents_at_the_process_umask(directory).unwrap();
    }
    std::fs::write(project.join("pyproject.toml"), "[project]\nname = \"p\"\n").unwrap();
    link_the_carried_wheels_into_the_project(&project, Some(&wheels_of_a_runtime_since_removed))
        .expect("the other runtime links its wheels");
    std::fs::remove_dir(&wheels_of_a_runtime_since_removed).unwrap();

    link_the_carried_wheels_into_the_project(&project, Some(&wheels_this_runtime_carries))
        .expect("this runtime replaces the link");

    assert_eq!(
        std::fs::read_link(project.join(".tatolab/carried-wheels")).unwrap(),
        wheels_this_runtime_carries
    );
}
