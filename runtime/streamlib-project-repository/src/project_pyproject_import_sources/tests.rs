// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

fn an_import_named(project_directory: &Path, folder: &str, name: &str) -> ProjectImport {
    let import_folder = project_directory.join("imports").join(folder);
    create_directory_and_its_missing_parents_at_the_process_umask(&import_folder).unwrap();
    std::fs::write(
        import_folder.join(PYPROJECT_FILE_NAME),
        format!("[project]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
    )
    .unwrap();
    ProjectImport {
        project: uuid::Uuid::new_v4(),
        folder: folder.to_owned(),
        source: "/elsewhere".to_owned(),
        version: "0".repeat(64),
        copied_files: BTreeMap::new(),
    }
}

const SCAFFOLDED_PYPROJECT: &str = "[project]\nname = \"cell\"\nversion = \"0.1.0\"\n\
    dependencies = [\"tatolab-sdk>=0.68\", \"numpy>=2.1\"]\n\n\
    [[tool.uv.index]]\nname = \"tatolab\"\nurl = \"https://get.tatolab.com/simple/\"\n";

#[test]
fn an_import_becomes_a_requirement_and_a_path_source_that_never_builds_it() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "Robot_Arm");

    let written = pyproject_with_each_import_as_a_uv_path_source(
        SCAFFOLDED_PYPROJECT,
        project.path(),
        &[arm],
    )
    .unwrap();

    let pyproject: toml::Value = toml::from_str(&written).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.68", "numpy>=2.1", "robot-arm"]).unwrap()
    );
    assert_eq!(
        pyproject["tool"]["uv"]["sources"]["robot-arm"],
        toml::from_str::<toml::Value>("path = \"imports/robot-arm\"\npackage = false").unwrap()
    );
    assert_eq!(
        pyproject["tool"]["uv"]["index"][0]["name"].as_str(),
        Some("tatolab")
    );
    assert!(written.contains("[tool.uv.sources]"), "{written}");
}

#[test]
fn a_removed_import_takes_its_requirement_and_source_out_and_leaves_the_rest() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "robot-arm");
    let with_the_arm = pyproject_with_each_import_as_a_uv_path_source(
        SCAFFOLDED_PYPROJECT,
        project.path(),
        &[arm],
    )
    .unwrap();

    let without =
        pyproject_with_each_import_as_a_uv_path_source(&with_the_arm, project.path(), &[]).unwrap();

    let pyproject: toml::Value = toml::from_str(&without).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.68", "numpy>=2.1"]).unwrap()
    );
    assert!(
        pyproject["tool"]["uv"].get("sources").is_none(),
        "{without}"
    );
    assert_eq!(
        pyproject["tool"]["uv"]["index"][0]["name"].as_str(),
        Some("tatolab")
    );
}

#[test]
fn an_import_holding_no_pyproject_is_no_requirement() {
    let project = tempfile::tempdir().unwrap();
    let import = ProjectImport {
        project: uuid::Uuid::new_v4(),
        folder: "media-only".to_owned(),
        source: "/elsewhere".to_owned(),
        version: "0".repeat(64),
        copied_files: BTreeMap::new(),
    };

    let written = pyproject_with_each_import_as_a_uv_path_source(
        SCAFFOLDED_PYPROJECT,
        project.path(),
        &[import],
    )
    .unwrap();

    assert_eq!(written, SCAFFOLDED_PYPROJECT);
}

#[test]
fn two_imports_declaring_one_distribution_are_refused() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "robot-arm");
    let other_arm = an_import_named(project.path(), "other-arm", "Robot_Arm");

    let refusal = pyproject_with_each_import_as_a_uv_path_source(
        SCAFFOLDED_PYPROJECT,
        project.path(),
        &[arm, other_arm],
    )
    .unwrap_err();

    assert!(
        matches!(
            refusal,
            ProjectRepositoryRefusal::ImportsDeclareOneDistribution { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn an_inline_sources_table_and_a_source_spelled_another_way_are_rewritten_once() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "robot-arm");
    let pyproject = "[project]\nname = \"cell\"\ndependencies = [\"Robot_Arm\"]\n\n\
        [tool.uv]\nsources = { Robot_Arm = { path = \"elsewhere\" }, torch = { index = \"pytorch\" } }\n";

    let written =
        pyproject_with_each_import_as_a_uv_path_source(pyproject, project.path(), &[arm]).unwrap();

    let pyproject: toml::Value = toml::from_str(&written).unwrap();
    let sources = pyproject["tool"]["uv"]["sources"].as_table().unwrap();
    assert_eq!(
        sources.keys().collect::<Vec<_>>(),
        ["robot-arm", "torch"],
        "{written}"
    );
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["Robot_Arm"]).unwrap()
    );
}

