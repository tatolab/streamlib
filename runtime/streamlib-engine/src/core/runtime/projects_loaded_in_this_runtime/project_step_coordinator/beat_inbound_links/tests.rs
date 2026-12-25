// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::{BTreeMap, BTreeSet};

use super::*;

fn node_ids(ids: &[&str]) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

/// Links named `"<source>-><destination>"`, each its own id.
fn links(pairs: &[(&str, &str)]) -> Vec<OneLinkOfTheGraph> {
    pairs
        .iter()
        .map(|(source, destination)| OneLinkOfTheGraph {
            link_id: format!("{source}->{destination}"),
            source_node_run_id: source.to_string(),
            destination_node_run_id: destination.to_string(),
            carries_what_a_function_node_answers: false,
        })
        .collect()
}

fn expected(entries: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
    entries
        .iter()
        .map(|(node, link_ids)| {
            (
                node.to_string(),
                link_ids.iter().map(|id| id.to_string()).collect(),
            )
        })
        .collect()
}

/// A reactive node fed by a node on the beat follows it, and so does one fed
/// by that reactive node, through any number of them.
#[test]
fn a_reactive_chain_below_a_node_on_the_beat_follows_it_link_by_link() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["scene_render"]),
        &node_ids(&["output_transform", "grade"]),
        &links(&[
            ("scene_render", "output_transform"),
            ("output_transform", "grade"),
        ]),
    );

    assert_eq!(
        followed,
        expected(&[
            ("grade", &["output_transform->grade"]),
            ("output_transform", &["scene_render->output_transform"]),
        ])
    );
}

/// A compositor fed by two nodes on the beat waits on both links; one of its
/// layers fed by something off the beat is no beat inbound link.
#[test]
fn a_node_fed_by_two_on_the_beat_waits_on_both_and_on_nothing_else() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["scene_a", "scene_b"]),
        &node_ids(&["compositor"]),
        &links(&[
            ("scene_a", "compositor"),
            ("scene_b", "compositor"),
            ("image_file", "compositor"),
        ]),
    );

    assert_eq!(
        followed,
        expected(&[(
            "compositor",
            &["scene_a->compositor", "scene_b->compositor"]
        )])
    );
}

/// On a real clock a continuous node on an interval of its own, such as a
/// poll or a test pattern, keeps its own timing and is not on the beat, so a
/// reactive node it feeds follows nothing, nor does one below that.
#[test]
fn a_continuous_node_on_its_own_interval_is_not_on_the_beat() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &BTreeSet::new(),
        &node_ids(&["grade", "preview_scale"]),
        &links(&[("test_pattern", "grade"), ("grade", "preview_scale")]),
    );

    assert_eq!(
        followed,
        expected(&[("grade", &[]), ("preview_scale", &[])])
    );
}

/// A reactive node reached only through a continuous node off the beat, or
/// through a manual one, does not follow the beat through it.
#[test]
fn the_beat_is_followed_through_reactive_nodes_alone() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["scene_render"]),
        &node_ids(&["after_the_poll"]),
        &links(&[("scene_render", "a_poll"), ("a_poll", "after_the_poll")]),
    );

    assert_eq!(followed, expected(&[("after_the_poll", &[])]));
}

/// A cycle of reactive nodes below a node on the beat follows it through the
/// link into the cycle alone: a link within the cycle brings a tick only once
/// the node it feeds ran on it, so waiting on one would hold the cycle.
#[test]
fn a_cycle_of_reactive_nodes_below_the_beat_follows_it_through_the_link_into_it() {
    let followed = beat_inbound_links_of_each_reactive_node(
        &node_ids(&["source"]),
        &node_ids(&["first", "second", "after"]),
        &links(&[
            ("source", "first"),
            ("first", "second"),
            ("second", "first"),
            ("second", "after"),
        ]),
    );

    assert_eq!(
        followed,
        expected(&[
            ("after", &["second->after"]),
            ("first", &["source->first"]),
            ("second", &[]),
        ])
    );
}

