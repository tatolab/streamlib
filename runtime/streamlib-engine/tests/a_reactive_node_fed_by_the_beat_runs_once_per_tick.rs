// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! On a real clock, a reactive node fed by two nodes on the project's beat
//! runs once for each tick, as that tick, reading on each port what its
//! upstream wrote on that tick: never once for each input that arrives. An
//! upstream that keeps skipping ticks holds the node to none of them, and one
//! that falls silent holds it only briefly.

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Once};
use std::time::Duration;

use parking_lot::Mutex;
use serial_test::serial;
use streamlib::sdk::graph_snapshot::GraphSnapshot;
use streamlib::sdk::iceoryx2::{InputMailboxes, OutputWriter};
use streamlib::sdk::nodes::NODE_REGISTRY;
use streamlib::sdk::runtime::a_project_on_disk_for_a_test::options_loading_a_comp_of_the_test_project_at;
use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use streamlib::sdk::runtime::{LoadedProjectInThisRuntime, Runner};
use streamlib_engine::core::{ProjectBeat, ProjectClockSpec, Result, RuntimeContextLimitedAccess};

/// Twenty ticks a second: slow enough that a loaded test machine keeps up.
const BEAT: ProjectBeat = match ProjectBeat::new(20, 1) {
    Some(beat) => beat,
    None => panic!("twenty ticks a second is a beat"),
};

/// How long the project runs before the test reads what its follower did.
const HOW_LONG_THE_PROJECT_RUNS: Duration = Duration::from_secs(3);

/// How long the slower upstream takes before it writes, on the machine clock,
/// so its message arrives after the other's on every tick.
const THE_SLOWER_UPSTREAMS_DELAY: Duration = Duration::from_millis(3);

/// The most ticks an upstream that fell silent holds its follower: the few the
/// runtime waits on a silent link, and a few more for a loaded test machine.
const TICKS_A_SILENT_UPSTREAM_MAY_HOLD_THE_FOLLOWER: i64 = 8;

/// The slower upstream writes nothing on a tick that is a multiple of this; 0
/// for none.
static THE_SLOWER_UPSTREAM_SKIPS_EVERY_TICK_A_MULTIPLE_OF: AtomicI64 = AtomicI64::new(0);

/// The slower upstream writes nothing after this many of its runs.
static THE_SLOWER_UPSTREAM_FALLS_SILENT_AFTER_RUNS: AtomicI64 = AtomicI64::new(i64::MAX);

/// One run of the follower: the tick it ran on and the tick each upstream's
/// message it read was written on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OneRunOfTheFollower {
    ran_on: Option<i64>,
    read_of_the_quicker: Option<i64>,
    read_of_the_slower: Option<i64>,
}

static RUNS_OF_THE_FOLLOWER: Mutex<Vec<OneRunOfTheFollower>> = Mutex::new(Vec::new());

/// The tick of each run of the quicker upstream.
static TICKS_THE_QUICKER_UPSTREAM_RAN_ON: Mutex<Vec<i64>> = Mutex::new(Vec::new());

/// The tick the slower upstream last wrote on.
static THE_SLOWER_UPSTREAMS_LAST_TICK_WRITTEN: AtomicI64 = AtomicI64::new(i64::MIN);

fn the_tick_of(ctx: &RuntimeContextLimitedAccess<'_>) -> i64 {
    ctx.tick()
        .expect("a continuous node on the project's beat runs on a tick")
        .index
}

#[streamlib::sdk::node(
    execution = continuous,
    output("ticks", pin_type = String, flow = Stream),
)]
pub fn beat_follower_quicker_upstream(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let tick = the_tick_of(ctx);
        TICKS_THE_QUICKER_UPSTREAM_RAN_ON.lock().push(tick);
        outputs.write_msgpack("ticks", &tick)
    }
}

