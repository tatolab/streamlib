// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! On a free clock, each compile tells a reactive node its beat inbound links
//! before it wires a link or lets a node it built set up: the follower knows a
//! node on the beat added live as its upstream before that node's first message
//! reaches it, and knows a link taken away as gone once the edit returns.

use std::sync::Once;

use super::*;
use crate::core::context::{ProjectBeat, ProjectClockSpec, RuntimeContextLimitedAccess};
use crate::core::graph::{
    GraphNodeWithComponents, LinkUniqueId, NodeRunId, StepProgressOfOneNode,
    StepProgressOfOneNodeComponent,
};
use crate::core::nodes::{NODE_REGISTRY, NodeSpec};
use crate::core::{InputLinkPortRef, OutputLinkPortRef};
use crate::iceoryx2::{InputMailboxes, OutputWriter};

/// Two hundred ticks a second, so the node added live writes within a few
/// milliseconds of its link being wired.
const BEAT: ProjectBeat = match ProjectBeat::new(200, 1) {
    Some(beat) => beat,
    None => panic!("two hundred ticks a second is a beat"),
};

/// The longest a test waits for a node to run as it expects.
const RUNS_WITHIN: Duration = Duration::from_secs(20);

/// The follower's step progress, once the test found it on the graph.
static THE_FOLLOWERS_STEP_PROGRESS: Mutex<Option<Arc<StepProgressOfOneNode>>> = Mutex::new(None);

/// The beat inbound links the follower held when it first read a message from
/// the node added live.
static TOLD_AT_ITS_FIRST_READ_OF_THE_NODE_ADDED_LIVE: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// A node on the beat: continuous, declaring no interval, writing each tick.
#[crate::node(
    execution = continuous,
    output("ticks", pin_type = String, flow = Stream),
)]
pub(crate) fn on_the_beat_feeding_a_told_follower(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let tick = ctx.tick().map_or(-1, |tick| tick.index);
        outputs.write_msgpack("ticks", &tick)
    }
}

/// A reactive node fed by two nodes on the beat, noting the beat inbound links
/// it holds when a message from the one on `added_live` first reaches it.
#[crate::node(
    execution = reactive,
    input("first", delivery_profile = "newest", pin_type = String, flow = Stream),
    input("added_live", delivery_profile = "newest", pin_type = String, flow = Stream),
)]
pub(crate) fn a_follower_noting_what_it_was_told(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |_ctx| {
        let _ = inputs.read_raw("first")?;
        if inputs.read_raw("added_live")?.is_some() {
            let mut told_at_its_first_read = TOLD_AT_ITS_FIRST_READ_OF_THE_NODE_ADDED_LIVE.lock();
            if told_at_its_first_read.is_none() {
                *told_at_its_first_read = Some(the_beat_inbound_links_the_follower_holds());
            }
        }
        Ok(())
    }
}

fn the_beat_inbound_links_the_follower_holds() -> Vec<String> {
    THE_FOLLOWERS_STEP_PROGRESS
        .lock()
        .as_ref()
        .and_then(|step_progress| step_progress.beat_inbound_link_ids())
        .map(|link_ids| link_ids.to_vec())
        .unwrap_or_default()
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<OnTheBeatFeedingAToldFollower::Node>();
        NODE_REGISTRY.register::<AFollowerNotingWhatItWasTold::Node>();
    });
}

/// A started project on a real clock: `first`, on the beat, feeding `follower`,
/// whose step coordinator tells the reactive nodes nothing, so all they hold is
/// what each compile told them.
fn a_started_project_of_one_node_on_the_beat_feeding_a_follower(
    runner: &Runner,
    project_directory: &std::path::Path,
) -> Arc<LoadedProjectInThisRuntime> {
    let graph_document = serde_json::json!({
        "project_id": "a-follower-told-by-each-compile",
        "clock": serde_json::to_value(ProjectClockSpec::real_at(BEAT))
            .expect("a clock spec serializes"),
        "nodes": [
            {"name": "first", "type": OnTheBeatFeedingAToldFollower::node_class_import_path().as_str()},
            {"name": "follower", "type": AFollowerNotingWhatItWasTold::node_class_import_path().as_str()},
        ],
        "links": [
            {"source": {"node": "first", "port": "ticks"}, "target": {"node": "follower", "port": "first"}},
        ],
    });
    let project = runner
        .load_comp_from_graph_snapshot(
            &GraphSnapshot::from_graph_document(graph_document).expect("a graph document"),
            options_loading_a_comp_of_the_test_project_at(
                project_directory,
                "a-follower-told-by-each-compile",
            ),
        )
        .expect("the project loads");
    project
        .compiler
        .the_turn_of_each_telling_of_the_places_on_the_beat()
        .hold_off_the_step_coordinators_tellings_on_a_free_clock();
    project.start().expect("the project starts");
    project
}

