// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A producer and the consumer reading its surface, put in one compile by
//! telling the compile point one depth for both, or by a loop of links between
//! them, whose depths the graph's own telling gives.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::super::pass_lists::run_a_frame_program_tick;
use super::retained_frame_program_under_test::{
    GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED, a_copy, a_delta_of, a_draw,
    a_draw_pass, a_fixed_square, a_program, a_registered_texture, a_surface, refusal_of,
    taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::build_the_node_declaring_how_it_runs;
use crate::core::compiler::compiler_ops::function_node_island::tests::{
    a_graph_resolving_these_function_node_types, add_a_node, link,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::context::{
    FrameProgramTickAtTheCompilePoint, FrameProgramTickTurnToSubmit, ProjectClock,
    ProjectClockSpec, RuntimeContextLimitedAccess, TextureAccessLeft,
};
use crate::core::graph::{
    GraphNodeWithComponents, StepProgressOfOneNode, StepProgressOfOneNodeComponent,
};
use crate::core::nodes::NODE_REGISTRY;
use crate::core::runtime::{
    OneTellingOfThePlacesOnTheBeatAtATime,
    tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock,
};
use crate::iceoryx2::{FrameProgramDelta, FrameProgramTickAnswered, FrameProgramTickOutcome};

const SIDE: u32 = 16;
const A_STEP_OF_THE_TEST_TAKES_AT_MOST: Duration = Duration::from_secs(20);

fn wait_until(what: &str, holds: impl Fn() -> bool) {
    let until = Instant::now() + A_STEP_OF_THE_TEST_TAKES_AT_MOST;
    while !holds() {
        assert!(Instant::now() < until, "never came to be: {what}");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn it_ran(answered: &FrameProgramTickAnswered) -> bool {
    matches!(
        answered.outcome(),
        Some(FrameProgramTickOutcome::Submitted | FrameProgramTickOutcome::Completed)
    )
}

/// A stepped clock with each node at its depth in `depths`, each a member that
/// has handed a tick in, so the next tick of each compiles with the others'
/// at its depth.
fn a_clock_expecting(depths: &BTreeMap<String, u32>) -> Arc<ProjectClock> {
    let clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::Stepped {
        step_ns: 16_666_667,
        pace: None,
        stop_after_steps: None,
    }));
    let point = clock.frame_program_compile_point();
    point.tell_the_depths_on_the_beat(depths.clone());
    for node in depths.keys() {
        let answered = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                run_in_a_compile(&clock, node, 0, |turn| {
                    drop(turn);
                    FrameProgramTickAnswered::of(0, 1, 0, FrameProgramTickOutcome::Submitted)
                });
                answered.store(true, Ordering::SeqCst);
            });
            wait_until("a member's first tick compiles", || {
                point.compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| true);
                answered.load(Ordering::SeqCst)
            });
        });
    }
    clock
}

fn run_in_a_compile(
    clock: &ProjectClock,
    node: &str,
    program_id: u64,
    the_tick: impl FnOnce(FrameProgramTickTurnToSubmit) -> FrameProgramTickAnswered,
) -> FrameProgramTickAnswered {
    let point = clock.frame_program_compile_point();
    let worker = point.number_a_new_worker();
    match point.run_in_its_compile(
        node,
        worker,
        program_id,
        || clock.how_a_collection_of_frame_program_ticks_compiles(),
        the_tick,
    ) {
        FrameProgramTickAtTheCompilePoint::Answered(answered) => *answered,
        _ => panic!("{node} is a member"),
    }
}