#[test]
fn a_requirement_already_naming_an_import_is_kept_as_written() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "robot-arm");
    let pyproject = "[project]\nname = \"cell\"\ndependencies = [\"robot-arm[vision]>=2\"]\n";

    let written =
        pyproject_with_each_import_as_a_uv_path_source(pyproject, project.path(), &[arm]).unwrap();

    let pyproject: toml::Value = toml::from_str(&written).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["robot-arm[vision]>=2"]).unwrap()
    );
}

#[test]
fn a_manifest_with_no_project_table_is_left_as_it_is() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "robot-arm");
    let pyproject = "[dependency-groups]\ndev = [\"pytest\"]\n";

    let written =
        pyproject_with_each_import_as_a_uv_path_source(pyproject, project.path(), &[arm]).unwrap();

    assert_eq!(written, pyproject);
}

/// The shipped camera examples' manifest, which builds `tatolab-camera` from the workspace.
const A_PROJECT_SOURCING_THE_CAMERA_FROM_THE_WORKSPACE: &str = "[project]\nname = \"camera-compute-kernel\"\n\
    version = \"0.1.0\"\ndependencies = [\"tatolab-sdk>=0.54.3\", \"tatolab-camera\"]\n\n\
    [tool.uv.sources]\ntatolab-camera = { path = \"../../packages/tatolab-camera\", editable = true }\n";

/// The Camera module as the Marketplace copies it into `imports/camera`: a project
/// requiring `tatolab-camera` from its own wheels, one per platform.
fn the_marketplace_camera_import(project_directory: &Path) -> ProjectImport {
    let camera = an_import_named(project_directory, "camera", "tatolab-camera-module-project");
    std::fs::write(
        project_directory.join("imports/camera").join(PYPROJECT_FILE_NAME),
        "[project]\nname = \"tatolab-camera-module-project\"\nversion = \"0.71.2\"\n\
         dependencies = [\"tatolab-camera==0.71.2; sys_platform == 'darwin' or sys_platform == 'linux'\"]\n\n\
         [tool.uv.sources]\ntatolab-camera = [\n\
           { path = \"wheels/tatolab_camera-0.71.2-cp312-abi3-macosx_26_0_arm64.whl\", marker = \"sys_platform == 'darwin'\" },\n\
           { path = \"wheels/tatolab_camera-0.71.2-cp312-abi3-manylinux_2_28_x86_64.whl\", marker = \"sys_platform == 'linux'\" },\n\
         ]\n",
    )
    .unwrap();
    camera
}

#[test]
fn an_import_bringing_a_distribution_from_its_folder_replaces_the_projects_own_source_for_it() {
    let project = tempfile::tempdir().unwrap();
    let camera = the_marketplace_camera_import(project.path());

    let written = pyproject_with_each_import_as_a_uv_path_source(
        A_PROJECT_SOURCING_THE_CAMERA_FROM_THE_WORKSPACE,
        project.path(),
        &[camera],
    )
    .unwrap();

    let pyproject: toml::Value = toml::from_str(&written).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.54.3", "tatolab-camera-module-project"]).unwrap()
    );
    let sources = pyproject["tool"]["uv"]["sources"].as_table().unwrap();
    assert_eq!(
        sources.keys().collect::<Vec<_>>(),
        ["tatolab-camera-module-project"],
        "{written}"
    );
}

#[test]
fn a_removed_module_import_takes_the_distribution_it_brought_out_with_it() {
    let project = tempfile::tempdir().unwrap();
    let camera = the_marketplace_camera_import(project.path());
    let with_the_camera = pyproject_with_each_import_as_a_uv_path_source(
        A_PROJECT_SOURCING_THE_CAMERA_FROM_THE_WORKSPACE,
        project.path(),
        &[camera],
    )
    .unwrap();

    let without =
        pyproject_with_each_import_as_a_uv_path_source(&with_the_camera, project.path(), &[])
            .unwrap();

    let pyproject: toml::Value = toml::from_str(&without).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.54.3"]).unwrap()
    );
    assert!(pyproject.get("tool").is_none(), "{without}");
}