/// A link taken away is no beat inbound link any more, and a reactive node
/// left fed by nothing on the beat follows nothing.
#[test]
fn a_rewiring_takes_a_link_off_the_beat_and_a_node_off_it() {
    let both_wired = links(&[("scene_a", "compositor"), ("scene_b", "compositor")]);
    let scene_b_unwired = links(&[("scene_a", "compositor")]);
    let nothing_wired = links(&[]);
    let on_the_beat = node_ids(&["scene_a", "scene_b"]);
    let reactive = node_ids(&["compositor"]);

    assert_eq!(
        beat_inbound_links_of_each_reactive_node(&on_the_beat, &reactive, &both_wired),
        expected(&[(
            "compositor",
            &["scene_a->compositor", "scene_b->compositor"]
        )])
    );
    assert_eq!(
        beat_inbound_links_of_each_reactive_node(&on_the_beat, &reactive, &scene_b_unwired),
        expected(&[("compositor", &["scene_a->compositor"])])
    );
    assert_eq!(
        beat_inbound_links_of_each_reactive_node(&on_the_beat, &reactive, &nothing_wired),
        expected(&[("compositor", &[])])
    );
}

/// `links`, those from a node in `function_nodes` bringing what a function node answers.
fn links_with_function_nodes(
    pairs: &[(&str, &str)],
    function_nodes: &[&str],
) -> Vec<OneLinkOfTheGraph> {
    let mut links = links(pairs);
    for link in &mut links {
        link.carries_what_a_function_node_answers =
            function_nodes.contains(&link.source_node_run_id.as_str());
    }
    links
}

/// A Timer feeding a Lag feeding a Scene Render, which a poll and another Scene Render feed too:
/// each waits on the function node feeding it, and on nothing else.
#[test]
fn a_node_on_the_beat_waits_on_the_function_nodes_feeding_it_and_on_nothing_else() {
    let waited_on = links_each_node_on_the_beat_waits_on(
        &node_ids(&["timer", "lag", "scene_render", "mirror"]),
        &links_with_function_nodes(
            &[
                ("timer", "lag"),
                ("lag", "scene_render"),
                ("mirror", "scene_render"),
                ("off_the_beat", "scene_render"),
            ],
            &["timer", "lag", "off_the_beat"],
        ),
    );

    assert_eq!(
        waited_on,
        expected(&[
            ("lag", &["timer->lag"]),
            ("mirror", &[]),
            ("scene_render", &["lag->scene_render"]),
            ("timer", &[]),
        ])
    );
}

/// Two function nodes feeding each other wait on neither link between them, which would hold
/// both; the one outside the cycle is waited on.
#[test]
fn a_node_on_the_beat_waits_on_no_link_that_closes_a_cycle() {
    let waited_on = links_each_node_on_the_beat_waits_on(
        &node_ids(&["timer", "lag", "speed"]),
        &links_with_function_nodes(
            &[("timer", "lag"), ("lag", "speed"), ("speed", "lag")],
            &["timer", "lag", "speed"],
        ),
    );

    assert_eq!(
        waited_on,
        expected(&[("lag", &["timer->lag"]), ("speed", &[]), ("timer", &[])])
    );
}

/// Two cycles joined by a link one way are two components; the link between
/// them closes neither.
#[test]
fn nodes_share_a_component_only_when_each_reaches_the_other() {
    let links = [
        ("a", "b"),
        ("b", "a"),
        ("b", "c"),
        ("c", "d"),
        ("d", "c"),
        ("e", "e"),
    ];
    let component = strongly_connected_component_of_each_node(links.iter().copied());

    assert_eq!(component["a"], component["b"]);
    assert_eq!(component["c"], component["d"]);
    assert_ne!(component["b"], component["c"]);
    assert_ne!(component["e"], component["a"]);
    assert_ne!(component["e"], component["c"]);
}

