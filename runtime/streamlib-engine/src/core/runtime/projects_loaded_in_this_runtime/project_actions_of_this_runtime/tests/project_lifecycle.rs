// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

/// A project directory holding only a venv, so a create writes every scaffold file.
fn a_directory_holding_only_a_venv() -> ProjectWithGraphDocuments {
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();
    std::fs::remove_file(project.path().join("pyproject.toml")).unwrap();
    std::fs::remove_file(project.path().join(PROJECT_FILE_NAME)).unwrap();
    project
}

#[test]
#[serial]
fn a_create_project_writes_the_scaffold_commits_it_and_loads_its_comp_under_the_folders_name() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let first_commits = Arc::new(Mutex::new(Vec::new()));
    let first_commits_made = Arc::clone(&first_commits);
    runner
        .set_created_project_first_commit(Arc::new(move |project_directory: &Path| {
            first_commits_made
                .lock()
                .push(project_directory.to_path_buf());
            Ok(())
        }))
        .unwrap();
    let project = a_directory_holding_only_a_venv();
    let project_directory = resolve_every_link_in(project.path()).unwrap();
    let folder_name = project_directory
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let queued = runner
        .create_project(CreateProjectRequest {
            project_directory: Some(project.path().to_path_buf()),
            sample: None,
        })
        .expect("a create of a project is queued");

    assert_eq!(queued.project_directory, project_directory);
    let folder_cast = crate::core::graph::cast_exposed_name_to_url_safe(&folder_name).unwrap();
    assert!(
        queued
            .project_id
            .starts_with(&format!("{folder_cast}-project-")),
        "{}",
        queued.project_id
    );
    let done = the_project_action_once_finished(&runner, &queued.action_id);
    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(done.kind, ProjectLifecycleActionKind::Open);
    assert_eq!(
        done.comps
            .iter()
            .map(|loaded_project| (
                loaded_project.project_id.clone(),
                loaded_project.display_name.clone()
            ))
            .collect::<Vec<_>>(),
        [(queued.project_id.clone(), folder_name.clone())]
    );
    for scaffolded_file in [
        PROJECT_FILE_NAME,
        "comps/main.comp.json",
        "pyproject.toml",
        ".python-version",
        ".gitignore",
    ] {
        assert!(
            project_directory.join(scaffolded_file).is_file(),
            "{scaffolded_file}"
        );
    }
    assert!(!project_directory.join("project.py").exists());
    let project_file = TatolabProjectFile::read_from_project_directory(&project_directory)
        .expect("the project file reads");
    assert_eq!(project_file.name, folder_name);
    let record = the_record_of(state_directory.path(), &queued.project_id);
    assert_eq!(
        the_display_name_of_the_comp_at(&record.location, &record.project_id),
        folder_name,
        "the scaffold's graph document shows its comp under the folder's name"
    );
    assert_eq!(record.location.project, project_file.project);
    assert!(
        !record.closed,
        "a created project is opened running: {record:?}"
    );
    assert_eq!(*first_commits.lock(), [project_directory]);
}

#[test]
#[serial]
fn a_create_over_a_scaffold_file_fails_its_action_with_nothing_written() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = a_directory_holding_only_a_venv();
    create_directory_and_its_missing_parents_at_the_process_umask(project.path().join("comps"))
        .unwrap();
    std::fs::write(
        project.path().join("comps/main.comp.json"),
        "# the user's own\n",
    )
    .unwrap();

    let queued = runner
        .create_project(CreateProjectRequest {
            project_directory: Some(project.path().to_path_buf()),
            sample: None,
        })
        .expect("a create over a scaffold file is queued, and its action fails");

    let failed = the_project_action_once_finished(&runner, &queued.action_id);
    assert_eq!(
        failed.state,
        ProjectLifecycleActionState::Failed,
        "{failed:?}"
    );
    assert!(
        failed
            .failed_because
            .as_deref()
            .is_some_and(|why| why.contains("already has comps/main.comp.json")),
        "{failed:?}"
    );
    assert!(!project.path().join("pyproject.toml").exists());
    assert!(!project.path().join(PROJECT_FILE_NAME).exists());
    assert_eq!(
        std::fs::read_to_string(project.path().join("comps/main.comp.json")).unwrap(),
        "# the user's own\n"
    );
    assert!(runner.list_open_projects().is_empty());
}