#[streamlib::sdk::node(
    execution = continuous,
    output("ticks", pin_type = String, flow = Stream),
)]
pub fn beat_follower_slower_upstream(
    outputs: OutputWriter,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    let mut runs = 0i64;
    move |ctx| {
        runs += 1;
        let tick = the_tick_of(ctx);
        let skips_every =
            THE_SLOWER_UPSTREAM_SKIPS_EVERY_TICK_A_MULTIPLE_OF.load(Ordering::Relaxed);
        if runs > THE_SLOWER_UPSTREAM_FALLS_SILENT_AFTER_RUNS.load(Ordering::Relaxed)
            || (skips_every > 0 && tick % skips_every == 0)
        {
            return Ok(());
        }
        std::thread::sleep(THE_SLOWER_UPSTREAMS_DELAY);
        THE_SLOWER_UPSTREAMS_LAST_TICK_WRITTEN.store(tick, Ordering::Relaxed);
        outputs.write_msgpack("ticks", &tick)
    }
}

#[streamlib::sdk::node(
    execution = reactive,
    input("quicker", delivery_profile = "newest", pin_type = String, flow = Stream),
    input("slower", delivery_profile = "newest", pin_type = String, flow = Stream),
)]
pub fn beat_follower_follower(
    inputs: InputMailboxes,
) -> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> Result<()> {
    move |ctx| {
        let read = |port: &str| -> Result<Option<i64>> {
            inputs
                .read_raw(port)?
                .map(|message| {
                    rmp_serde::from_slice(&message.payload).map_err(|decode| {
                        streamlib_engine::core::Error::Runtime(decode.to_string())
                    })
                })
                .transpose()
        };
        let run = OneRunOfTheFollower {
            ran_on: ctx.tick().map(|tick| tick.index),
            read_of_the_quicker: read("quicker")?,
            read_of_the_slower: read("slower")?,
        };
        RUNS_OF_THE_FOLLOWER.lock().push(run);
        Ok(())
    }
}

fn register_the_test_nodes() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<BeatFollowerQuickerUpstream::Node>();
        NODE_REGISTRY.register::<BeatFollowerSlowerUpstream::Node>();
        NODE_REGISTRY.register::<BeatFollowerFollower::Node>();
    });
}

fn load(runner: &Runner, project_directory: &Path) -> Result<Arc<LoadedProjectInThisRuntime>> {
    let graph_document = serde_json::json!({
        "project_id": "a-follower-of-the-beat",
        "clock": serde_json::to_value(ProjectClockSpec::real_at(BEAT))
            .expect("a clock spec serializes"),
        "nodes": [
            {"name": "follower", "type": BeatFollowerFollower::node_class_import_path().as_str()},
            {"name": "quicker", "type": BeatFollowerQuickerUpstream::node_class_import_path().as_str()},
            {"name": "slower", "type": BeatFollowerSlowerUpstream::node_class_import_path().as_str()},
        ],
        "links": [
            {"source": {"node": "quicker", "port": "ticks"}, "target": {"node": "follower", "port": "quicker"}},
            {"source": {"node": "slower", "port": "ticks"}, "target": {"node": "follower", "port": "slower"}},
        ],
    });
    runner.load_comp_from_graph_snapshot(
        &GraphSnapshot::from_graph_document(graph_document).expect("a graph document is a graph"),
        options_loading_a_comp_of_the_test_project_at(project_directory, "a-follower-of-the-beat"),
    )
}

/// Run the project for a while with the slower upstream configured by
/// `skips_every` and `falls_silent_after_runs`, and return the follower's runs.
fn the_runs_of_the_follower_with_the_slower_upstream(
    skips_every: i64,
    falls_silent_after_runs: i64,
) -> Vec<OneRunOfTheFollower> {
    register_the_test_nodes();
    RUNS_OF_THE_FOLLOWER.lock().clear();
    TICKS_THE_QUICKER_UPSTREAM_RAN_ON.lock().clear();
    THE_SLOWER_UPSTREAM_SKIPS_EVERY_TICK_A_MULTIPLE_OF.store(skips_every, Ordering::Relaxed);
    THE_SLOWER_UPSTREAM_FALLS_SILENT_AFTER_RUNS.store(falls_silent_after_runs, Ordering::Relaxed);
    THE_SLOWER_UPSTREAMS_LAST_TICK_WRITTEN.store(i64::MIN, Ordering::Relaxed);
    let project_directory =
        a_temporary_directory_at_owner_only_mode().expect("a project directory");
    let runner = Runner::new().expect("Runner::new");
    let project = load(&runner, project_directory.path())
        .expect("a project of two nodes on the beat feeding a reactive node loads");
    project.start().expect("the project starts");
    std::thread::sleep(HOW_LONG_THE_PROJECT_RUNS);
    project.stop().expect("the project stops");
    RUNS_OF_THE_FOLLOWER.lock().clone()
}

