// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! An import's Python requirements and lock, and the core nodes copy and link
//! an import never carries as its own.

use super::*;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

#[test]
fn an_import_is_a_uv_path_source_of_the_project_through_undo_and_redo() {
    let mut imports = CellImportingArm::new();
    std::fs::write(
        imports.arm.directory().join("pyproject.toml"),
        "[project]\nname = \"robot-arm\"\nversion = \"0.1.0\"\ndependencies = [\"numpy>=2.1\"]\n",
    )
    .unwrap();
    let cell_pyproject = imports.cell.directory().join("pyproject.toml");
    std::fs::write(
        &cell_pyproject,
        "[project]\nname = \"cell\"\nversion = \"0.1.0\"\ndependencies = [\"tatolab-sdk>=0.68\"]\n",
    )
    .unwrap();
    let the_cell_pyproject = || -> toml::Value {
        toml::from_str(&std::fs::read_to_string(&cell_pyproject).unwrap()).unwrap()
    };

    imports.import_the_arm();
    let imported = the_cell_pyproject();
    assert_eq!(
        imported["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.68", "robot-arm"]).unwrap()
    );
    assert_eq!(
        imported["tool"]["uv"]["sources"]["robot-arm"]["path"].as_str(),
        Some("imports/robot-arm")
    );
    assert_eq!(
        imported["tool"]["uv"]["sources"]["robot-arm"]["package"].as_bool(),
        Some(false)
    );

    imports.cell.undo();
    let undone = the_cell_pyproject();
    assert_eq!(
        undone["project"]["dependencies"],
        toml::Value::try_from(["tatolab-sdk>=0.68"]).unwrap()
    );
    assert!(undone.get("tool").is_none(), "{undone}");

    imports.cell.redo();
    assert_eq!(the_cell_pyproject(), imported);
}

/// The cell and the arm, each with a `pyproject.toml`, the cell with a `uv.lock`.
fn cell_and_arm_with_python_requirements() -> CellImportingArm {
    let imports = CellImportingArm::new();
    std::fs::write(
        imports.arm.directory().join("pyproject.toml"),
        "[project]\nname = \"robot-arm\"\nversion = \"0.1.0\"\ndependencies = [\"numpy<1\"]\n",
    )
    .unwrap();
    std::fs::write(
        imports.cell.directory().join("pyproject.toml"),
        "[project]\nname = \"cell\"\nversion = \"0.1.0\"\ndependencies = [\"numpy>=2.1\"]\n",
    )
    .unwrap();
    std::fs::write(
        imports.cell.directory().join("uv.lock"),
        "the lock before\n",
    )
    .unwrap();
    imports
}

#[test]
fn an_import_whose_requirements_cannot_be_resolved_is_refused_in_the_resolvers_words() {
    let mut imports = cell_and_arm_with_python_requirements();
    let cell_directory = imports.cell.directory();
    let pyproject_before = std::fs::read_to_string(cell_directory.join("pyproject.toml")).unwrap();
    let commits_before = imports
        .cell
        .repository
        .applied_transactions_newest_first(8)
        .unwrap();
    imports
        .cell
        .repository
        .lock_the_python_requirements_with(Arc::new(|project_directory: &Path| {
            std::fs::write(project_directory.join("uv.lock"), "half written\n").unwrap();
            Err("No solution found when resolving dependencies: numpy>=2.1 and numpy<1".to_owned())
        }));
    let source = imports.arm.directory().display().to_string();

    let refusal = imports
        .cell
        .repository
        .add_dependency(&a_person(), None, &source, None)
        .unwrap_err();

    assert!(
        matches!(
            &refusal,
            ProjectRepositoryRefusal::ImportRequirementsUnresolvable { resolver_refusal }
                if resolver_refusal.contains("numpy>=2.1 and numpy<1")
        ),
        "{refusal}"
    );
    assert_eq!(
        std::fs::read_to_string(cell_directory.join("pyproject.toml")).unwrap(),
        pyproject_before
    );
    assert_eq!(
        std::fs::read_to_string(cell_directory.join("uv.lock")).unwrap(),
        "the lock before\n"
    );
    assert!(!cell_directory.join("imports/robot-arm").exists());
    assert!(
        imports
            .cell
            .repository
            .project_file()
            .dependencies
            .is_empty()
    );
    assert_eq!(
        imports
            .cell
            .repository
            .applied_transactions_newest_first(8)
            .unwrap(),
        commits_before
    );
}