#[test]
#[serial]
fn a_create_in_a_relative_directory_is_refused_with_nothing_created() {
    let runner = a_runner_recording_its_projects_in(None);
    let refusal = runner
        .create_project(CreateProjectRequest {
            project_directory: Some(PathBuf::from("a-relative-project")),
            sample: None,
        })
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("must be an absolute path"), "{refusal}");
    assert!(!Path::new("a-relative-project").exists());
}

/// The comp asset UUID of the sample `lens` a test runtime unit carries.
const SAMPLE_MAIN_COMP_ASSET_FOR_TEST: &str = "0eaf9ee2-0f73-4154-a3f6-a99c261b850d";

/// A runner whose runtime unit, in the returned folder, carries the samples `lens` and
/// `chord` beside its lend, each a project whose `comps/main.comp.json` holds one node.
fn a_runner_whose_unit_carries_two_samples(
    projects_directory: &Path,
) -> (Arc<Runner>, tempfile::TempDir) {
    ensure_test_mocks_registered();
    let runtime_unit_root = a_temporary_directory_at_owner_only_mode().unwrap();
    let lend_directory = runtime_unit_root.path().join("lib/tatolab/lend");
    create_directory_and_its_missing_parents_at_the_process_umask(&lend_directory).unwrap();
    let samples_directory = sample_projects_directory_beside_the_lend(&lend_directory).unwrap();
    for (sample_name, title) in [("lens", "Halftone lens"), ("chord", "A chord")] {
        let sample_folder = samples_directory.join(sample_name);
        create_directory_and_its_missing_parents_at_the_process_umask(sample_folder.join("comps"))
            .unwrap();
        create_directory_and_its_missing_parents_at_the_process_umask(sample_folder.join("nodes"))
            .unwrap();
        let mut project_file = TatolabProjectFile::of_a_new_project(title);
        project_file.description = Some(format!("{title}, as a sample."));
        std::fs::write(
            sample_folder.join(PROJECT_FILE_NAME),
            project_file.canonical_bytes().unwrap(),
        )
        .unwrap();
        let mut main_graph = the_graph_of_a_comp_named("main");
        main_graph["asset"] = serde_json::json!(SAMPLE_MAIN_COMP_ASSET_FOR_TEST);
        main_graph["nodes"][0]["id"] = serde_json::json!(Uuid::new_v4());
        std::fs::write(
            sample_folder.join("comps/main.comp.json"),
            serde_json::to_vec_pretty(&main_graph).unwrap(),
        )
        .unwrap();
        std::fs::write(
            sample_folder.join("pyproject.toml"),
            format!("[project]\nname = \"{sample_name}\"\n"),
        )
        .unwrap();
        std::fs::write(sample_folder.join("nodes/lens.py"), "LENS = 1\n").unwrap();
    }
    let runner = Runner::new().expect("the runner builds");
    runner
        .set_node_interpreter_lend_directory(lend_directory)
        .expect("the lend directory is handed over");
    runner
        .record_projects_in_the_state_directory(projects_directory)
        .expect("the runner records its projects there");
    (runner, runtime_unit_root)
}

#[test]
#[serial]
fn the_samples_the_runtime_unit_carries_are_listed_in_name_order() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (runner, _runtime_unit_root) =
        a_runner_whose_unit_carries_two_samples(state_directory.path());

    assert_eq!(
        runner.list_samples(),
        ListSamplesToolResult {
            samples: vec![
                ListSamplesToolResultSample {
                    name: "chord".to_owned(),
                    title: "A chord".to_owned(),
                    summary: "A chord, as a sample.".to_owned(),
                },
                ListSamplesToolResultSample {
                    name: "lens".to_owned(),
                    title: "Halftone lens".to_owned(),
                    summary: "Halftone lens, as a sample.".to_owned(),
                },
            ],
        }
    );
    assert!(
        a_runner_recording_its_projects_in(None)
            .list_samples()
            .samples
            .is_empty(),
        "a lend with no samples beside it lists none"
    );
}

