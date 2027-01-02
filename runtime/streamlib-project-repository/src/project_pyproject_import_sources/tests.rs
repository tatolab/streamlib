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

fn requiring(pyproject: &str, distribution_names: &[&str]) -> String {
    pyproject_requiring_each_first_party_module(
        pyproject,
        Path::new("/project"),
        &distribution_names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

#[test]
fn a_first_party_module_becomes_a_requirement_naming_no_version() {
    let written = requiring(SCAFFOLDED_PYPROJECT, &["tatolab-sdk", "tatolab-compositor"]);

    let pyproject: toml::Value = toml::from_str(&written).unwrap();
    assert_eq!(
        pyproject["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.68", "numpy>=2.1", "tatolab-compositor"]).unwrap()
    );
    assert!(
        pyproject["tool"]["uv"].get("sources").is_none(),
        "{written}"
    );
    assert_eq!(
        requiring(&written, &["tatolab-sdk", "tatolab-compositor"]),
        written,
        "a project that requires it already is left as it is"
    );
}

#[test]
fn what_an_earlier_runtime_wrote_for_its_own_version_is_taken_out_once() {
    let pyproject = "[project]\nname = \"suite\"\n\
        dependencies = [\"tatolab-sdk>=0.68\", \"tatolab-compositor\", \"tatolab-dropped\"]\n\n\
        [tool.uv.sources]\n\
        tatolab-sdk = { path = \".tatolab/first-party-imports/tatolab_sdk-0.68.50-py3-none-any.whl\" }\n\
        tatolab-compositor = { path = \".tatolab/first-party-imports/tatolab_compositor-0.68.50-py3-none-any.whl\" }\n\
        tatolab-dropped = { path = \".tatolab/first-party-imports/tatolab_dropped-0.68.50-py3-none-any.whl\" }\n";

    let written = requiring(pyproject, &["tatolab-sdk", "tatolab-compositor"]);

    assert_eq!(
        written.parse::<toml::Table>().unwrap(),
        "[project]\nname = \"suite\"\n\
         dependencies = [\"tatolab-sdk>=0.68\", \"tatolab-compositor\"]\n"
            .parse::<toml::Table>()
            .unwrap()
    );
    assert_eq!(
        requiring(&written, &["tatolab-sdk", "tatolab-compositor"]),
        written
    );
}

#[test]
fn a_source_the_project_holds_for_a_first_party_module_is_kept_as_written() {
    let pyproject = "[project]\nname = \"suite\"\ndependencies = [\"tatolab-compositor\"]\n\n\
        [tool.uv.sources]\ntatolab-compositor = { path = \"../../packages/tatolab-compositor\" }\n";

    assert_eq!(requiring(pyproject, &["tatolab-compositor"]), pyproject);
}

#[test]
fn a_folder_is_named_once_as_find_links_beside_the_projects_own() {
    let project = Path::new("/project");
    let with_a_find_links_of_its_own =
        format!("{SCAFFOLDED_PYPROJECT}\n[tool.uv]\nfind-links = [\"../wheels\"]\n");
    for (pyproject, find_links) in [
        (
            with_a_find_links_of_its_own.as_str(),
            vec!["../wheels", PROJECT_CARRIED_WHEELS_LINK],
        ),
        (SCAFFOLDED_PYPROJECT, vec![PROJECT_CARRIED_WHEELS_LINK]),
    ] {
        assert!(!a_pyproject_names_a_uv_find_links_folder(
            pyproject,
            PROJECT_CARRIED_WHEELS_LINK
        ));

        let named = pyproject_naming_a_uv_find_links_folder(
            pyproject,
            project,
            PROJECT_CARRIED_WHEELS_LINK,
        )
        .unwrap();

        let written: toml::Value = toml::from_str(&named).unwrap();
        assert_eq!(
            written["tool"]["uv"]["find-links"],
            toml::Value::try_from(find_links).unwrap()
        );
        assert_eq!(
            written["tool"]["uv"]["index"][0]["name"].as_str(),
            Some("tatolab")
        );
        assert!(a_pyproject_names_a_uv_find_links_folder(
            &named,
            PROJECT_CARRIED_WHEELS_LINK
        ));
        assert_eq!(
            pyproject_naming_a_uv_find_links_folder(&named, project, PROJECT_CARRIED_WHEELS_LINK)
                .unwrap(),
            named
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
        [FirstPartyModuleLinkAPyprojectNames {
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
fn each_tatolab_module_required_from_an_index_is_found_but_the_carried_and_sourced_ones() {
    let pyproject = "[project]\nname = \"lower-third\"\ndependencies = [\n  \"tatolab-sdk>=0.72\",\n  \"tatolab_Camera==0.72.13; sys_platform == 'linux'\",\n  \"tatolab-rive\",\n  \"tatolab-compositor\",\n  \"numpy\",\n  \"tatolab-rive>=0.70\",\n  \"tatolab-testpattern\",\n  \"tatolab-opus @ https://example.com/tatolab_opus-0.72.14-py3-none-any.whl\",\n]\n\n[tool.uv.sources]\ntatolab-compositor = { path = \".tatolab/first-party-imports/tatolab_compositor-0.72.14-py3-none-any.whl\" }\n";

    assert_eq!(
        module_requirements_an_index_serves(pyproject),
        vec!["tatolab-camera".to_owned(), "tatolab-rive".to_owned()]
    );
    assert!(module_requirements_an_index_serves("not = [toml").is_empty());
}

/// A load declares the first-party modules and then the imports, each writing the file it changes,
/// and `tatolab dev` loads the project again whenever the file is written.
#[test]
fn a_manifest_already_holding_the_modules_and_the_imports_is_left_as_it_is_by_each() {
    let project = tempfile::tempdir().unwrap();
    let imports = [an_import_named(
        project.path(),
        "tatolab-core-nodes",
        "tatolab-core-nodes",
    )];
    let with_the_modules =
        |pyproject: &str| requiring(pyproject, &["tatolab-audio", "tatolab-moq"]);
    let with_the_imports = |pyproject: &str| {
        pyproject_with_each_import_as_a_uv_path_source(pyproject, project.path(), &imports).unwrap()
    };

    let first_load = with_the_imports(&with_the_modules(SCAFFOLDED_PYPROJECT));

    assert_eq!(with_the_modules(&first_load), first_load);
    assert_eq!(with_the_imports(&first_load), first_load);
}