mod told_to_a_helper_process {
    use super::*;
    use crate::core::execution::ProcessExecution;
    use crate::core::graph::{
        HowItRunsOnTheBeat, StepProgressOfOneNode, StepProgressReadingOfOneNode,
    };
    use crate::core::nodes::OutOfProcessLinkWiringEnvelope;
    use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::the_barriers_part_of_the_graph::OneNodeInsideTheBarrier;
    use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::waves::{
        depths_of_the_continuous_nodes_and_their_followers, depths_to_tell_the_nodes_in_each_step,
        tell_the_nodes_their_depths_in_each_step,
    };
    use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::the_barriers_part_of_the_graph::{
        BeatSourceResolution, HowTheProjectsClockRuns, TheBarriersPartOfTheGraph,
    };
    use crate::core::test_support::RecordingOutOfProcessFarSideLinkDelivery;

    /// Tell each node of `the_barriers_part` its place on the beat of a clock
    /// that runs `how_the_clock_runs`, as the coordinator does: its depth too
    /// behind the step barrier, first.
    fn tell_the_places_on_the_beat(
        the_barriers_part: &TheBarriersPartOfTheGraph,
        how_the_clock_runs: HowTheProjectsClockRuns,
    ) {
        let by_how_they_run = the_barriers_part.its_nodes_by_how_they_run(how_the_clock_runs);
        let beat_inbound_links =
            by_how_they_run.beat_inbound_links_of_each_reactive_node(&the_barriers_part.links);
        if how_the_clock_runs == HowTheProjectsClockRuns::SteppingBehindTheBarrier {
            tell_the_nodes_their_depths_in_each_step(depths_to_tell_the_nodes_in_each_step(
                &by_how_they_run,
                &depths_of_the_continuous_nodes_and_their_followers(
                    &by_how_they_run.roots_of_the_beat,
                    &beat_inbound_links,
                    &the_barriers_part.links,
                ),
            ));
        }
        tell_the_reactive_nodes_their_beat_inbound_links(
            beat_inbound_links_to_tell_the_reactive_nodes(&by_how_they_run, beat_inbound_links),
            how_the_clock_runs,
        );
    }

    /// A scene render on the beat feeding a grade that runs in a helper
    /// process, as the coordinator reads them off the graph.
    fn a_scene_render_feeding_a_grade_in_a_helper(
        the_grade_waits_at_depth: u32,
    ) -> (
        TheBarriersPartOfTheGraph,
        RecordingOutOfProcessFarSideLinkDelivery,
    ) {
        let delivery = RecordingOutOfProcessFarSideLinkDelivery::default();
        let link_wiring = Arc::new(OutOfProcessLinkWiringEnvelope::for_a_far_side_driven_in(
            ProcessExecution::Reactive,
        ));
        link_wiring
            .send_the_setup_command_then_hand_every_later_link_over(|_| Ok(()), delivery.clone())
            .expect("the setup command goes out");
        let the_barriers_part =
            a_scene_render_feeding_a_grade_told_through(&link_wiring, the_grade_waits_at_depth);
        (the_barriers_part, delivery)
    }

    /// A scene render on the beat feeding a grade told its place through `link_wiring`.
    fn a_scene_render_feeding_a_grade_told_through(
        link_wiring: &Arc<OutOfProcessLinkWiringEnvelope>,
        the_grade_waits_at_depth: u32,
    ) -> TheBarriersPartOfTheGraph {
        TheBarriersPartOfTheGraph {
            nodes: vec![
                OneNodeInsideTheBarrier {
                    node_run_id: "scene_render".to_string(),
                    step_progress: StepProgressReadingOfOneNode {
                        finishes_every_step: true,
                        how_it_runs_on_the_beat: HowItRunsOnTheBeat::OnEachTick,
                        ..StepProgressReadingOfOneNode::default()
                    },
                    told_at: Some(WhereANodeIsTold::ItsHost(Arc::new(
                        StepProgressOfOneNode::default(),
                    ))),
                },
                OneNodeInsideTheBarrier {
                    node_run_id: "grade".to_string(),
                    step_progress: StepProgressReadingOfOneNode {
                        how_it_runs_on_the_beat: HowItRunsOnTheBeat::WhenAnInputArrives,
                        waits_at_depth: the_grade_waits_at_depth,
                        ..StepProgressReadingOfOneNode::default()
                    },
                    told_at: Some(WhereANodeIsTold::ItsHelperProcess(Arc::clone(link_wiring))),
                },
            ],
            links: links(&[("scene_render", "grade")]),
            beat_source: BeatSourceResolution::NoneNamed,
        }
    }