#[test]
#[serial]
fn a_create_from_a_sample_copies_it_under_a_new_project_and_loads_its_main_comp() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (runner, runtime_unit_root) =
        a_runner_whose_unit_carries_two_samples(state_directory.path());
    let first_commits = Arc::new(Mutex::new(Vec::new()));
    let first_commits_made = Arc::clone(&first_commits);
    runner
        .set_created_project_first_commit(Arc::new(move |project_directory: &Path| {
            first_commits_made
                .lock()
                .push(project_directory.to_path_buf());
            Ok(())
        }))
        .unwrap();
    let project = a_directory_holding_only_a_venv();
    let project_directory = resolve_every_link_in(project.path()).unwrap();
    let folder_name = project_directory
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    let queued = runner
        .create_project(CreateProjectRequest {
            project_directory: Some(project.path().to_path_buf()),
            sample: Some("lens".to_owned()),
        })
        .expect("a create from a sample is queued");

    let done = the_project_action_once_finished(&runner, &queued.action_id);
    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(
        done.comps
            .iter()
            .map(|loaded_project| (
                loaded_project.project_id.clone(),
                loaded_project.display_name.clone()
            ))
            .collect::<Vec<_>>(),
        [(queued.project_id.clone(), folder_name.clone())]
    );
    assert_eq!(
        std::fs::read_to_string(project_directory.join("nodes/lens.py")).unwrap(),
        "LENS = 1\n"
    );
    assert_eq!(
        std::fs::read_to_string(project_directory.join("pyproject.toml")).unwrap(),
        "[project]\nname = \"lens\"\n",
        "a sample's pyproject.toml is copied as the sample writes it"
    );
    let project_file = TatolabProjectFile::read_from_project_directory(&project_directory)
        .expect("the project file reads");
    let sample_project_file = TatolabProjectFile::read_from_project_directory(
        &runtime_unit_root.path().join("lib/tatolab/samples/lens"),
    )
    .unwrap();
    assert_ne!(project_file.project, sample_project_file.project);
    assert_eq!(project_file.name, folder_name);
    assert_eq!(
        project_file.description.as_deref(),
        Some("Halftone lens, as a sample.")
    );
    let record = the_record_of(state_directory.path(), &queued.project_id);
    assert_eq!(record.location.project, project_file.project);
    assert_eq!(
        record.location.comp_asset, project_file.project,
        "the project runs as one unit, placing the sample's comps"
    );
    assert_eq!(
        the_display_name_of_the_comp_at(&record.location, &record.project_id),
        folder_name
    );
    assert_eq!(*first_commits.lock(), [project_directory]);
}

#[test]
#[serial]
fn a_create_from_a_sample_the_unit_does_not_carry_is_refused_naming_the_ones_it_does() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let (runner, _runtime_unit_root) =
        a_runner_whose_unit_carries_two_samples(state_directory.path());
    let project = a_directory_holding_only_a_venv();

    let refusal = runner
        .create_project(CreateProjectRequest {
            project_directory: Some(project.path().to_path_buf()),
            sample: Some("cube".to_owned()),
        })
        .unwrap_err()
        .to_string();

    assert!(
        refusal.contains("the runtime unit carries no sample `cube`; it carries chord, lens"),
        "{refusal}"
    );
    assert!(!project.path().join(PROJECT_FILE_NAME).exists());
    assert!(runner.project_actions_under_way().is_empty());
}

#[test]
#[serial]
fn an_open_project_answers_its_action_at_once_and_the_action_walks_to_done_with_its_projects_running()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    project.hold_the_projects(&["camera", "preview"], &[]);
    let (stub_uv, gate) = a_uv_making_the_venv_once_released(&project);
    stub_uv.handed_to(&runner);
    let project_directory = resolve_every_link_in(project.path()).unwrap();

    let queued = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .expect("an open of a project is queued");

    assert_eq!(queued.project_directory, project_directory);
    let making_the_venv = the_project_action_once(&runner, &queued.action_id, |action| {
        action.step == Some(ProjectLifecycleActionStep::MakingTheVenv)
    });
    assert_eq!(
        making_the_venv.state,
        ProjectLifecycleActionState::InProgress
    );
    assert_eq!(making_the_venv.kind, ProjectLifecycleActionKind::Open);
    let mut projects_preparing: Vec<OpenProjectListing> = runner
        .list_open_projects()
        .into_iter()
        .filter(|listing| listing.state == OpenProjectListingState::Preparing)
        .collect();
    projects_preparing.sort_by(|first, second| first.project_id.cmp(&second.project_id));
    let expected_preparing = vec![project.project_id_of("camera")];
    assert_eq!(
        projects_preparing
            .iter()
            .map(|listing| listing.project_id.clone())
            .collect::<Vec<_>>(),
        expected_preparing,
        "the project is listed preparing while the venv is made"
    );
    for listing in &projects_preparing {
        assert_eq!(
            listing.project_action_under_way,
            Some(ProjectActionWorkingOnAComp {
                action_id: queued.action_id.clone(),
                step: Some(ProjectLifecycleActionStep::MakingTheVenv),
            })
        );
    }

    std::fs::write(&gate, "").unwrap();
    let done = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    assert_eq!(done.step, None);
    assert_eq!(
        done.comps
            .iter()
            .map(|loaded_project| (loaded_project.project_id.clone(), loaded_project.state))
            .collect::<Vec<_>>(),
        [(
            project.project_id_of("camera"),
            Some(OpenProjectListingState::Running)
        )]
    );
    assert_eq!(
        the_comps_the_root_places(&runner, &project.project_id_of("camera")),
        ["camera", "preview"]
    );
    assert!(
        runner
            .list_open_projects()
            .iter()
            .all(|listing| listing.state == OpenProjectListingState::Running
                && listing.node_count.is_some()
                && listing.project_action_under_way.is_none()),
        "{:?}",
        runner.list_open_projects()
    );
    assert_eq!(stub_uv.runs().len(), 1, "{:?}", stub_uv.runs());
    assert!(
        runner
            .every_loaded_project()
            .iter()
            .all(|held| !held.is_held_from_its_document() && held.runtime_context.lock().is_some()),
        "an open starts every project"
    );
    let record = the_record_of(state_directory.path(), &project.project_id_of("camera"));
    assert!(!record.closed && !record.is_failed(), "{record:?}");
}