/// Tick each of `ticks` in one compile, each preparing its list only once
/// the ones before it here have handed theirs in: what each was answered.
fn tick_in_one_compile(
    clock: &Arc<ProjectClock>,
    ticks: &[(&str, &HelperDeclaringPrograms, Box<FrameProgramDelta>)],
) -> Vec<FrameProgramTickAnswered> {
    let point = clock.frame_program_compile_point();
    let counted_before = point.counted();
    let waited_before = point.ticks_that_waited_for_the_rest_of_their_compile();
    let answered = std::thread::scope(|scope| {
        let ticking: Vec<_> = ticks
            .iter()
            .enumerate()
            .map(|(place, (node, helper, delta))| {
                scope.spawn(move || {
                    run_in_a_compile(clock, node, delta.program_id, |turn| {
                        wait_until("the lists before it are handed in", || {
                            clock
                                .frame_program_compile_point()
                                .ticks_that_waited_for_the_rest_of_their_compile()
                                - waited_before
                                >= place as u64
                        });
                        run_a_frame_program_tick(&helper.sandbox, &helper.registry, delta, turn)
                    })
                })
            })
            .collect();
        ticking
            .into_iter()
            .map(|ticking| ticking.join().expect("the tick is answered"))
            .collect()
    });
    let counted = point.counted();
    assert_eq!(
        (
            counted.compiles - counted_before.compiles,
            counted.ticks_compiled - counted_before.ticks_compiled
        ),
        (1, ticks.len() as u64),
        "every tick is in one compile: {counted:?}"
    );
    answered
}

/// `helper`'s program painting the color each delta carries into
/// `surface_id`, through a ring of two slots every helper here shares.
fn a_painter(
    helper: &HelperDeclaringPrograms,
    surface_id: &str,
) -> EscalateResponseFrameProgramRetained {
    let paint = helper.a_paint_kernel_whose_ring_holds(2);
    helper.declare_ok(a_program(
        surface_id,
        vec![a_surface(surface_id)],
        vec![a_draw_pass(taking_its_color_per_frame(a_draw(
            &paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        )))],
        Vec::new(),
    ))
}

fn painting(
    program: &EscalateResponseFrameProgramRetained,
    tick: u64,
    color: [f32; 4],
) -> Box<FrameProgramDelta> {
    let mut delta = a_delta_of(program, tick);
    with_the_color(&mut delta, program, 0, color);
    delta
}