/// The cell's import updated to an arm holding a second node, refused by a resolver that first
/// runs `while_the_new_folder_stands` on the import's folder.
fn a_refused_update_of_the_arm(
    while_the_new_folder_stands: impl Fn(&Path) + Send + Sync + 'static,
) -> (CellImportingArm, Value) {
    let mut imports = cell_and_arm_with_python_requirements();
    imports.import_the_arm();
    let arm = imports.arm.project();
    let import_folder = imports.cell.directory().join("imports/robot-arm");
    let comp_before: Value =
        serde_json::from_slice(&std::fs::read(import_folder.join("comps/main.comp.json")).unwrap())
            .unwrap();
    let recorded_before = imports.cell.repository.import(arm).unwrap();
    imports.arm.add_a_node("tint", "nodes.arm:Tint", json!({}));
    std::fs::write(
        imports.arm.directory().join("pyproject.toml"),
        "[project]\nname = \"renamed-arm\"\nversion = \"0.2.0\"\ndependencies = [\"numpy<1\"]\n",
    )
    .unwrap();
    let new_folder = import_folder.clone();
    imports
        .cell
        .repository
        .lock_the_python_requirements_with(Arc::new(move |_: &Path| {
            while_the_new_folder_stands(&new_folder);
            Err("No solution found".to_owned())
        }));

    imports
        .cell
        .repository
        .update_dependency(&a_person(), None, arm, None, true)
        .unwrap_err();
    assert_eq!(
        imports.cell.repository.import(arm).unwrap(),
        recorded_before
    );
    (imports, comp_before)
}

