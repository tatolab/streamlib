// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Two projects sharing one engine: their devices, pools, surfaces, topics and logs.

use super::*;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

/// Unloading a project stops it and frees its name for the next load; the
/// other project stays loaded.
#[test]
#[serial]
fn an_unloaded_project_frees_its_name_and_leaves_the_other_loaded() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let unloaded = an_empty_project_loaded_into(&runner, project_directory.path(), "unloaded");
    let kept = an_empty_project_loaded_into(&runner, project_directory.path(), "kept");

    runner
        .unload_project("unloaded")
        .expect("the project unloads cleanly");

    assert_eq!(
        unloaded.how_this_project_ended(),
        Some(HowALoadedProjectEnded::Stopped)
    );
    assert_eq!(runner.ids_of_the_loaded_projects(), ["kept"]);
    assert!(!kept.has_ended());
    let reloaded = an_empty_project_loaded_into(&runner, project_directory.path(), "unloaded");
    assert!(!Arc::ptr_eq(&reloaded, &unloaded));
}

/// Counts the ticks of [`TickCountingInTheFirstProject`].
static TICKS_IN_THE_FIRST_PROJECT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Counts the ticks of [`TickCountingInTheSecondProject`].
static TICKS_IN_THE_SECOND_PROJECT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// What [`TickCountingInTheFirstProject`] logs on its first tick.
const TOKEN_OF_THE_FIRST_PROJECTS_NODE_THREAD: &str = "token-of-the-first-projects-node-thread";

/// What [`TickCountingInTheSecondProject`] logs on its first tick.
const TOKEN_OF_THE_SECOND_PROJECTS_NODE_THREAD: &str = "token-of-the-second-projects-node-thread";

/// A source that counts its own ticks, for the first project.
#[crate::node(execution = continuous(interval_ms = 5))]
pub(crate) fn tick_counting_in_the_first_project()
-> impl FnMut(&crate::core::context::RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        if TICKS_IN_THE_FIRST_PROJECT.fetch_add(1, Ordering::SeqCst) == 0 {
            tracing::info!("{TOKEN_OF_THE_FIRST_PROJECTS_NODE_THREAD}");
        }
        Ok(())
    }
}