    /// The coordinator's telling reaches a reactive node's helper process: its
    /// beat inbound links on a free clock, and on a stepped one its depth too.
    ///
    /// Fail-without-fix: tell only a node on this process's host, and the
    /// helper's far side is told nothing.
    #[test]
    fn a_reactive_node_in_a_helper_process_is_told_its_place_on_the_beat() {
        let (the_barriers_part, delivery) = a_scene_render_feeding_a_grade_in_a_helper(0);
        let the_link: Arc<[String]> = Arc::from(["scene_render->grade".to_string()]);

        tell_the_places_on_the_beat(&the_barriers_part, HowTheProjectsClockRuns::RunningFree);
        tell_the_places_on_the_beat(
            &the_barriers_part,
            HowTheProjectsClockRuns::SteppingBehindTheBarrier,
        );

        assert_eq!(
            *delivery.places_on_the_beat_told.lock(),
            [
                PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(Arc::clone(&the_link)),
                PlaceOnTheBeatToldToAFarSide::ItsDepthInEachStep(1),
                PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(the_link),
            ]
        );
    }

    /// A helper not set up when a compile tells it its beat inbound links takes them with its
    /// setup command, and so does one started in place of one that died; behind the step
    /// barrier the setup command carries none.
    ///
    /// Fail-without-fix: drop what a helper not set up yet is told, and its setup command
    /// carries no beat inbound links, so its node runs on arrival until the coordinator's next
    /// telling.
    #[test]
    fn a_helper_not_set_up_yet_takes_its_beat_inbound_links_with_its_setup_command() {
        let link_wiring = Arc::new(OutOfProcessLinkWiringEnvelope::for_a_far_side_driven_in(
            ProcessExecution::Reactive,
        ));
        let the_barriers_part = a_scene_render_feeding_a_grade_told_through(&link_wiring, 0);
        let the_links_a_setup_command_carries =
            |delivery: &RecordingOutOfProcessFarSideLinkDelivery| {
                let mut ports_carried = None;
                link_wiring
                    .send_the_setup_command_then_hand_every_later_link_over(
                        |ports| {
                            ports_carried = Some(ports);
                            Ok(())
                        },
                        delivery.clone(),
                    )
                    .expect("the setup command goes out");
                ports_carried.expect("sent")["beat_inbound_link_ids"].clone()
            };

        tell_the_places_on_the_beat(&the_barriers_part, HowTheProjectsClockRuns::RunningFree);
        let the_first_helper = RecordingOutOfProcessFarSideLinkDelivery::default();
        assert_eq!(
            the_links_a_setup_command_carries(&the_first_helper),
            serde_json::json!(["scene_render->grade"])
        );
        assert_eq!(
            link_wiring.beat_inbound_link_ids_its_far_side_was_told(),
            Some(Arc::from(["scene_render->grade".to_string()])),
            "the helper holds what its setup command carried"
        );

        link_wiring.reopen_for_a_new_far_side_in_place_of_one_that_died();
        assert_eq!(
            the_links_a_setup_command_carries(&RecordingOutOfProcessFarSideLinkDelivery::default()),
            serde_json::json!(["scene_render->grade"]),
            "the helper started in its place takes them too"
        );

        link_wiring.reopen_for_a_new_far_side_in_place_of_one_that_died();
        tell_the_places_on_the_beat(
            &the_barriers_part,
            HowTheProjectsClockRuns::SteppingBehindTheBarrier,
        );
        assert_eq!(
            the_links_a_setup_command_carries(&RecordingOutOfProcessFarSideLinkDelivery::default()),
            serde_json::Value::Null,
            "behind the step barrier each step tells them"
        );
    }