#[test]
fn an_import_whose_first_party_links_name_the_projects_packages_leaves_the_projects_floor() {
    let project = tempfile::tempdir().unwrap();
    let lib = an_import_named(project.path(), "lib", "lib");
    std::fs::write(
        project.path().join("imports/lib").join(PYPROJECT_FILE_NAME),
        "[project]\nname = \"lib\"\nversion = \"0.1.0\"\n\
         dependencies = [\"tatolab-sdk\", \"tatolab-camera\"]\n\n\
         [tool.uv.sources]\n\
         tatolab-sdk = { path = \".tatolab/first-party-imports/tatolab_sdk-0.71.2-py3-none-any.whl\" }\n\
         tatolab-camera = { path = \"imports/camera/wheels/tatolab_camera-0.71.2-cp312-abi3-macosx_26_0_arm64.whl\" }\n",
    )
    .unwrap();

    let once = pyproject_with_each_import_as_a_uv_path_source(
        A_PROJECT_SOURCING_THE_CAMERA_FROM_THE_WORKSPACE,
        project.path(),
        std::slice::from_ref(&lib),
    )
    .unwrap();
    let twice =
        pyproject_with_each_import_as_a_uv_path_source(&once, project.path(), &[lib]).unwrap();

    let pyproject: toml::Value = toml::from_str(&once).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.54.3", "tatolab-camera", "lib"]).unwrap()
    );
    assert_eq!(
        pyproject["tool"]["uv"]["sources"]["tatolab-camera"]["path"].as_str(),
        Some("../../packages/tatolab-camera")
    );
    assert_eq!(twice, once);
}

#[test]
fn an_import_sourcing_a_distribution_outside_its_folder_leaves_the_projects_source() {
    let project = tempfile::tempdir().unwrap();
    let arm = an_import_named(project.path(), "robot-arm", "robot-arm");
    std::fs::write(
        project
            .path()
            .join("imports/robot-arm")
            .join(PYPROJECT_FILE_NAME),
        "[project]\nname = \"robot-arm\"\nversion = \"0.1.0\"\n\
         dependencies = [\"tatolab-camera\"]\n\n\
         [tool.uv.sources]\ntatolab-camera = { path = \"../../packages/tatolab-camera\" }\n",
    )
    .unwrap();

    let written = pyproject_with_each_import_as_a_uv_path_source(
        A_PROJECT_SOURCING_THE_CAMERA_FROM_THE_WORKSPACE,
        project.path(),
        &[arm],
    )
    .unwrap();

    let pyproject: toml::Value = toml::from_str(&written).unwrap();
    assert_eq!(
        pyproject["tool"]["uv"]["sources"]["tatolab-camera"]["path"].as_str(),
        Some("../../packages/tatolab-camera")
    );
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.54.3", "tatolab-camera", "robot-arm"]).unwrap()
    );
}

/// A project's manifest as a runtime before this one rewrote it on opening it.
const A_PYPROJECT_AN_EARLIER_RUNTIME_DECLARED_ITS_PACKAGES_IN: &str = "[project]\nname = \"cell\"\n\
    dependencies = [\"tatolab-sdk>=0.68\", \"numpy>=2.1\", \"tatolab-compositor\", \"tatolab-core-nodes\", \"robot-arm\"]\n\n\
    [tool.uv]\nfind-links = [\".tatolab/carried-wheels\"]\n\n\
    [[tool.uv.index]]\nname = \"tatolab\"\nurl = \"https://get.tatolab.com/simple/\"\n\n\
    [tool.uv.sources]\n\
    tatolab-sdk = { path = \".tatolab/first-party-imports/tatolab_sdk-0.73.228-py3-none-any.whl\" }\n\
    tatolab-compositor = { path = \".tatolab/first-party-imports/tatolab_compositor-0.73.228-py3-none-any.whl\" }\n\
    tatolab-core-nodes = { path = \"imports/core-nodes\", package = false }\n\
    robot-arm = { path = \"imports/robot-arm\", package = false }\n";

#[test]
fn what_an_earlier_runtime_declared_is_taken_out_and_what_the_project_declared_is_left() {
    let without = pyproject_without_what_an_earlier_runtime_declared(
        A_PYPROJECT_AN_EARLIER_RUNTIME_DECLARED_ITS_PACKAGES_IN,
        Path::new("/cell"),
    )
    .unwrap();

    let pyproject: toml::Value = toml::from_str(&without).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.68", "numpy>=2.1", "robot-arm"]).unwrap()
    );
    let uv = &pyproject["tool"]["uv"];
    assert!(uv.get("find-links").is_none(), "{without}");
    assert_eq!(uv["index"][0]["name"].as_str(), Some("tatolab"));
    assert_eq!(
        uv["sources"].as_table().unwrap().keys().collect::<Vec<_>>(),
        ["robot-arm"]
    );
    assert_eq!(
        pyproject_without_what_an_earlier_runtime_declared(&without, Path::new("/cell")).unwrap(),
        without
    );
}