#[test]
#[serial]
fn a_closed_project_unloads_its_projects_records_them_closed_and_a_fresh_runtime_leaves_them_unloaded()
 {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);

    let queued = runner
        .close_project(project.path())
        .expect("a close of an open project is queued");
    let closed = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(
        closed.state,
        ProjectLifecycleActionState::Done,
        "{closed:?}"
    );
    assert_eq!(closed.kind, ProjectLifecycleActionKind::Close);
    assert!(runner.ids_of_the_loaded_projects().is_empty());
    let record = the_record_of(state_directory.path(), &camera);
    assert!(record.closed, "{record:?}");
    assert!(record.pending_project_actions.is_empty(), "{record:?}");
    assert!(
        project.path().join(".venv").exists(),
        "a close erases nothing it synced"
    );
    assert_eq!(
        runner.list_open_projects()[0].state,
        OpenProjectListingState::Closed
    );
    let refusal = refusal_of(runner.close_project(project.path()));
    assert!(refusal.contains("is not open"), "{refusal}");

    let fresh_runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    assert!(
        fresh_runner
            .reload_every_recorded_project_not_closed_at_once()
            .is_empty()
    );
    assert!(fresh_runner.ids_of_the_loaded_projects().is_empty());
    assert_eq!(
        fresh_runner.list_open_projects()[0].state,
        OpenProjectListingState::Closed
    );
}

/// The graph of a comp named `comp_name` holding two nodes, `source` and `second`.
fn the_graph_of_a_comp_named_holding_a_second_node(comp_name: &str) -> serde_json::Value {
    let mut graph = the_graph_of_a_comp_named(comp_name);
    let source = graph["nodes"][0].clone();
    let mut second = source.clone();
    second["name"] = serde_json::json!("second");
    graph["nodes"] = serde_json::json!([source, second]);
    graph
}

#[test]
#[serial]
fn a_reload_with_the_node_code_unchanged_keeps_the_loaded_comp_and_reconciles_it_to_its_document() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let opened = runner.loaded_project_of_the_id(&camera).unwrap();
    assert_eq!(opened.node_count(), 1);

    project.write_the_graph_document(the_graph_of_a_comp_named_holding_a_second_node("camera"));
    let reloaded = the_project_reloaded(&runner, &project);

    let kept = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(
        Arc::ptr_eq(&opened, &kept),
        "the project is kept, not loaded again"
    );
    assert_eq!(kept.node_count(), 2, "the second node is reconciled in");
    assert!(!kept.is_held_from_its_document() && kept.runtime_context.lock().is_some());
    assert_eq!(
        reloaded
            .comps
            .iter()
            .map(|loaded_project| (loaded_project.project_id.as_str(), loaded_project.state))
            .collect::<Vec<_>>(),
        [(camera.as_str(), Some(OpenProjectListingState::Running))],
        "{reloaded:?}"
    );
}