/// The consumer's picture after one compile in which the producer, first in
/// node order, paints its surface green over the red of an earlier tick, and
/// `lists_ahead` others hold slots of the producer's ring.
fn the_consumer_reads_the_green_of_its_own_compile(lists_ahead: usize) {
    let sandbox = a_gpu_sandbox();
    let helper = |node: &str| HelperDeclaringPrograms::of_the_node_over(node, sandbox.clone());
    let names = ["w_other", "x_other"];
    let others: Vec<_> = names[..lists_ahead]
        .iter()
        .map(|node| {
            let surface_id = format!("{node}-target");
            let target = a_registered_texture(&sandbox, &surface_id, SIDE);
            let helper = helper(node);
            let program = a_painter(&helper, &surface_id);
            (*node, helper, program, target)
        })
        .collect();
    let _shared = a_registered_texture(&sandbox, "shared", SIDE);
    let _seen = a_registered_texture(&sandbox, "seen", SIDE);
    let (producer, consumer) = (helper("a_producer"), helper("b_consumer"));
    let paints = a_painter(&producer, "shared");
    let inverts = consumer.declare_ok(a_program(
        "inverts",
        vec![a_surface("shared"), a_surface("seen")],
        vec![a_draw_pass(a_draw(
            &consumer.invert,
            1,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    ));
    producer.tick_ran(&painting(&paints, 1, RED));
    producer.pixels_of("shared");

    let mut ticks: Vec<_> = others
        .iter()
        .map(|(node, helper, program, _)| (*node, helper, painting(program, 1, GREEN)))
        .collect();
    ticks.push(("b_consumer", &consumer, a_delta_of(&inverts, 1)));
    ticks.push(("a_producer", &producer, painting(&paints, 2, GREEN)));
    let forced = ticks
        .iter()
        .map(|(node, ..)| ((*node).to_owned(), 0))
        .collect();
    for answered in tick_in_one_compile(&a_clock_expecting(&forced), &ticks) {
        assert!(it_ran(&answered), "every tick runs: {answered:?}");
    }

    producer.assert_every_pixel_of_is("shared", GREEN_RGBA, "the producer painted green");
    println!("the consumer saw {:?}", &consumer.pixels_of("seen")[..4]);
    consumer.assert_every_pixel_of_is(
        "seen",
        MAGENTA_RGBA,
        "the producer's green inverted; cyan is the red of the tick before",
    );
}

#[test]
fn a_consumer_reads_what_a_producer_of_its_compile_drew() {
    the_consumer_reads_the_green_of_its_own_compile(0);
}

#[test]
fn a_consumer_reads_what_a_producer_left_until_the_rest_are_submitted_drew() {
    the_consumer_reads_the_green_of_its_own_compile(2);
}

#[test]
fn a_consumer_copying_a_surface_its_producer_first_writes_in_the_same_compile_runs() {
    let sandbox = a_gpu_sandbox();
    let _held = a_registered_texture(&sandbox, "first-written", SIDE);
    sandbox.register_texture_left_as(
        "first-written",
        _held.texture().clone(),
        TextureAccessLeft::never_written(),
    );
    let _copied = a_registered_texture(&sandbox, "copied", SIDE);
    let helper = |node: &str| HelperDeclaringPrograms::of_the_node_over(node, sandbox.clone());
    let (producer, consumer) = (helper("a_producer"), helper("b_consumer"));
    let paints = a_painter(&producer, "first-written");
    let copies = consumer.declare_ok(a_program(
        "copies",
        vec![a_surface("first-written"), a_surface("copied")],
        vec![a_copy(0, 1, None)],
        Vec::new(),
    ));
    let forced = ["a_producer", "b_consumer"]
        .map(|node| (node.to_owned(), 0))
        .into();
    let answered = tick_in_one_compile(
        &a_clock_expecting(&forced),
        &[
            ("a_producer", &producer, painting(&paints, 1, GREEN)),
            ("b_consumer", &consumer, a_delta_of(&copies, 1)),
        ],
    );
    assert!(it_ran(&answered[0]), "the producer runs: {:?}", answered[0]);
    println!(
        "the consumer's first tick: {:?}, refusal {:?}",
        answered[1].outcome(),
        refusal_of(&answered[1])
    );
    assert!(it_ran(&answered[1]), "the consumer runs: {:?}", answered[1]);
    consumer.assert_every_pixel_of_is("copied", GREEN_RGBA, "the producer's first green");
}

/// A node on the project's beat with an input, so two of them can be linked
/// in a loop.
#[crate::node(
    execution = continuous,
    input("in1", delivery_profile = "newest", pin_type = String, flow = Stream),
    output("out1", pin_type = String, flow = Stream),
)]
pub(crate) fn mock_continuous_node_of_a_loop()
-> impl FnMut(&RuntimeContextLimitedAccess<'_>) -> crate::core::Result<()> {
    |_ctx| Ok(())
}

/// `count` continuous nodes linked as `links` says, by their places as they
/// were added: each one's run id, with the depth the graph's own telling gave
/// it.
fn depths_the_graph_tells<const COUNT: usize>(links: &[(usize, usize)]) -> [(String, u32); COUNT] {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        NODE_REGISTRY.register::<MockContinuousNodeOfALoop::Node>();
    });
    let mut graph = a_graph_resolving_these_function_node_types([]);
    let nodes = [(); COUNT].map(|()| {
        let node = add_a_node(
            &mut graph,
            MockContinuousNodeOfALoop::node_class_import_path().as_str(),
            serde_json::Value::Null,
        );
        graph
            .traversal_mut()
            .v(&node)
            .first_mut()
            .expect("the node was added")
            .insert_component_without_rendering_it(StepProgressOfOneNodeComponent(Arc::new(
                StepProgressOfOneNode::default(),
            )));
        node
    });
    for &(from, to) in links {
        link(&mut graph, (&nodes[from], "out1"), (&nodes[to], "in1"));
    }
    for node in &nodes {
        build_the_node_declaring_how_it_runs(&graph, node).expect("the compiler builds the node");
    }
    let free = ProjectClock::starting_now(ProjectClockSpec::real());
    tell_the_reactive_nodes_their_beat_inbound_links_on_a_free_clock(
        &parking_lot::RwLock::new(graph),
        &OneTellingOfThePlacesOnTheBeatAtATime::default(),
        &free,
    )
    .expect("the clock runs free");
    let depths = free.frame_program_compile_point().depths_on_the_beat();
    let told = nodes.map(|node| {
        let node = node.to_string();
        let depth = depths[&node];
        (node, depth)
    });
    println!(
        "LOOP links {links:?} depths {:?}",
        told.iter().map(|(_, depth)| depth).collect::<Vec<_>>()
    );
    told
}