#[test]
fn a_projects_own_find_links_and_source_for_a_first_party_module_are_left() {
    let pyproject = "[project]\nname = \"suite\"\ndependencies = [\"tatolab-compositor\"]\n\n\
        [tool.uv]\nfind-links = [\"../wheels\", \".tatolab/carried-wheels\"]\n\n\
        [tool.uv.sources]\ntatolab-compositor = { path = \"../../packages/tatolab-compositor\" }\n";

    let without =
        pyproject_without_what_an_earlier_runtime_declared(pyproject, Path::new("/suite")).unwrap();

    let pyproject: toml::Value = toml::from_str(&without).unwrap();
    assert_eq!(
        pyproject["tool"]["uv"]["find-links"],
        toml::Value::try_from(["../wheels"]).unwrap()
    );
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-compositor"]).unwrap()
    );
    assert_eq!(
        distributions_a_pyproject_sources(&without),
        ["tatolab-compositor"]
    );
}

#[test]
fn a_core_nodes_requirement_is_taken_out_unless_the_project_gives_it_a_source() {
    let without_a_source = "[project]\nname = \"pulse\"\n\
        dependencies = [\"numpy>=2.1\", \"tatolab-core-nodes\"]\n";
    assert_eq!(
        pyproject_without_what_an_earlier_runtime_declared(without_a_source, Path::new("/pulse"))
            .unwrap(),
        "[project]\nname = \"pulse\"\ndependencies = [\"numpy>=2.1\"]\n"
    );

    let from_a_checkout = format!(
        "{without_a_source}\n[tool.uv.sources]\n\
         tatolab-core-nodes = {{ path = \"../../packages/tatolab-core-nodes\", package = false }}\n"
    );
    assert_eq!(
        pyproject_without_what_an_earlier_runtime_declared(&from_a_checkout, Path::new("/pulse"))
            .unwrap(),
        from_a_checkout
    );
}

#[test]
fn a_manifest_no_runtime_declared_anything_in_is_left_to_the_byte() {
    for as_written in [SCAFFOLDED_PYPROJECT, "[tool.ruff]\nline-length=100", ""] {
        assert_eq!(
            pyproject_without_what_an_earlier_runtime_declared(as_written, Path::new("/cell"))
                .unwrap(),
            as_written
        );
    }
}

#[test]
fn the_first_party_module_links_a_pyproject_names_are_each_one_file_in_the_links_folder() {
    let named = first_party_module_links_a_pyproject_names(
        "[project]\nname = \"lib\"\n\n[tool.uv.sources]\n\
         tatolab-sdk = { path = \".tatolab/first-party-imports/tatolab_sdk-0.68.59-py3-none-any.whl\" }\n\
         tatolab-compositor = { path = \".tatolab/first-party-imports/tatolab-compositor/inner\" }\n\
         robot-arm = { path = \"imports/robot-arm\", package = false }\n",
        Path::new("/lib"),
    )
    .unwrap();

    assert_eq!(
        named,
        [FirstPartyModuleDeclaredByAProject {
            distribution_name: "tatolab-sdk".to_owned(),
            link_file_name: "tatolab_sdk-0.68.59-py3-none-any.whl".to_owned(),
        }]
    );
    assert!(
        first_party_module_links_a_pyproject_names(
            "[project]\nname = \"lib\"\n",
            Path::new("/lib")
        )
        .unwrap()
        .is_empty()
    );
    assert!(distribution_names_are_one("tatolab_sdk", "Tatolab-Sdk"));
}

#[test]
fn each_tatolab_module_required_from_an_index_is_found_but_the_sdk_and_sourced_ones() {
    let pyproject = "[project]\nname = \"lower-third\"\ndependencies = [\n  \"tatolab-sdk>=0.72\",\n  \"tatolab_Camera==0.72.13; sys_platform == 'linux'\",\n  \"tatolab-rive\",\n  \"tatolab-compositor\",\n  \"numpy\",\n  \"tatolab-rive>=0.70\",\n  \"tatolab-opus @ https://example.com/tatolab_opus-0.72.14-py3-none-any.whl\",\n]\n\n[tool.uv.sources]\ntatolab-compositor = { path = \".tatolab/first-party-imports/tatolab_compositor-0.72.14-py3-none-any.whl\" }\n";

    assert_eq!(
        module_requirements_an_index_serves(pyproject),
        vec!["tatolab-camera".to_owned(), "tatolab-rive".to_owned()]
    );
    assert!(module_requirements_an_index_serves("not = [toml").is_empty());
}