#[test]
fn a_refused_update_puts_the_import_it_replaced_back() {
    let (imports, comp_before) = a_refused_update_of_the_arm(|new_folder| {
        let new_comp = std::fs::read_to_string(new_folder.join("comps/main.comp.json")).unwrap();
        assert!(new_comp.contains("tint"), "{new_comp}");
    });
    let cell = imports.cell.directory();
    let comp_after: Value = serde_json::from_slice(
        &std::fs::read(cell.join("imports/robot-arm/comps/main.comp.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(comp_after, comp_before);
    assert!(cell.join("imports/robot-arm/grade.cube").is_file());
    let left_in_staging: Vec<_> = std::fs::read_dir(cell.join(".tatolab/staged-imports"))
        .unwrap()
        .collect();
    assert!(left_in_staging.is_empty(), "{left_in_staging:?}");
}

#[cfg(windows)]
#[test]
fn a_refused_update_whose_new_folder_a_program_holds_leaves_one_folder_whole() {
    use std::os::windows::fs::OpenOptionsExt as _;

    const SHARED_FOR_READING_ALONE: u32 = 1;
    let held = Arc::new(std::sync::Mutex::new(None));
    let holder = Arc::clone(&held);
    let (imports, _) = a_refused_update_of_the_arm(move |new_folder| {
        *holder.lock().unwrap() = Some(
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(SHARED_FOR_READING_ALONE)
                .open(new_folder.join("grade.cube"))
                .unwrap(),
        );
    });
    let import_folder = imports.cell.directory().join("imports/robot-arm");
    for file in ["tatolab-project.json", "comps/main.comp.json", "grade.cube"] {
        assert!(import_folder.join(file).is_file(), "{file}");
    }
}

#[test]
fn the_lock_an_import_writes_is_committed_with_the_import() {
    let mut imports = cell_and_arm_with_python_requirements();
    imports
        .cell
        .repository
        .lock_the_python_requirements_with(Arc::new(|project_directory: &Path| {
            std::fs::write(project_directory.join("uv.lock"), "locked with robot-arm\n").unwrap();
            Ok(())
        }));

    imports.import_the_arm();

    let files_at_head = imports.cell.repository.history().files_at_head().unwrap();
    assert_eq!(
        files_at_head.get("uv.lock").map(Vec::as_slice),
        Some(b"locked with robot-arm\n".as_slice())
    );
    assert!(
        String::from_utf8_lossy(&files_at_head["pyproject.toml"]).contains("imports/robot-arm")
    );
}

#[test]
fn a_project_the_runtime_opens_is_handed_its_lock() {
    let imports = cell_and_arm_with_python_requirements();
    let open = ProjectRepositoriesOpenInThisRuntime::locking_python_requirements_with(Arc::new(
        |_: &Path| Err("No solution found".to_owned()),
    ));
    let cell = open
        .the_project_repository_at(&imports.cell.directory())
        .unwrap();
    let source = imports.arm.directory().display().to_string();

    let refusal = cell
        .lock()
        .add_dependency(&a_person(), None, &source, None)
        .unwrap_err();

    assert!(
        matches!(
            refusal,
            ProjectRepositoryRefusal::ImportRequirementsUnresolvable { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_copy_of_core_nodes_inside_the_source_is_never_copied_from_a_folder_or_a_zip() {
    for from_a_zip in [false, true] {
        let mut imports = CellImportingArm::new();
        let core_nodes_in_the_arm = imports.arm.directory().join("imports/core-nodes");
        create_directory_and_its_missing_parents_at_the_process_umask(
            core_nodes_in_the_arm.join("core_nodes"),
        )
        .unwrap();
        std::fs::write(core_nodes_in_the_arm.join("pyproject.toml"), b"[project]\n").unwrap();
        std::fs::write(core_nodes_in_the_arm.join("core_nodes/color.py"), b"").unwrap();
        let source = if from_a_zip {
            let archive = imports.root.path().join("robot-arm.zip");
            zip_the_folder(&imports.arm.directory(), &archive, None);
            archive
        } else {
            imports.arm.directory()
        };

        imports
            .cell
            .repository
            .add_dependency(&a_person(), None, &source.display().to_string(), None)
            .unwrap()
            .into_applied_transaction();

        let import_folder = imports.cell.directory().join("imports/robot-arm");
        assert!(import_folder.join("comps/main.comp.json").is_file());
        assert!(
            !import_folder.join("imports").exists(),
            "from_a_zip: {from_a_zip}"
        );
        let import = imports
            .cell
            .repository
            .import(imports.arm.project())
            .unwrap();
        assert!(
            import
                .copied_files
                .keys()
                .all(|path| !path.starts_with("imports/")),
            "from_a_zip: {from_a_zip}"
        );
    }
}

#[test]
fn the_link_to_core_nodes_the_runtime_makes_in_an_import_is_no_edit_of_it() {
    let mut imports = CellImportingArm::new();
    imports.import_the_arm();
    let core_nodes_the_runtime_carries = imports.root.path().join("unit/core-nodes");
    create_directory_and_its_missing_parents_at_the_process_umask(&core_nodes_the_runtime_carries)
        .unwrap();
    std::fs::write(
        core_nodes_the_runtime_carries.join("tatolab-project.json"),
        std::fs::read(imports.arm.directory().join("tatolab-project.json")).unwrap(),
    )
    .unwrap();
    let core_nodes_project = Uuid::new_v4();
    let mut core_nodes_project_file: Value = serde_json::from_slice(
        &std::fs::read(core_nodes_the_runtime_carries.join("tatolab-project.json")).unwrap(),
    )
    .unwrap();
    core_nodes_project_file["project"] = json!(core_nodes_project);
    std::fs::write(
        core_nodes_the_runtime_carries.join("tatolab-project.json"),
        core_nodes_project_file.to_string(),
    )
    .unwrap();

    streamlib_project_repository::link_the_core_project_into_each_import_of(
        &imports.cell.directory(),
        &core_nodes_the_runtime_carries,
    )
    .unwrap();

    let import_folder = imports.cell.directory().join("imports/robot-arm");
    assert_eq!(
        std::fs::read_link(import_folder.join("imports/core-nodes")).unwrap(),
        core_nodes_the_runtime_carries
    );
    let import = imports
        .cell
        .repository
        .import(imports.arm.project())
        .unwrap();
    assert!(
        imports
            .cell
            .repository
            .files_edited_in_the_import(&import)
            .unwrap()
            .is_empty()
    );
}

/// The Scene module's Finished scene, imported as its archive carries it and placed as one node:
/// Scene Render from the module's wheel, and the nodes after it from the Core Nodes the runtime
/// links into every project.
#[test]
fn the_scene_modules_finished_scene_is_placed_as_one_node_beside_the_runtimes_core_nodes() {
    let packages = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages");
    let root = tempfile::tempdir().unwrap();
    let archive = root.path().join("scene");
    create_directory_and_its_missing_parents_at_the_process_umask(archive.join("comps")).unwrap();
    for carried in ["tatolab-project.json", "comps/finished_scene.comp.json"] {
        std::fs::copy(
            packages.join("tatolab-scene").join(carried),
            archive.join(carried),
        )
        .unwrap();
    }
    let read =
        |path: PathBuf| -> Value { serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap() };
    let scene_project = read(archive.join("tatolab-project.json"))["project"].clone();
    let finished_scene = read(archive.join("comps/finished_scene.comp.json"));
    let mut show = ProjectWithOneComp::created_in(root.path(), "show");
    show.repository
        .add_dependency(&a_person(), None, &archive.display().to_string(), None)
        .unwrap()
        .into_applied_transaction();
    let core_nodes = packages.join("tatolab-core-nodes").canonicalize().unwrap();
    streamlib_project_repository::link_the_core_project_into(&show.directory(), &core_nodes)
        .unwrap();
    streamlib_project_repository::link_the_core_project_into_each_import_of(
        &show.directory(),
        &core_nodes,
    )
    .unwrap();

    show.add_a_node(
        "finished_scene",
        COMP_NODE_TYPE,
        json!({ "comp": { "asset": finished_scene["asset"], "from": scene_project } }),
    );

    let placed = graph_document_as_its_project_reads_it(
        &show.directory(),
        &show.main_document(),
        &streamlib_project_repository::CompDocumentsAnEditStaged::default(),
    )
    .unwrap();
    let node_types: Vec<&str> = placed["nodes"][0]["fragment"]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["type"].as_str().unwrap())
        .filter(|node_type| !node_type.starts_with("tatolab.sdk:"))
        .collect();
    assert_eq!(
        node_types,
        [
            "tatolab.scene.scene_render:SceneRender",
            "imports/core-nodes/core_nodes.bloom:Bloom",
            "imports/core-nodes/core_nodes.output_transform:OutputTransform",
            "imports/core-nodes/core_nodes.color_grade:ColorGrade",
            "imports/core-nodes/core_nodes.filters:FilmFinish",
        ]
    );
}