/// Two continuous nodes linked in a loop, by their run ids in node order,
/// with a stepped clock holding the depths the graph's own telling gave them.
fn two_nodes_linked_in_a_loop() -> (Arc<ProjectClock>, [String; 2]) {
    let mut told = depths_the_graph_tells::<2>(&[(0, 1), (1, 0)]);
    told.sort();
    assert_eq!(told[0].1, told[1].1);
    let nodes = told.clone().map(|(node, _)| node);
    (a_clock_expecting(&told.into()), nodes)
}

/// Two nodes in a chain behind a loop, x and y linked in the loop, y feeding
/// a, and a feeding b: whether a and b are at one depth, and where they are,
/// whose picture b shows of a, by which hands its list in first. The clock is
/// told the depths of a and b alone, as the graph gave them, and b names a's
/// surface, not one frame of it, so which frame a helper names is not looked
/// at.
#[test]
fn two_nodes_in_a_chain_behind_a_loop() {
    for producer_hands_in_first in [true, false] {
        let [_, _, a, b] = depths_the_graph_tells::<4>(&[(0, 1), (1, 0), (1, 2), (2, 3)]);
        let one_depth = a.1 == b.1;
        println!("LOOP chain behind it: a and b at one depth {one_depth}");
        if !one_depth {
            continue;
        }
        let clock = a_clock_expecting(&[a.clone(), b.clone()].into());
        let sandbox = a_gpu_sandbox();
        let [producer, reader] = [&a, &b]
            .map(|(node, _)| HelperDeclaringPrograms::of_the_node_over(node, sandbox.clone()));
        let _held = ["produced", "read-own", "read-seen"]
            .map(|surface_id| a_registered_texture(&sandbox, surface_id, SIDE));
        producer.tick_ran(&painting(&a_painter(&producer, "produced"), 1, RED));
        producer.pixels_of("produced");
        let produces = a_node_of_a_loop(&producer, "produced", None, 1);
        let reads = a_node_of_a_loop(&reader, "read-own", Some(("produced", "read-seen")), 0);
        let mut ticks = vec![
            (
                a.0.as_str(),
                &producer,
                green_in_each_paint(&produces, 0, 1),
            ),
            (b.0.as_str(), &reader, green_in_each_paint(&reads, 1, 0)),
        ];
        if !producer_hands_in_first {
            ticks.reverse();
        }
        let answered = tick_in_one_compile(&clock, &ticks);
        println!(
            "LOOP chain behind it, producer {} in node order, hands in {}: {:?}, b sees {}",
            if a.0 < b.0 { "first" } else { "second" },
            if producer_hands_in_first {
                "first"
            } else {
                "second"
            },
            answered.iter().map(answered_as).collect::<Vec<_>>(),
            seen_in(&reader, "read-seen"),
        );
    }
}

/// What a tick was answered, in a word.
fn answered_as(answered: &FrameProgramTickAnswered) -> String {
    if it_ran(answered) {
        "ran".to_owned()
    } else {
        format!("{:?} for {:?}", answered.outcome(), refusal_of(answered))
    }
}