/// A source that counts its own ticks, for the second project.
#[crate::node(execution = continuous(interval_ms = 5))]
pub(crate) fn tick_counting_in_the_second_project()
-> impl FnMut(&crate::core::context::RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        if TICKS_IN_THE_SECOND_PROJECT.fetch_add(1, Ordering::SeqCst) == 0 {
            tracing::info!("{TOKEN_OF_THE_SECOND_PROJECTS_NODE_THREAD}");
        }
        Ok(())
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn two_started_projects_share_one_vulkan_device_and_one_shutdown_leaves_the_other_processing() {
    use crate::core::nodes::{NODE_REGISTRY, NodeSpec};

    NODE_REGISTRY.register::<TickCountingInTheFirstProject::Node>();
    NODE_REGISTRY.register::<TickCountingInTheSecondProject::Node>();
    let project_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = Runner::new().expect("Runner::new");
    let load_named = |project_id: &str| {
        runner
            .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
                project_directory.path(),
                project_id,
            ))
            .expect("an empty project loads")
    };
    let first = load_named("first");
    let second = load_named("second");
    let project_log = first.jsonl_log_path().expect("first logs").to_path_buf();
    assert_eq!(second.jsonl_log_path(), Some(project_log.as_path()));
    first
        .add_node(NodeSpec::new(
            TickCountingInTheFirstProject::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("the first project's source is added");
    second
        .add_node(NodeSpec::new(
            TickCountingInTheSecondProject::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("the second project's source is added");
    first.start().expect("the first project starts");
    second.start().expect("the second project starts");
    for project in [&first, &second] {
        project
            .wait_until_every_node_is_running(Duration::from_secs(30))
            .expect("the project's source runs");
    }

    let device_of = |project: &LoadedProjectInThisRuntime| {
        Arc::clone(
            project
                .runtime_context_while_started()
                .expect("a started project has its runtime context")
                .gpu
                .device(),
        )
    };
    assert!(
        Arc::ptr_eq(&device_of(&first), &device_of(&second)),
        "two projects in one engine must hold one Vulkan device"
    );

    first.ask_for_this_projects_shutdown("the test shuts the first project down");
    runner
        .wait_until_the_project_ends(&first)
        .expect("the first project stops cleanly");
    assert_eq!(first.status(), RuntimeStatus::Stopped);

    let first_ticks_once_stopped = TICKS_IN_THE_FIRST_PROJECT.load(Ordering::SeqCst);
    let second_ticks_once_the_first_stopped = TICKS_IN_THE_SECOND_PROJECT.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        TICKS_IN_THE_FIRST_PROJECT.load(Ordering::SeqCst),
        first_ticks_once_stopped,
        "the stopped project's node kept running"
    );
    assert!(
        TICKS_IN_THE_SECOND_PROJECT.load(Ordering::SeqCst) > second_ticks_once_the_first_stopped,
        "the other project stopped processing when the first shut down"
    );
    assert_eq!(second.status(), RuntimeStatus::Started);
    assert_eq!(runner.ids_of_the_loaded_projects(), ["second"]);

    second
        .add_node(NodeSpec::new(
            TickCountingInTheSecondProject::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("a live add into the running project");
    second
        .wait_until_every_node_is_running(Duration::from_secs(30))
        .expect("the live add commits on the running project's own compiler");
    assert_eq!(
        second.to_json().unwrap()["nodes"].as_array().map(Vec::len),
        Some(2)
    );

    runner.shut_down().expect("the engine shuts down");
    assert!(second.has_ended());

    let project_records = every_record_of_the_project_log_at(&project_log);
    for (project_id, own_token, other_token) in [
        (
            "first",
            TOKEN_OF_THE_FIRST_PROJECTS_NODE_THREAD,
            TOKEN_OF_THE_SECOND_PROJECTS_NODE_THREAD,
        ),
        (
            "second",
            TOKEN_OF_THE_SECOND_PROJECTS_NODE_THREAD,
            TOKEN_OF_THE_FIRST_PROJECTS_NODE_THREAD,
        ),
    ] {
        let records: Vec<_> = project_records
            .iter()
            .filter(|record| record.project_id.as_deref() == Some(project_id))
            .collect();
        for record in &records {
            assert_ne!(
                record.message, other_token,
                "the records of `{project_id}` hold the other project's node record"
            );
        }
        assert!(
            records.iter().any(|record| record.message == own_token),
            "the records of `{project_id}` lack its node thread's record: {records:#?}"
        );
    }
}

/// Stopping a project frees the shared pool entries it last acquired and
/// let go of, retiring their frames; another project's entries stay.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn stopping_a_project_frees_the_shared_pool_entries_it_last_acquired_and_leaves_another_projects() {
    use crate::core::context::TexturePoolDescriptor;
    use crate::core::rhi::{PixelFormat, TextureFormat, TextureUsages};

    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let stopped = an_empty_project_loaded_into(&runner, project_directory.path(), "stopped");
    let still_running =
        an_empty_project_loaded_into(&runner, project_directory.path(), "still-running");
    stopped.start().expect("the project to stop starts");
    still_running.start().expect("the other project starts");
    let gpu_of = |project: &LoadedProjectInThisRuntime| {
        project
            .runtime_context_while_started()
            .expect("a started project has its runtime context")
            .gpu
            .clone()
    };
    let stopped_projects_gpu = gpu_of(&stopped);
    let still_running_projects_gpu = gpu_of(&still_running);
    let texture_shape_of_width = |width: u32| {
        TexturePoolDescriptor::new(width, 16, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST)
    };
    let let_go_frame_of = |gpu: &crate::core::context::GpuContext, width: u32| {
        gpu.acquire_pixel_buffer(width, 16, PixelFormat::Rgba32)
            .expect("a pixel buffer")
            .0
            .to_string()
    };

    drop(
        stopped_projects_gpu
            .acquire_texture(&texture_shape_of_width(16))
            .expect("the stopped project's texture"),
    );
    let stopped_projects_frame = let_go_frame_of(&stopped_projects_gpu, 16);
    drop(
        still_running_projects_gpu
            .acquire_texture(&texture_shape_of_width(32))
            .expect("the other project's texture"),
    );
    let still_running_projects_frame = let_go_frame_of(&still_running_projects_gpu, 32);

    stopped.stop().expect("the project stops");

    let texture_pool = still_running_projects_gpu.texture_pool();
    assert_eq!(
        texture_pool.slot_count_of_the_shape_of(&texture_shape_of_width(16)),
        0,
        "the stopped project's texture outlived its stop"
    );
    assert_eq!(
        texture_pool.slot_count_of_the_shape_of(&texture_shape_of_width(32)),
        1,
        "another project's texture went with the stop"
    );
    assert!(
        still_running_projects_gpu
            .resolve_pixel_buffer_by_surface_id(&stopped_projects_frame)
            .is_err(),
        "the stopped project's freed frame still resolves"
    );
    still_running_projects_gpu
        .resolve_pixel_buffer_by_surface_id(&still_running_projects_frame)
        .expect("another project's frame still resolves");

    runner.shut_down().expect("the engine shuts down");
}

/// Check in a memfd under `owner_key` over `connection`, as a surface
/// store registering under that owner does.
#[cfg(target_os = "linux")]
fn check_in_a_surface_under(connection: &std::os::unix::net::UnixStream, owner_key: &str) {
    let name = std::ffi::CString::new("a-surface-a-stream-registered").unwrap();
    let memfd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
    assert!(memfd >= 0, "memfd_create failed");
    let contents = b"pixels";
    let written = unsafe { libc::write(memfd, contents.as_ptr().cast(), contents.len()) };
    assert_eq!(written, contents.len() as isize);
    let (answer, _) = streamlib_surface_client::send_request_with_fds(
        connection,
        &serde_json::json!({
            "op": "check_in",
            "runtime_id": owner_key,
            "width": 16,
            "height": 16,
            "format": "bgra32",
            "resource_type": "pixel_buffer",
        }),
        &[memfd],
        0,
    )
    .expect("the check-in is answered");
    unsafe { libc::close(memfd) };
    assert!(
        answer.get("surface_id").is_some(),
        "the check-in was refused: {answer}"
    );
}

/// An unloaded project's surface registrations leave the engine's
/// surface-sharing service, which outlives the project and keeps a
/// registration from this process past its connection's close; the other
/// project's and the engine's own stay.
///
/// Mental-revert: without the release in the project's stop, the unloaded
/// project's registration stays until the engine shuts down.
#[cfg(target_os = "linux")]
#[test]
#[serial]
fn an_unloaded_projects_surface_registrations_go_and_the_others_stay() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let unloaded = an_empty_project_loaded_into(&runner, project_directory.path(), "unloaded");
    let staying = an_empty_project_loaded_into(&runner, project_directory.path(), "staying");
    let unloaded_projects_owner_key = unloaded.loaded_project_identity().to_string();
    let staying_projects_owner_key = staying.loaded_project_identity().to_string();
    let the_engines_owner_key = runner.runtime_id().to_string();
    let connection =
        streamlib_surface_client::connect_to_surface_share_socket(runner.surface_socket_path())
            .expect("the engine's surface-sharing service accepts a connection");
    for owner_key in [
        &unloaded_projects_owner_key,
        &staying_projects_owner_key,
        &the_engines_owner_key,
    ] {
        check_in_a_surface_under(&connection, owner_key);
    }

    runner
        .unload_project("unloaded")
        .expect("the project unloads");

    let registrations = &runner
        .engine_resources_shared_by_every_project
        .surface_share_registrations_by_owner;
    assert!(
        registrations
            .surface_ids_by_runtime(&unloaded_projects_owner_key)
            .is_empty(),
        "the unloaded project's registration outlived it"
    );
    assert_eq!(
        registrations
            .surface_ids_by_runtime(&staying_projects_owner_key)
            .len(),
        1,
        "another project's registration went with the unloaded one"
    );
    assert_eq!(
        registrations
            .surface_ids_by_runtime(&the_engines_owner_key)
            .len(),
        1,
        "the engine's own registration went with the unloaded project"
    );
}

/// Two projects loaded under one name in one runtime — the second loaded
/// once the first left the table — publish on different topics and own
/// different surface registrations.
///
/// Mental-revert: an identity of the runtime id and the name alone gives
/// both one topic, so a late event of the first reaches the second's
/// listener.
#[test]
#[serial]
fn a_project_loaded_under_the_name_of_one_that_left_has_its_own_topic() {
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let first = an_empty_project_loaded_into(&runner, project_directory.path(), "main");
    runner
        .unload_project("main")
        .expect("the first project unloads");
    let second = an_empty_project_loaded_into(&runner, project_directory.path(), "main");

    assert_ne!(first.project_tag(), second.project_tag());
    assert_ne!(
        crate::core::pubsub::topics::loaded_project(first.loaded_project_identity()),
        crate::core::pubsub::topics::loaded_project(second.loaded_project_identity())
    );
    assert_ne!(
        first.loaded_project_identity().to_string(),
        second.loaded_project_identity().to_string()
    );
}

/// Every record the JSONL log at `path` holds.
pub(super) fn every_record_of_the_project_log_at(
    path: &std::path::Path,
) -> Vec<streamlib_runtime_client_contract::runtime_log_event::RuntimeLogEvent> {
    crate::core::logging::one_project_log_file_written_on_a_test_thread::read_every_record_of_a_jsonl_log(path)
}

/// Two comps of one project log into the project's one file: each
/// record — from a project's own threads, from a thread it spawned, and
/// from engine code acting on it — stamped with its project's id, and a
/// record no project emitted lands in neither.
#[test]
#[serial]
fn two_projects_of_one_project_log_to_its_one_file_each_record_stamped_with_its_project() {
    let project_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = Runner::new().expect("Runner::new");
    let load_named = |project_id: &str| {
        runner
            .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
                project_directory.path(),
                project_id,
            ))
            .expect("an empty project loads")
    };
    let first = load_named("first");
    let second = load_named("second");
    let project_log = streamlib_runtime_client_contract::runtime_log_file_paths::project_log_path(
        &resolve_every_link_in(project_directory.path()).unwrap(),
    );
    assert_eq!(first.jsonl_log_path(), Some(project_log.as_path()));
    assert_eq!(second.jsonl_log_path(), Some(project_log.as_path()));

    first.log_route().run_entered(|| {
        std::thread::spawn(
            crate::core::logging::carrying_this_threads_project_log_route_entry(|| {
                tracing::info!("token-from-a-thread-the-first-project-spawned")
            }),
        )
        .join()
        .expect("the spawned thread logs")
    });
    second
        .log_route()
        .run_entered(|| tracing::info!("token-of-the-second-project"));
    tracing::info!("token-no-project-emitted");
    runner.unload_project("first").expect("first unloads");
    runner.unload_project("second").expect("second unloads");

    let runtime_id = runner.runtime_id().to_string();
    let records = every_record_of_the_project_log_at(&project_log);
    assert!(
        !records
            .iter()
            .any(|record| record.message == "token-no-project-emitted"),
        "a record no project emitted reached the project's log"
    );
    for record in &records {
        assert_eq!(record.runtime_id, runtime_id, "{record:?}");
    }
    for (project_id, own_token, other_project_id, other_token) in [
        (
            "first",
            "token-from-a-thread-the-first-project-spawned",
            "second",
            "token-of-the-second-project",
        ),
        (
            "second",
            "token-of-the-second-project",
            "first",
            "token-from-a-thread-the-first-project-spawned",
        ),
    ] {
        let records_of_the_project: Vec<_> = records
            .iter()
            .filter(|record| record.project_id.as_deref() == Some(project_id))
            .collect();
        for record in &records_of_the_project {
            assert!(
                !record.message.contains(&format!("`{other_project_id}`"))
                    && record.message != other_token,
                "a record of `{project_id}` was emitted by `{other_project_id}`: {record:?}"
            );
        }
        for message_the_project_logged in [
            format!("Loading the project `{project_id}`"),
            format!("[stop] The project `{project_id}` stopped"),
            own_token.to_string(),
        ] {
            assert!(
                records_of_the_project
                    .iter()
                    .any(|record| record.message.starts_with(&message_the_project_logged)),
                "the records of `{project_id}` lack `{message_the_project_logged}`: \
                 {records_of_the_project:#?}"
            );
        }
    }
}