    /// A helper whose node already waits at the depth it would be told is not
    /// told it again.
    #[test]
    fn a_helper_already_waiting_at_its_depth_is_not_told_it_again() {
        let (the_barriers_part, delivery) = a_scene_render_feeding_a_grade_in_a_helper(1);

        tell_the_places_on_the_beat(
            &the_barriers_part,
            HowTheProjectsClockRuns::SteppingBehindTheBarrier,
        );

        assert_eq!(
            *delivery.places_on_the_beat_told.lock(),
            [PlaceOnTheBeatToldToAFarSide::ItsBeatInboundLinks(
                Arc::from(["scene_render->grade".to_string()])
            )],
            "told its beat inbound links, and no depth"
        );
    }

    /// A continuous node that has neither host nor helper yet still runs in
    /// each step, so the reactive node it feeds is told both a depth below it
    /// and a beat inbound link from it: one classification, one rule.
    ///
    /// Fail-without-fix: a depth builder that leaves out a node it cannot
    /// tell gives the grade no depth while the grade follows the steps.
    #[test]
    fn a_continuous_node_with_no_host_or_helper_yet_places_its_follower_the_same_for_both() {
        let grade = Arc::new(StepProgressOfOneNode::default());
        let the_barriers_part = TheBarriersPartOfTheGraph {
            nodes: vec![
                OneNodeInsideTheBarrier {
                    node_run_id: "scene_render".to_string(),
                    step_progress: StepProgressReadingOfOneNode {
                        finishes_every_step: true,
                        how_it_runs_on_the_beat: HowItRunsOnTheBeat::OnEachTick,
                        ..StepProgressReadingOfOneNode::default()
                    },
                    told_at: None,
                },
                OneNodeInsideTheBarrier {
                    node_run_id: "grade".to_string(),
                    step_progress: StepProgressReadingOfOneNode {
                        how_it_runs_on_the_beat: HowItRunsOnTheBeat::WhenAnInputArrives,
                        ..StepProgressReadingOfOneNode::default()
                    },
                    told_at: Some(WhereANodeIsTold::ItsHost(Arc::clone(&grade))),
                },
            ],
            links: links(&[("scene_render", "grade")]),
            beat_source: BeatSourceResolution::NoneNamed,
        };

        tell_the_places_on_the_beat(
            &the_barriers_part,
            HowTheProjectsClockRuns::SteppingBehindTheBarrier,
        );

        assert_eq!(grade.depth_in_each_step(), 1);
        assert_eq!(
            grade.beat_inbound_link_ids(),
            Some(Arc::from(["scene_render->grade".to_string()]))
        );
    }

    /// On a free clock, the reactive node a beat source feeds follows it as a
    /// node on the beat, though the source stands outside the step barrier.
    ///
    /// Fail-without-fix: classify the beat source as any node outside the
    /// barrier, and the reactive node it feeds is told no beat inbound link.
    #[test]
    fn the_node_a_beat_source_feeds_follows_it_on_a_free_clock() {
        let detector = Arc::new(StepProgressOfOneNode::default());
        let the_barriers_part = TheBarriersPartOfTheGraph {
            nodes: vec![OneNodeInsideTheBarrier {
                node_run_id: "detector".to_string(),
                step_progress: StepProgressReadingOfOneNode {
                    how_it_runs_on_the_beat: HowItRunsOnTheBeat::WhenAnInputArrives,
                    ..StepProgressReadingOfOneNode::default()
                },
                told_at: Some(WhereANodeIsTold::ItsHost(Arc::clone(&detector))),
            }],
            links: links(&[("camera", "detector")]),
            beat_source: BeatSourceResolution::TheNode {
                node_run_id: "camera".to_string(),
            },
        };

        tell_the_places_on_the_beat(&the_barriers_part, HowTheProjectsClockRuns::RunningFree);

        assert_eq!(
            detector.beat_inbound_link_ids(),
            Some(Arc::from(["camera->detector".to_string()]))
        );
    }
}

mod declared_by_the_compiler {
    use parking_lot::RwLock;

