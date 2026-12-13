// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The connects a project announces on its topic: one only for each link the reader rule keeps.

use super::*;

/// What a project announces on its topic, each connect by its source node's run id, until it
/// announces the graph changed.
struct ConnectsAnnounced(Arc<parking_lot::Mutex<(Vec<String>, bool)>>);

impl EventListener for ConnectsAnnounced {
    fn on_event(&mut self, event: &Event) -> crate::core::Result<()> {
        let Event::OfALoadedProject { event, .. } = event else {
            return Ok(());
        };
        let mut announced = self.0.lock();
        match event {
            RuntimeEvent::RuntimeWillConnect { from, .. }
            | RuntimeEvent::RuntimeDidConnect { from, .. } => {
                announced.0.push(from.node_run_id().to_string());
            }
            RuntimeEvent::GraphDidChange => announced.1 = true,
            _ => {}
        }
        Ok(())
    }

    fn on_events_lost(&mut self, _lost_event_count: u64) -> crate::core::Result<()> {
        Ok(())
    }
}

/// Listen on `project`'s topic for the connects it announces.
fn listen_for_the_connects_of(
    loaded_project: &LoadedProjectInThisRuntime,
) -> (
    Arc<parking_lot::Mutex<(Vec<String>, bool)>>,
    Arc<parking_lot::Mutex<dyn EventListener>>,
) {
    let announced = Arc::new(parking_lot::Mutex::new((Vec::new(), false)));
    let listener: Arc<parking_lot::Mutex<dyn EventListener>> = Arc::new(parking_lot::Mutex::new(
        ConnectsAnnounced(Arc::clone(&announced)),
    ));
    PUBSUB
        .subscribe(
            &topics::loaded_project(loaded_project.loaded_project_identity()),
            Arc::clone(&listener),
        )
        .unwrap();
    (announced, listener)
}

/// The connects announced once the comp announces its graph changed, each by its source
/// node's run id.
fn the_connects_announced_once_the_graph_changed(
    announced: &parking_lot::Mutex<(Vec<String>, bool)>,
) -> Vec<String> {
    let gave_up_at = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < gave_up_at && !announced.lock().1 {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
    let announced = announced.lock();
    assert!(announced.1, "the comp announces its graph changed");
    announced.0.clone()
}

/// A load announces a connect only for each link it keeps: none for an island link it sets
/// aside once every link is made.
///
/// Mental-revert: announcing each connect as it is made announces the island link the load's
/// sweep then sets aside.
#[test]
fn a_load_announces_no_connect_of_an_island_link_it_sets_aside() {
    let (_runner, loaded_project, _project) = a_stopped_project_resolving_a_reactive_reader();
    let (announced, _listener) = listen_for_the_connects_of(&loaded_project);
    load(
        &loaded_project,
        a_document_of(
            &[
                ("source", SOURCE),
                ("switch", SWITCH),
                ("reader", REACTIVE_READER),
                ("other_reader", REACTIVE_READER),
            ],
            &[
                (("switch", "result"), ("reader", "in1")),
                (("source", "out"), ("other_reader", "in1")),
            ],
        ),
    );
    let switch = loaded_project
        .the_node_named("switch")
        .unwrap()
        .node_run_id
        .to_string();
    let source = loaded_project
        .the_node_named("source")
        .unwrap()
        .node_run_id
        .to_string();

    let connects = the_connects_announced_once_the_graph_changed(&announced);

    assert_eq!(the_links_set_aside(&loaded_project).len(), 1);
    assert!(!connects.contains(&switch), "{connects:?}");
    assert_eq!(connects, vec![source.clone(), source], "{connects:?}");
}

/// A batch its close refuses announces none of its connects.
///
/// Mental-revert: announcing each connect as it is made announces the island link the refused
/// close takes back.
#[test]
fn a_refused_batch_announces_no_connect() {
    let (_runner, loaded_project, _project) = a_stopped_project_resolving_a_reactive_reader();
    let async_runtime = an_async_runtime();
    load(
        &loaded_project,
        a_document_of(&[("switch", SWITCH), ("reader", REACTIVE_READER)], &[]),
    );
    let (announced, _listener) = listen_for_the_connects_of(&loaded_project);

    let batch = a_graph_edit_batch_of(&loaded_project);
    async_runtime
        .block_on(
            batch.apply_a_comp_graph_operation_live(CompGraphOperation::Connect {
                link: a_document_link(("switch", "result"), ("reader", "in1")),
            }),
        )
        .expect("the batch judges its end");
    batch.close().expect_err("the reader would never run");
    loaded_project
        .rename_node(
            &loaded_project.the_node_named("reader").unwrap().node_run_id,
            "renamed",
        )
        .unwrap();

    assert_eq!(
        the_connects_announced_once_the_graph_changed(&announced),
        Vec::<String>::new()
    );
    assert_eq!(the_live_links(&loaded_project), 0);
}