/// The runs from the first the follower made on a tick once both upstreams
/// had delivered: before it was told its beat inbound links it runs on
/// whatever arrives, and a link that has brought no tick yet holds nothing.
fn the_runs_on_the_beat(runs: &[OneRunOfTheFollower]) -> &[OneRunOfTheFollower] {
    let first_read_of_the_slower = runs
        .iter()
        .position(|run| run.read_of_the_slower.is_some())
        .unwrap_or_else(|| panic!("the slower upstream never delivered: {runs:?}"));
    let first_on_a_tick = runs
        .iter()
        .enumerate()
        .skip(first_read_of_the_slower)
        .find(|(_, run)| run.ran_on.is_some())
        .map(|(index, _)| index)
        .unwrap_or_else(|| panic!("the follower never ran on a tick of the beat: {runs:?}"));
    &runs[first_on_a_tick..]
}

/// Every run is on a tick, each tick later than the last: no tick is run twice.
fn assert_each_run_is_on_a_later_tick(runs: &[OneRunOfTheFollower]) {
    let ticks: Vec<Option<i64>> = runs.iter().map(|run| run.ran_on).collect();
    assert!(
        ticks.iter().all(Option::is_some),
        "once it follows the beat, every run of the follower is on a tick: {runs:?}"
    );
    assert!(
        ticks.windows(2).all(|pair| pair[0] < pair[1]),
        "the follower runs once for each tick, never twice on one: {ticks:?}"
    );
}

/// A run reads nothing written on a later tick than its own.
fn assert_no_run_reads_a_later_tick(runs: &[OneRunOfTheFollower]) {
    for run in runs {
        let ran_on = run.ran_on.expect("a run on the beat");
        for read in [run.read_of_the_quicker, run.read_of_the_slower]
            .into_iter()
            .flatten()
        {
            assert!(
                read <= ran_on,
                "a run on tick {ran_on} read a message of tick {read}: {runs:?}"
            );
        }
    }
}

#[test]
#[serial]
fn a_reactive_node_fed_by_two_nodes_on_the_beat_runs_once_for_each_tick_as_that_tick() {
    let runs = the_runs_of_the_follower_with_the_slower_upstream(0, i64::MAX);
    let on_the_beat = the_runs_on_the_beat(&runs);

    assert!(
        on_the_beat.len() >= 20,
        "the follower ran on most of the project's ticks: {runs:?}"
    );
    assert_each_run_is_on_a_later_tick(on_the_beat);
    assert_no_run_reads_a_later_tick(on_the_beat);
    let runs_reading_both_inputs_of_their_own_tick = on_the_beat
        .iter()
        .filter(|run| run.read_of_the_quicker == run.ran_on && run.read_of_the_slower == run.ran_on)
        .count();
    assert!(
        runs_reading_both_inputs_of_their_own_tick * 10 >= on_the_beat.len() * 9,
        "a run on a tick reads on each port what its upstream wrote on that tick: {runs:?}"
    );

    let ticks_the_quicker_upstream_ran_on = TICKS_THE_QUICKER_UPSTREAM_RAN_ON.lock().clone();
    let ticks_skipped_by_the_quicker_upstream: i64 = ticks_the_quicker_upstream_ran_on
        .windows(2)
        .map(|pair| pair[1] - pair[0] - 1)
        .sum();
    assert!(
        ticks_the_quicker_upstream_ran_on
            .windows(2)
            .all(|pair| pair[0] < pair[1])
            && ticks_skipped_by_the_quicker_upstream * 10
                <= ticks_the_quicker_upstream_ran_on.len() as i64,
        "a continuous node on the beat of a real clock keeps running on each tick as the \
         clock passes it, the reactive nodes it feeds told their beat inbound links: \
         {ticks_the_quicker_upstream_ran_on:?}"
    );
}