    use super::*;
    use crate::core::compiler::compiler_ops::build_the_node_declaring_how_it_runs;
    use crate::core::context::{ProjectBeat, ProjectClock, ProjectClockSpec};
    use crate::core::compiler::compiler_ops::function_node_island::tests::{
        a_graph_resolving_these_function_node_types, add_a_node, link,
    };
    use crate::core::graph::{
        Graph, GraphNodeWithComponents, NodeRunId, StepProgressOfOneNode,
        StepProgressOfOneNodeComponent,
    };
    use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::the_barriers_part_of_the_graph::OneTellingOfThePlacesOnTheBeatAtATime;
    use crate::core::runtime::projects_loaded_in_this_runtime::project_step_coordinator::{
        tell_the_nodes_their_places_in_each_step,
        tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock,
    };
    use crate::core::test_support::{
        MockContinuousOutputOnlyNode, MockReactiveInputOnlyNode, ensure_test_mocks_registered,
    };

    /// A telling begun while a rescale holds the turn, on a clock running
    /// free, waits for it, and tells nothing once the rescale moved the clock
    /// behind the step barrier.
    ///
    /// Fail-without-fix: with how the clock runs looked at before the turn is
    /// taken, the telling saw the clock running free, and once the rescale
    /// lets the turn go tells the grade a link of a free clock's.
    #[test]
    fn a_telling_waiting_on_a_rescale_across_the_barrier_tells_nothing() {
        let (graph, grade, _) = a_scene_render_feeding_a_grade_built_with_no_thread_started();
        let graph = RwLock::new(graph);
        let turn = OneTellingOfThePlacesOnTheBeatAtATime::default();
        let project_clock = ProjectClock::starting_now(ProjectClockSpec::Scaled {
            scale: 0.5,
            step_ns: 1_000_000,
        });
        let a_while_for_the_telling_to_wait_on_the_turn = std::time::Duration::from_millis(100);

        let told = std::thread::scope(|scope| {
            turn.change_how_the_clock_runs(|| {
                let telling = scope.spawn(|| {
                    tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
                        &graph,
                        &turn,
                        &project_clock,
                    )
                });
                std::thread::sleep(a_while_for_the_telling_to_wait_on_the_turn);
                project_clock
                    .rescale("a-project", 2.0)
                    .expect("a scaled clock runs at 2x");
                telling
            })
            .join()
            .expect("the telling ends")
        });