/// A second runner in one process logs fully: both runners' projects of
/// one project write the project's one file, each record carrying its
/// runner's id.
#[test]
#[serial]
fn a_second_runner_in_one_process_logs_into_the_projects_file_under_its_own_id() {
    let project_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let first_runner = Runner::new().expect("the first runner constructs");
    let second_runner = Runner::new().expect("the second runner constructs");
    for runner in [&first_runner, &second_runner] {
        runner
            .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
                project_directory.path(),
                "main",
            ))
            .expect("an empty project loads");
        runner.unload_project("main").expect("the project unloads");
    }

    let records = every_record_of_the_project_log_at(
        &streamlib_runtime_client_contract::runtime_log_file_paths::project_log_path(
            &resolve_every_link_in(project_directory.path()).unwrap(),
        ),
    );
    for runner in [&first_runner, &second_runner] {
        let runtime_id = runner.runtime_id().to_string();
        assert!(
            records.iter().any(|record| record.runtime_id == runtime_id
                && record.project_id.as_deref() == Some("main")
                && record.message == "[stop] The project `main` stopped"),
            "the project's log lacks the stop `{runtime_id}` logged: {records:#?}"
        );
    }
}

/// A project's records land in its project's log, each stamped with the
/// project's id, and the project's reader reads them back by project.
#[test]
#[serial]
fn a_projects_records_land_in_its_projects_log_stamped_with_its_id() {
    let project_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let runner = Runner::new().expect("Runner::new");
    let project = runner
        .load_an_empty_project(options_loading_a_comp_of_the_test_project_at(
            project_directory.path(),
            "main",
        ))
        .expect("an empty project loads");
    project.log_route().run_entered(|| {
        for token_index in 0..3 {
            tracing::info!("token-of-the-project-{token_index}");
        }
    });
    assert_eq!(
        project.jsonl_log_path(),
        Some(
            streamlib_runtime_client_contract::runtime_log_file_paths::project_log_path(
                &resolve_every_link_in(project_directory.path()).unwrap()
            )
            .as_path()
        )
    );
    project.log_route().write_every_record_it_emitted_and_sync();

    let page = streamlib_runtime_client_contract::project_log_records::project_log_records_after(
        project_directory.path(),
        Some("main"),
        None,
        None,
        4096,
    )
    .unwrap();
    let tokens: Vec<&str> = page
        .records
        .iter()
        .filter_map(|record| record["message"].as_str())
        .filter(|message| message.starts_with("token-of-the-project-"))
        .collect();
    assert_eq!(
        tokens,
        [
            "token-of-the-project-0",
            "token-of-the-project-1",
            "token-of-the-project-2"
        ]
    );
    runner.unload_project("main").expect("the project unloads");
}