/// Which tick's picture `surface_id` shows inverted: red was drawn the tick
/// before, green in the compile looked at.
fn seen_in(helper: &HelperDeclaringPrograms, surface_id: &str) -> &'static str {
    let pixels = helper.pixels_of(surface_id);
    let first = pixels[..4].to_vec();
    assert!(
        pixels.chunks(4).all(|pixel| pixel == first),
        "{surface_id} is of one color"
    );
    match first[..] {
        [0, 255, 255, 255] => "the tick before's",
        [255, 0, 255, 255] => "this compile's",
        _ => panic!("{surface_id} holds {first:?}"),
    }
}

/// A node's program: it inverts `reads` into `seen` where it reads one, then
/// paints `own` with each of `paints` draws.
fn a_node_of_a_loop(
    helper: &HelperDeclaringPrograms,
    own: &str,
    reads: Option<(&str, &str)>,
    paints: usize,
) -> EscalateResponseFrameProgramRetained {
    let paint = helper.a_paint_kernel_whose_ring_holds(2);
    let mut resources = vec![a_surface(own)];
    let mut passes = Vec::new();
    if let Some((reads, seen)) = reads {
        resources.extend([a_surface(reads), a_surface(seen)]);
        passes.push(a_draw_pass(a_draw(
            &helper.invert,
            2,
            Some(1),
            None,
            a_fixed_square(SIDE),
        )));
    }
    passes.extend((0..paints).map(|_| {
        a_draw_pass(taking_its_color_per_frame(a_draw(
            &paint,
            0,
            None,
            Some(RED),
            a_fixed_square(SIDE),
        )))
    }));
    helper.declare_ok(a_program("of a loop", resources, passes, Vec::new()))
}

fn green_in_each_paint(
    program: &EscalateResponseFrameProgramRetained,
    first_paint: u32,
    paints: usize,
) -> Box<FrameProgramDelta> {
    let mut delta = a_delta_of(program, 2);
    for paint in 0..paints as u32 {
        with_the_color(&mut delta, program, first_paint + paint, GREEN);
    }
    delta
}

/// One node of a loop reads the other's surface, the other reading nothing
/// on the GPU: whose picture the reader shows, by node order and by whether
/// the producer finds its ring's two slots reserved by the reader.
#[test]
fn a_node_of_a_loop_reads_the_other_s_surface() {
    for producer_place in [0, 1] {
        for ring_is_full in [false, true] {
            let (clock, nodes) = two_nodes_linked_in_a_loop();
            let sandbox = a_gpu_sandbox();
            let [producer, reader] = [producer_place, 1 - producer_place].map(|place| {
                HelperDeclaringPrograms::of_the_node_over(&nodes[place], sandbox.clone())
            });
            let _held = ["produced", "read-own", "read-seen"]
                .map(|surface_id| a_registered_texture(&sandbox, surface_id, SIDE));
            let paints = if ring_is_full { 2 } else { 0 };
            producer.tick_ran(&painting(&a_painter(&producer, "produced"), 1, RED));
            producer.pixels_of("produced");
            let produces = a_node_of_a_loop(&producer, "produced", None, 1);
            let reads =
                a_node_of_a_loop(&reader, "read-own", Some(("produced", "read-seen")), paints);
            let answered = tick_in_one_compile(
                &clock,
                &[
                    (
                        &nodes[1 - producer_place],
                        &reader,
                        green_in_each_paint(&reads, 1, paints),
                    ),
                    (
                        &nodes[producer_place],
                        &producer,
                        green_in_each_paint(&produces, 0, 1),
                    ),
                ],
            );
            println!(
                "LOOP one reads, producer {} in node order, ring {}: producer {}, reader {}, reader sees {}",
                ["first", "second"][producer_place],
                if ring_is_full { "full" } else { "free" },
                answered_as(&answered[1]),
                answered_as(&answered[0]),
                seen_in(&reader, "read-seen"),
            );
        }
    }
}