/// Fail-without-fix: waiting for the tick of both its upstreams, the follower runs on none the
/// slower one skipped, and so at that one's rate.
#[test]
#[serial]
fn an_upstream_that_keeps_skipping_ticks_holds_the_follower_to_none_of_them() {
    const SKIPS_EVERY: i64 = 5;
    /// As many ticks as it takes to tell an upstream that keeps skipping from one that dropped
    /// a tick: two that it skipped, and a few more for a loaded test machine.
    const TICKS_BEFORE_IT_READS_AS_SLOWER: i64 = SKIPS_EVERY * 4;
    let runs = the_runs_of_the_follower_with_the_slower_upstream(SKIPS_EVERY, i64::MAX);
    let on_the_beat = the_runs_on_the_beat(&runs);

    assert_each_run_is_on_a_later_tick(on_the_beat);
    assert_no_run_reads_a_later_tick(on_the_beat);
    let first_tick = on_the_beat[0].ran_on.expect("a run on the beat");
    let last_tick = on_the_beat
        .last()
        .and_then(|run| run.ran_on)
        .expect("a run on the beat");
    let skipped_by_the_slower: Vec<i64> = TICKS_THE_QUICKER_UPSTREAM_RAN_ON
        .lock()
        .iter()
        .copied()
        .filter(|tick| {
            tick % SKIPS_EVERY == 0
                && (first_tick + TICKS_BEFORE_IT_READS_AS_SLOWER..=last_tick).contains(tick)
        })
        .collect();
    let run_by_the_follower = skipped_by_the_slower
        .iter()
        .filter(|tick| on_the_beat.iter().any(|run| run.ran_on == Some(**tick)))
        .count();
    assert!(
        skipped_by_the_slower.len() >= 3
            && run_by_the_follower * 4 >= skipped_by_the_slower.len() * 3,
        "the follower runs on the ticks the slower upstream keeps skipping: it ran \
         {run_by_the_follower} of {skipped_by_the_slower:?} in {runs:?}"
    );
}

#[test]
#[serial]
fn an_upstream_that_falls_silent_holds_the_follower_only_briefly() {
    const RUNS_BEFORE_IT_FALLS_SILENT: i64 = 20;
    let runs = the_runs_of_the_follower_with_the_slower_upstream(0, RUNS_BEFORE_IT_FALLS_SILENT);
    let fell_silent_after = THE_SLOWER_UPSTREAMS_LAST_TICK_WRITTEN.load(Ordering::Relaxed);
    let on_the_beat = the_runs_on_the_beat(&runs);

    assert_each_run_is_on_a_later_tick(on_the_beat);
    assert_no_run_reads_a_later_tick(on_the_beat);
    let ticks_after_the_silence: Vec<i64> = on_the_beat
        .iter()
        .filter_map(|run| run.ran_on)
        .filter(|tick| *tick > fell_silent_after)
        .collect();
    assert!(
        ticks_after_the_silence.len() >= 15,
        "the follower runs on, on the quicker upstream alone, once the slower fell silent \
         after tick {fell_silent_after}: {runs:?}"
    );
    let first_tick_run_after_the_silence = ticks_after_the_silence[0];
    assert!(
        first_tick_run_after_the_silence - fell_silent_after
            <= TICKS_A_SILENT_UPSTREAM_MAY_HOLD_THE_FOLLOWER,
        "the silent upstream held the follower from tick {fell_silent_after} to tick \
         {first_tick_run_after_the_silence}: {runs:?}"
    );
}