        assert!(project_clock.runs_behind_the_step_barrier());
        assert_eq!(told, None);
        assert_eq!(grade.beat_inbound_link_ids(), None);
    }

    fn a_clock_running_free() -> ProjectClock {
        ProjectClock::starting_now(ProjectClockSpec::real_at(ProjectBeat::DEFAULT))
    }

    fn a_clock_stepping_behind_the_barrier() -> ProjectClock {
        ProjectClock::starting_now(ProjectClockSpec::Stepped {
            step_ns: 1_000_000,
            pace: None,
            stop_after_steps: None,
        })
    }

    /// A node of `import_path` added to `graph` and prepared, as a compile
    /// prepares it, with a step progress of its own and no thread.
    fn a_prepared_node(
        graph: &mut Graph,
        import_path: &str,
    ) -> (NodeRunId, Arc<StepProgressOfOneNode>) {
        let node_run_id = add_a_node(graph, import_path, serde_json::Value::Null);
        let step_progress = Arc::new(StepProgressOfOneNode::default());
        graph
            .traversal_mut()
            .v(&node_run_id)
            .first_mut()
            .expect("the node was added")
            .insert_component_without_rendering_it(StepProgressOfOneNodeComponent(Arc::clone(
                &step_progress,
            )));
        (node_run_id, step_progress)
    }

    /// A scene render on the beat feeding a grade, both built by the compiler
    /// and neither thread started, and the link between them.
    fn a_scene_render_feeding_a_grade_built_with_no_thread_started()
    -> (Graph, Arc<StepProgressOfOneNode>, String) {
        ensure_test_mocks_registered();
        let mut graph = a_graph_resolving_these_function_node_types([]);
        let (scene_render, _) = a_prepared_node(
            &mut graph,
            MockContinuousOutputOnlyNode::node_class_import_path().as_str(),
        );
        let (grade, grades_step_progress) = a_prepared_node(
            &mut graph,
            MockReactiveInputOnlyNode::node_class_import_path().as_str(),
        );
        let the_link = link(&mut graph, (&scene_render, "out1"), (&grade, "in1")).to_string();
        for node_run_id in [&scene_render, &grade] {
            build_the_node_declaring_how_it_runs(&graph, node_run_id)
                .expect("the compiler builds the node");
        }
        (graph, grades_step_progress, the_link)
    }

    /// A follower's first telling holds every link from a node on the beat,
    /// though no node's thread has started: how each runs is declared on the
    /// graph as the compiler builds it.
    ///
    /// Fail-without-fix: with each node's thread noting how it runs, a scene
    /// render built and not yet started reads as off the beat, so the grade is
    /// first told no beat inbound link.
    #[test]
    fn an_upstream_whose_thread_noted_nothing_yet_is_still_told_as_a_beat_link() {
        let (graph, grade, the_link) =
            a_scene_render_feeding_a_grade_built_with_no_thread_started();

        let project_clock = a_clock_running_free();
        tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
            &RwLock::new(graph),
            &OneTellingOfThePlacesOnTheBeatAtATime::default(),
            &project_clock,
        );

        assert_eq!(grade.beat_inbound_link_ids(), Some(Arc::from([the_link])));
        let mut depths: Vec<u32> = project_clock
            .frame_program_compile_point()
            .nodes_on_the_beat()
            .depth_of_each_node
            .into_values()
            .collect();
        depths.sort_unstable();
        assert_eq!(
            depths,
            [0, 1],
            "the compile point is told the scene render and the grade it feeds, one deeper"
        );
    }

    /// Behind the step barrier the first telling is whole too: the grade waits
    /// below the scene render it follows.
    #[test]
    fn behind_the_barrier_an_upstream_whose_thread_noted_nothing_yet_places_its_follower() {
        let (graph, grade, the_link) =
            a_scene_render_feeding_a_grade_built_with_no_thread_started();

        let project_clock = a_clock_stepping_behind_the_barrier();
        tell_the_nodes_their_places_in_each_step(
            &RwLock::new(graph),
            &OneTellingOfThePlacesOnTheBeatAtATime::default(),
            &project_clock,
        );

        assert_eq!(grade.depth_in_each_step(), 1);
        let mut depths: Vec<u32> = project_clock
            .frame_program_compile_point()
            .nodes_on_the_beat()
            .depth_of_each_node
            .into_values()
            .collect();
        depths.sort_unstable();
        assert_eq!(depths, [0, 1], "the compile point follows the waves");
        assert_eq!(grade.beat_inbound_link_ids(), Some(Arc::from([the_link])));
    }

    /// A telling looks at how the clock runs in its turn and tells only on a
    /// clock that runs as it tells: a telling for a free clock tells nothing
    /// to a project whose clock steps, and one for the steps nothing to a
    /// project whose clock runs free.
    ///
    /// Fail-without-fix: with how the clock runs looked at before the turn, a
    /// telling for the way it ran before tells the follower links the clock
    /// it runs on now has it follow no more.
    #[test]
    fn a_telling_tells_nothing_once_the_clock_runs_the_other_way() {
        let (graph, grade, _) = a_scene_render_feeding_a_grade_built_with_no_thread_started();
        let graph = RwLock::new(graph);
        let turn = OneTellingOfThePlacesOnTheBeatAtATime::default();

        let told_on_a_free_clock = tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
            &graph,
            &turn,
            &a_clock_stepping_behind_the_barrier(),
        );
        tell_the_nodes_their_places_in_each_step(&graph, &turn, &a_clock_running_free());

        assert_eq!(told_on_a_free_clock, None);
        assert_eq!(grade.beat_inbound_link_ids(), None);
        assert_eq!(grade.depth_in_each_step(), 0);
    }
}