/// Each node of a loop reads the other's surface and paints its own, by
/// which prepares first and whether that leaves the other no ring slot.
#[test]
fn each_node_of_a_loop_reads_the_other_s_surface() {
    for prepares_first in [0, 1] {
        for ring_is_full in [false, true] {
            let (clock, nodes) = two_nodes_linked_in_a_loop();
            let sandbox = a_gpu_sandbox();
            let helpers = [0, 1].map(|place| {
                HelperDeclaringPrograms::of_the_node_over(&nodes[place], sandbox.clone())
            });
            let own = ["own-0", "own-1"];
            let seen = ["seen-0", "seen-1"];
            let _held = [own, seen]
                .concat()
                .into_iter()
                .map(|surface_id| a_registered_texture(&sandbox, surface_id, SIDE))
                .collect::<Vec<_>>();
            let paints = if ring_is_full { 2 } else { 1 };
            for place in [0, 1] {
                let helper = &helpers[place];
                helper.tick_ran(&painting(&a_painter(helper, own[place]), 1, RED));
                helper.pixels_of(own[place]);
            }
            let programs = [0, 1].map(|place| {
                a_node_of_a_loop(
                    &helpers[place],
                    own[place],
                    Some((own[1 - place], seen[place])),
                    paints,
                )
            });
            let ticks = [prepares_first, 1 - prepares_first].map(|place| {
                (
                    nodes[place].as_str(),
                    &helpers[place],
                    green_in_each_paint(&programs[place], 1, paints),
                )
            });
            let answered = tick_in_one_compile(&clock, &ticks);
            println!(
                "LOOP each reads, {} prepares first, ring {}: the first preparing {}, the other {}; first in node order sees {}, second sees {}",
                ["first in node order", "second in node order"][prepares_first],
                if ring_is_full { "full" } else { "free" },
                answered_as(&answered[0]),
                answered_as(&answered[1]),
                seen_in(&helpers[0], seen[0]),
                seen_in(&helpers[1], seen[1]),
            );
        }
    }
}

/// One node of a loop copies the surface the other writes for the first time
/// in the same compile, by node order; and, before any compile the two share,
/// alone.
#[test]
fn a_node_of_a_loop_copies_a_surface_never_written_before() {
    for producer_place in [0, 1] {
        for alone_first in [false, true] {
            let (clock, nodes) = two_nodes_linked_in_a_loop();
            let sandbox = a_gpu_sandbox();
            let [producer, copier] = [producer_place, 1 - producer_place].map(|place| {
                HelperDeclaringPrograms::of_the_node_over(&nodes[place], sandbox.clone())
            });
            let held = ["written", "copied"]
                .map(|surface_id| a_registered_texture(&sandbox, surface_id, SIDE));
            sandbox.register_texture_left_as(
                "written",
                held[0].texture().clone(),
                TextureAccessLeft::never_written(),
            );
            let paints = a_painter(&producer, "written");
            let copies = copier.declare_ok(a_program(
                "copies",
                vec![a_surface("written"), a_surface("copied")],
                vec![a_copy(0, 1, None)],
                Vec::new(),
            ));
            let alone = alone_first.then(|| answered_as(&copier.tick(&a_delta_of(&copies, 1))));
            let answered = tick_in_one_compile(
                &clock,
                &[
                    (
                        &nodes[producer_place],
                        &producer,
                        painting(&paints, 1, GREEN),
                    ),
                    (&nodes[1 - producer_place], &copier, a_delta_of(&copies, 2)),
                ],
            );
            let after = copier.tick(&a_delta_of(&copies, 3));
            println!(
                "LOOP one copies, producer {} in node order: copier alone first {alone:?}, in the compile {}, the tick after {}",
                ["first", "second"][producer_place],
                answered_as(&answered[1]),
                answered_as(&after),
            );
            assert!(it_ran(&answered[0]), "the producer runs: {:?}", answered[0]);
        }
    }
}