#[test]
#[serial]
fn a_reload_after_an_edit_of_the_projects_node_code_loads_its_comps_again() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let opened = runner.loaded_project_of_the_id(&camera).unwrap();

    create_directory_and_its_missing_parents_at_the_process_umask(project.path().join("nodes"))
        .unwrap();
    std::fs::write(project.path().join("nodes/blur.py"), "class Blur: pass\n").unwrap();
    the_project_reloaded(&runner, &project);

    let loaded_again = runner.loaded_project_of_the_id(&camera).unwrap();
    assert!(
        !Arc::ptr_eq(&opened, &loaded_again),
        "the project is loaded again"
    );
    assert!(!loaded_again.is_held_from_its_document());
}

#[test]
#[serial]
fn a_reload_after_an_edit_of_a_file_of_shader_nodes_alone_keeps_the_loaded_comp() {
    const A_SHADER_NODE: &str = "@node.shader(\"\"\"float4 Tint(ImageInput image) { return image.pixel; }\"\"\")\n\
        def Tint(image: Texture) -> Texture: ...\n";
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let camera = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);
    let opened = runner.loaded_project_of_the_id(&camera).unwrap();
    let is_still_the_one_opened =
        || Arc::ptr_eq(&opened, &runner.loaded_project_of_the_id(&camera).unwrap());

    create_directory_and_its_missing_parents_at_the_process_umask(project.path().join("nodes"))
        .unwrap();
    let node_file = project.path().join("nodes/tint.py");
    for saved in [
        A_SHADER_NODE.to_string(),
        A_SHADER_NODE.replace("image.pixel", "image.pixel * 0.5"),
    ] {
        std::fs::write(&node_file, saved).unwrap();
        the_project_reloaded(&runner, &project);
        assert!(is_still_the_one_opened(), "the project is kept");
    }

    std::fs::write(&node_file, "class Tint: pass\n").unwrap();
    the_project_reloaded(&runner, &project);
    assert!(
        !is_still_the_one_opened(),
        "a node the file now runs in a process of its own takes a load"
    );
}

#[test]
#[serial]
fn a_reload_whose_comp_no_longer_loads_keeps_the_project_running_without_it() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    let project_id = project.project_id_of("camera");
    a_project_opened_on(&runner, &project);

    project.write_an_unloadable_graph_document("camera");
    the_project_reloaded(&runner, &project);

    assert!(
        runner
            .loaded_project_of_the_id_when_loaded(&project_id)
            .is_some()
    );
    assert!(the_comps_the_root_places(&runner, &project_id).is_empty());
    assert!(
        the_comps_the_project_leaves_out(&runner, &project_id)
            .iter()
            .any(|(comp, _)| comp == "camera")
    );
    assert!(!the_record_of(state_directory.path(), &project_id).is_failed());
}

#[test]
#[serial]
fn a_reload_of_a_project_never_opened_is_refused_naming_open_project() {
    let runner = a_runner_recording_its_projects_in(None);
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));

    let refusal =
        refusal_of(runner.reload_project(project_open_or_reload_request_of(project.path())));

    assert!(refusal.contains("`open_project`"), "{refusal}");
    assert!(runner.ids_of_the_loaded_projects().is_empty());
}

#[test]
#[serial]
fn an_open_project_of_a_folder_that_is_no_project_fails_its_action_saying_why() {
    let runner = a_runner_recording_its_projects_in(None);
    let no_project = a_temporary_directory_at_owner_only_mode().unwrap();

    for (project_directory, why) in [
        (no_project.path().join("missing"), "does not exist"),
        (
            no_project.path().to_path_buf(),
            "is not a project: it holds no tatolab-project.json",
        ),
    ] {
        let queued = runner
            .open_project(project_open_or_reload_request_of(&project_directory))
            .expect("an open refuses nothing at the call");
        let failed = the_project_action_once_finished(&runner, &queued.action_id);

        assert_eq!(
            failed.state,
            ProjectLifecycleActionState::Failed,
            "{failed:?}"
        );
        let failed_because = failed.failed_because.unwrap_or_default();
        assert!(failed_because.contains(why), "{failed_because}");
    }
    assert!(
        refusal_of(
            runner.open_project(project_open_or_reload_request_of(Path::new(
                "relative/desk"
            )))
        )
        .contains("`project_directory` must be an absolute path"),
    );
    assert!(runner.ids_of_the_loaded_projects().is_empty());
}