/// The node run id of the node `name` of `project`, and its step progress.
fn the_node_named(
    project: &LoadedProjectInThisRuntime,
    name: &str,
) -> (NodeRunId, Arc<StepProgressOfOneNode>) {
    project.compiler.scope_reading(|graph| {
        let node = graph
            .traversal()
            .v(())
            .iter()
            .find(|node| node.display_name.ends_with(name))
            .unwrap_or_else(|| panic!("the project holds the node `{name}`"));
        let step_progress = node
            .get::<StepProgressOfOneNodeComponent>()
            .expect("a built node has its step progress");
        (node.id.clone(), Arc::clone(&step_progress.0))
    })
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + RUNS_WITHIN;
    while !condition() {
        assert!(Instant::now() < deadline, "{what} within {RUNS_WITHIN:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The start's compile tells the follower its beat inbound link before the
/// start returns; a node on the beat added live and linked to the follower is
/// told to it before its first message reaches it; and a link taken away is
/// gone from what the follower holds once the edit returns.
///
/// The step coordinator's own tellings are held off, so what the follower
/// holds at each check is what a compile told it.
///
/// Fail-without-fix: with no compile telling, the follower holds no beat
/// inbound link once the start returns.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
#[serial]
fn each_compile_tells_the_follower_its_beat_links_before_a_message_on_a_new_one_reaches_it() {
    register_the_test_nodes();
    *TOLD_AT_ITS_FIRST_READ_OF_THE_NODE_ADDED_LIVE.lock() = None;
    let project_directory = a_project_directory_this_test_owns();
    let runner = Runner::new().expect("Runner::new");
    let project = a_started_project_of_one_node_on_the_beat_feeding_a_follower(
        &runner,
        project_directory.path(),
    );
    let (follower, followers_step_progress) = the_node_named(&project, "follower");
    let link_from_first: Vec<String> = project.compiler.scope_reading(|graph| {
        graph
            .traversal()
            .e(())
            .iter()
            .map(|link| link.id.to_string())
            .collect()
    });
    assert_eq!(
        followers_step_progress
            .beat_inbound_link_ids()
            .map(|link_ids| link_ids.to_vec()),
        Some(link_from_first.clone()),
        "the start's compile told the follower its beat inbound link"
    );
    *THE_FOLLOWERS_STEP_PROGRESS.lock() = Some(Arc::clone(&followers_step_progress));

    let added_live = project
        .add_node(NodeSpec::new(
            OnTheBeatFeedingAToldFollower::node_class_import_path(),
            serde_json::json!({}),
        ))
        .expect("a node on the beat is added live");
    let link_added_live: LinkUniqueId = project
        .connect(
            OutputLinkPortRef::new(&added_live, "ticks"),
            InputLinkPortRef::new(&follower, "added_live"),
        )
        .expect("the node added live is linked to the follower");
    wait_until(
        "a message of the node added live reaches the follower",
        || {
            TOLD_AT_ITS_FIRST_READ_OF_THE_NODE_ADDED_LIVE
                .lock()
                .is_some()
        },
    );
    let told_at_its_first_read = TOLD_AT_ITS_FIRST_READ_OF_THE_NODE_ADDED_LIVE
        .lock()
        .clone()
        .expect("noted");
    assert!(
        told_at_its_first_read.contains(&link_added_live.to_string()),
        "the follower held the link added live, {link_added_live}, before its first message \
         reached it: it held {told_at_its_first_read:?}"
    );

    project
        .disconnect(&link_added_live)
        .expect("the link added live is taken away");
    assert_eq!(
        the_beat_inbound_links_the_follower_holds(),
        link_from_first,
        "the follower holds the link taken away no more once the edit returns"
    );

    project.stop().expect("the project stops");
    *THE_FOLLOWERS_STEP_PROGRESS.lock() = None;
}