#[test]
#[serial]
fn a_queued_open_of_a_project_holding_no_graph_document_runs_it_placing_no_comp() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project = ProjectWithGraphDocuments::with_no_venv().given_a_venv();

    let queued = runner
        .open_project(project_open_or_reload_request_of(project.path()))
        .unwrap();
    let done = the_project_action_once_finished(&runner, &queued.action_id);

    assert_eq!(done.state, ProjectLifecycleActionState::Done, "{done:?}");
    let project_id = project.project_id_of("main");
    assert_eq!(
        done.comps
            .iter()
            .map(|loaded_project| loaded_project.project_id.as_str())
            .collect::<Vec<_>>(),
        [project_id.as_str()],
        "{done:?}"
    );
    assert!(the_comps_the_root_places(&runner, &project_id).is_empty());
}

#[test]
#[serial]
fn a_lifecycle_verb_on_a_project_in_another_state_is_refused_naming_the_verb_that_fits() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let never_opened = ProjectWithGraphDocuments::with_no_venv();
    let project = ProjectWithGraphDocuments::holding(the_graph_of_a_comp_named("camera"));
    a_recorded_project_loaded_without_its_start(
        &runner,
        state_directory.path(),
        &a_record_of(&project, "camera"),
    );

    for relative_refusal in [
        refusal_of(runner.open_project(project_open_or_reload_request_of(Path::new("relative")))),
        refusal_of(runner.reload_project(project_open_or_reload_request_of(Path::new("relative")))),
        refusal_of(runner.close_project(Path::new("relative"))),
    ] {
        assert!(relative_refusal.contains("absolute"), "{relative_refusal}");
    }
    let not_open_refusal =
        refusal_of(runner.reload_project(project_open_or_reload_request_of(never_opened.path())));
    assert!(
        not_open_refusal.contains("is not open") && not_open_refusal.contains("`open_project`"),
        "{not_open_refusal}"
    );
    let refusal = refusal_of(runner.close_project(never_opened.path()));
    assert!(refusal.contains("is not open"), "{refusal}");
    let refusal =
        refusal_of(runner.open_project(project_open_or_reload_request_of(project.path())));
    assert!(
        refusal.contains("already open") && refusal.contains("`reload_project`"),
        "{refusal}"
    );
}

const LEVEL_NODE_UUID: &str = "9e9e9e9e-9e9e-4e9e-8e9e-9e9e9e9e9e9e";

/// The graph of a comp `levels` holding one `GraphInput`, `level`, of `pin_type` saving
/// `value`.
fn the_graph_of_a_comp_holding_a_graph_input_saving(
    pin_type: serde_json::Value,
    value: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "project_id": "levels",
        "nodes": [{ "id": LEVEL_NODE_UUID, "name": "level", "type": "tatolab.sdk:GraphInput",
                    "input_values": { "port": "level", "pin_type": pin_type, "value": value } }],
        "links": [],
    })
}

/// A reload keeping a running comp whose document now gives its Graph Input another type and
/// a value of it hands the running Input the new type and value.
///
/// Mental-revert: leaving a kept node whose setting changed unhanded keeps the running Input
/// holding its Float.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn a_reload_retyping_a_running_graph_input_hands_it_the_new_type_and_value() {
    let state_directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = a_runner_recording_its_projects_in(Some(state_directory.path()));
    let project =
        ProjectWithGraphDocuments::holding(the_graph_of_a_comp_holding_a_graph_input_saving(
            serde_json::json!({ "type": "float" }),
            serde_json::json!(0.1),
        ));
    let levels = project.project_id_of("levels");
    runner
        .load_the_project_off_its_queue(project.run_request())
        .unwrap();
    let running = runner.loaded_project_of_the_id(&levels).unwrap();
    assert_eq!(running.status(), RuntimeStatus::Started);

    project.write_the_graph_document(the_graph_of_a_comp_holding_a_graph_input_saving(
        serde_json::json!({ "type": "string" }),
        serde_json::json!("x"),
    ));
    the_project_reloaded(&runner, &project);

    let reloaded = runner.loaded_project_of_the_id(&levels).unwrap();
    let level = reloaded
        .the_live_nodes()
        .into_iter()
        .find(|node| node.display_name == "levels-level")
        .expect("the project runs the comp's Input under the comp's name");
    assert_eq!(
        (
            level.input_values.get("pin_type"),
            level.input_values.get("value")
        ),
        (
            Some(&serde_json::json!({ "type": "string" })),
            Some(&serde_json::json!("x"))
        )
    );
}
