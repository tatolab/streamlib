// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame program declared under a name is kept and each frame of it runs
//! from a delta: a refused declaration keeps nothing, a delta of another
//! epoch than the program runs is refused naming the latest, a delta's
//! arena values reach its passes, its enable bits skip passes and its
//! choices switch what a selector chooses.

use super::retained_frame_program_under_test::{
    BLUE, BLUE_RGBA, CYAN_RGBA, GREEN, GREEN_RGBA, HelperDeclaringPrograms, MAGENTA_RGBA, RED,
    RED_RGBA, a_delta_of, a_draw, a_draw_pass, a_fixed_square, a_program, a_registered_texture,
    a_surface, choosing, enabled_by, refusal_of, taking_its_color_per_frame, with_the_color,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestFillMipChainPass,
    EscalateRequestFrameProgramResource, EscalateRequestFrameProgramSelector,
    EscalateRequestHistoryView, EscalateRequestPass, EscalateRequestSelectedBinding,
    EscalateRequestSelectorChooses, EscalateRequestTemporalHistoryView,
    EscalateRequestTextureHeldByTheEngine, EscalateRequestTextureShapeDeclared,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramSlotKind;
use crate::iceoryx2::{
    FrameProgramPassEnableBits, FrameProgramTickOutcome, FrameProgramTickRefusal,
};

const SIDE: u32 = 64;

/// The program `name` painting the color each delta's arena holds into the
/// registered texture `target`.
fn a_painting_into(
    helper: &HelperDeclaringPrograms,
    name: &str,
    target: &str,
    declared_color: [f32; 4],
) -> EscalateRequestDeclareFrameProgram {
    a_program(
        name,
        vec![a_surface(target)],
        vec![a_draw_pass(taking_its_color_per_frame(a_draw(
            &helper.paint,
            0,
            None,
            Some(declared_color),
            a_fixed_square(SIDE),
        )))],
        Vec::new(),
    )
}

/// A declaration refused, here for a pass naming a kernel no one registered,
/// is answered naming the program and the refusal, and leaves nothing kept
/// and no epoch numbered: the next declaration of the name is its first.
///
/// Red with the epoch numbered before the program is resolved: the refused
/// declaration takes epoch 1 and the next one is numbered 2.
#[test]
fn a_refused_declaration_is_answered_before_anything_is_retained() {
    let helper = HelperDeclaringPrograms::of_the_node("refusing_node");
    let _target = a_registered_texture(&helper.sandbox, "refused-target", SIDE);
    let mut refused_request = a_painting_into(&helper, "scene", "refused-target", RED);
    let EscalateRequestPass::Draw(draw) = &mut refused_request.passes[0] else {
        unreachable!("the painting is a draw")
    };
    draw.kernel_id = "a kernel no one registered".to_string();

    let refusal = helper
        .declare(refused_request)
        .expect_err("a declaration naming an unknown kernel is refused");

    assert_eq!(
        refusal,
        "declare_frame_program failed: GPU operation failed: frame program `scene` of node \
         `refusing_node` of project 1: no kernel registered under id \"a kernel no one \
         registered\""
    );
    assert_eq!(
        helper
            .registry
            .frame_programs_of_the_helper()
            .programs_kept(),
        0
    );
    assert_eq!(
        helper
            .what_the_node_reaches
            .frame_program_epochs
            .latest_of("scene"),
        None
    );
    let kept = helper.declare_ok(a_painting_into(&helper, "scene", "refused-target", RED));
    assert_eq!(
        kept.epoch, 1,
        "the first declaration kept is the program's first epoch"
    );
}

/// A program re-declared with a change runs its earlier declaration until a
/// delta names the new epoch, which installs it at that tick; a delta
/// naming the earlier epoch after is refused as stale, naming the latest,
/// and runs nothing. A declaration the same as the latest keeps its epoch,
/// and a delta naming a program the helper never declared is refused as
/// such.
///
/// Red with the epoch check reverted: the stale delta runs the program and
/// paints its color over the newer tick's.
#[test]
fn a_delta_of_a_stale_epoch_is_refused_by_name() {
    let helper = HelperDeclaringPrograms::of_the_node("stale_node");
    let _target = a_registered_texture(&helper.sandbox, "stale-target", SIDE);
    let first = helper.declare_ok(a_painting_into(&helper, "scene", "stale-target", RED));
    let mut first_tick = a_delta_of(&first, 1);
    with_the_color(&mut first_tick, &first, 0, RED);
    helper.tick_ran(&first_tick);
    helper.assert_every_pixel_of_is("stale-target", RED_RGBA, "the first tick paints red");

    let second = helper.declare_ok(a_painting_into(&helper, "scene", "stale-target", GREEN));
    assert_eq!(
        (second.program_id, second.epoch),
        (first.program_id, 2),
        "a changed declaration is the program's next epoch"
    );
    let mut tick_of_the_first_epoch = a_delta_of(&first, 2);
    with_the_color(&mut tick_of_the_first_epoch, &first, 0, GREEN);
    let ran_before_the_install = helper.tick_ran(&tick_of_the_first_epoch);
    assert_eq!(ran_before_the_install.current_epoch, 2);
    helper.assert_every_pixel_of_is(
        "stale-target",
        GREEN_RGBA,
        "the earlier epoch runs until a delta names the new one",
    );

    let mut tick_of_the_second_epoch = a_delta_of(&second, 3);
    with_the_color(&mut tick_of_the_second_epoch, &second, 0, BLUE);
    helper.tick_ran(&tick_of_the_second_epoch);
    helper.assert_every_pixel_of_is("stale-target", BLUE_RGBA, "the new epoch is installed");

    let mut stale = a_delta_of(&first, 4);
    with_the_color(&mut stale, &first, 0, RED);
    let refused = helper.tick(&stale);
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::StaleEpoch));
    assert_eq!((refused.epoch, refused.current_epoch), (1, 2));
    helper.assert_every_pixel_of_is("stale-target", BLUE_RGBA, "a stale delta runs nothing");

    let same_again = helper.declare_ok(a_painting_into(&helper, "scene", "stale-target", GREEN));
    assert_eq!(
        same_again.epoch, 2,
        "a declaration the same as the latest keeps its epoch"
    );

    let mut unknown = a_delta_of(&second, 5);
    unknown.program_id = second.program_id + 1000;
    let unknown_refused = helper.tick(&unknown);
    assert_eq!(
        unknown_refused.outcome(),
        Some(FrameProgramTickOutcome::Refused)
    );
    assert_eq!(
        refusal_of(&unknown_refused),
        Some(FrameProgramTickRefusal::NoSuchProgram)
    );
}

/// The values a delta's arena holds reach the draw: the color of its
/// uniform buffer, and its draw counts, a tick drawing no vertex leaving the
/// target as its clear left it.
///
/// Red with the arena unread: every tick draws the color the program was
/// declared with, three vertices.
#[test]
fn arena_values_reach_the_draw() {
    let helper = HelperDeclaringPrograms::of_the_node("arena_node");
    let _target = a_registered_texture(&helper.sandbox, "arena-target", SIDE);
    let mut draw = taking_its_color_per_frame(a_draw(
        &helper.paint,
        0,
        None,
        Some(RED),
        a_fixed_square(SIDE),
    ));
    draw.slots.draw_counts = true;
    let kept = helper.declare_ok(a_program(
        "arena",
        vec![a_surface("arena-target")],
        vec![a_draw_pass(draw)],
        Vec::new(),
    ));
    let counts_slot = kept
        .slots
        .iter()
        .find(|slot| slot.kind == EscalateResponseFrameProgramSlotKind::DrawCounts)
        .expect("the draw takes its counts per frame")
        .clone();
    assert_eq!(counts_slot.size, 28);
    let with_the_vertex_count = |delta: &mut crate::iceoryx2::FrameProgramDelta,
                                 vertex_count: u32| {
        let offset = counts_slot.offset as usize;
        let counts: Vec<u8> = [vertex_count, 0, 0, 0, 0, 1, 0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        delta.arena[offset..offset + counts.len()].copy_from_slice(&counts);
    };

    for (tick, color, expected) in [(1, GREEN, GREEN_RGBA), (2, BLUE, BLUE_RGBA)] {
        let mut delta = a_delta_of(&kept, tick);
        with_the_color(&mut delta, &kept, 0, color);
        with_the_vertex_count(&mut delta, 3);
        helper.tick_ran(&delta);
        helper.assert_every_pixel_of_is(
            "arena-target",
            expected,
            &format!("tick {tick} draws the color its arena holds"),
        );
    }
    let mut drawing_nothing = a_delta_of(&kept, 3);
    with_the_color(&mut drawing_nothing, &kept, 0, GREEN);
    with_the_vertex_count(&mut drawing_nothing, 0);
    helper.tick_ran(&drawing_nothing);
    helper.assert_every_pixel_of_is(
        "arena-target",
        TRANSPARENT_BLACK_RGBA,
        "a tick whose counts draw no vertex leaves the target cleared",
    );
}

/// A pass whose enable bit a delta clears is skipped, and one whose bit it
/// sets runs; the GPU times an answer carries name only passes their tick
/// ran.
///
/// Red with the enable bits unread: every tick runs both passes, and the
/// second's green covers the first's red.
#[test]
fn a_disabled_pass_is_skipped() {
    let helper = HelperDeclaringPrograms::of_the_node("toggled_node");
    let _target = a_registered_texture(&helper.sandbox, "toggled-target", SIDE);
    let kept = helper.declare_ok(a_program(
        "toggled",
        vec![a_surface("toggled-target")],
        vec![
            a_draw_pass(enabled_by(
                a_draw(&helper.paint, 0, None, Some(RED), a_fixed_square(SIDE)),
                0,
            )),
            a_draw_pass(enabled_by(
                a_draw(&helper.paint, 0, None, Some(GREEN), a_fixed_square(SIDE)),
                1,
            )),
        ],
        Vec::new(),
    ));
    let mut gpu_times = Vec::new();
    for (tick, enabled, expected) in [
        (1, [true, false], RED_RGBA),
        (2, [false, true], GREEN_RGBA),
        (3, [true, true], GREEN_RGBA),
        (4, [true, false], RED_RGBA),
    ] {
        let mut delta = a_delta_of(&kept, tick);
        delta.pass_enabled = FrameProgramPassEnableBits::NONE;
        for (bit, enabled) in enabled.iter().enumerate() {
            if *enabled {
                delta.pass_enabled.enable(bit as u32);
            }
        }
        let answered = helper.tick_ran(&delta);
        gpu_times.extend_from_slice(answered.gpu_times_carried());
        helper.assert_every_pixel_of_is(
            "toggled-target",
            expected,
            &format!("tick {tick} runs the passes {enabled:?} enable"),
        );
    }
    for time in gpu_times.iter().filter(|time| !time.is_of_the_whole_tick()) {
        let ran = match time.tick {
            1 | 4 => vec![0],
            2 => vec![1],
            _ => vec![0, 1],
        };
        assert!(
            ran.contains(&time.pass),
            "a GPU time names pass {} of tick {}, which it did not run",
            time.pass,
            time.tick
        );
    }
}

/// A one-shot painting `color` into the registered texture `target`.
fn paint_once(helper: &HelperDeclaringPrograms, target: &str, color: [f32; 4]) {
    let mut one_shot = a_program(
        "unused",
        vec![a_surface(target)],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(color),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    );
    one_shot.program = None;
    let response = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(one_shot),
    );
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "painting {target} was refused: {response:?}"
    );
}

/// A selector named `name` choosing among `candidates` for `chooses` of
/// pass 0.
fn a_selector(
    name: &str,
    chooses: EscalateRequestSelectorChooses,
    candidates: Vec<u32>,
) -> EscalateRequestFrameProgramSelector {
    EscalateRequestFrameProgramSelector {
        name: name.to_string(),
        pass: 0,
        chooses,
        candidates,
    }
}

fn the_source_image() -> EscalateRequestSelectorChooses {
    EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
        name: "source_image".to_string(),
        element: 0,
    })
}

/// Each delta's choices switch the binding a selector chooses for, as a
/// bloom toggle switches which picture a pass samples, and the target one
/// chooses for, as a card light switches which picture it lights; a choice
/// past a selector's candidates is refused naming the selector.
///
/// Red with the choices unread: every tick samples and draws into each
/// selector's first candidate.
#[test]
fn a_toggle_switches_the_selected_binding() {
    let helper = HelperDeclaringPrograms::of_the_node("toggle_node");
    let _pictures = ["bloomed", "unbloomed", "lit-card", "unlit-card"]
        .map(|surface_id| a_registered_texture(&helper.sandbox, surface_id, SIDE));
    paint_once(&helper, "bloomed", RED);
    paint_once(&helper, "unbloomed", GREEN);
    let kept = helper.declare_ok(a_program(
        "toggles",
        ["bloomed", "unbloomed", "lit-card", "unlit-card"]
            .map(a_surface)
            .to_vec(),
        vec![a_draw_pass(a_draw(
            &helper.invert,
            2,
            Some(0),
            None,
            a_fixed_square(SIDE),
        ))],
        vec![
            a_selector("bloom", the_source_image(), vec![0, 1]),
            a_selector(
                "card_light",
                EscalateRequestSelectorChooses::ColorTarget(0),
                vec![2, 3],
            ),
        ],
    ));

    let mut bloomed_into_the_lit_card = a_delta_of(&kept, 1);
    choosing(&mut bloomed_into_the_lit_card, &kept, "bloom", 0);
    choosing(&mut bloomed_into_the_lit_card, &kept, "card_light", 0);
    helper.tick_ran(&bloomed_into_the_lit_card);
    helper.assert_every_pixel_of_is("lit-card", CYAN_RGBA, "the bloomed red, inverted");

    let mut unbloomed_into_the_unlit_card = a_delta_of(&kept, 2);
    choosing(&mut unbloomed_into_the_unlit_card, &kept, "bloom", 1);
    choosing(&mut unbloomed_into_the_unlit_card, &kept, "card_light", 1);
    helper.tick_ran(&unbloomed_into_the_unlit_card);
    helper.assert_every_pixel_of_is("unlit-card", MAGENTA_RGBA, "the unbloomed green, inverted");
    helper.assert_every_pixel_of_is(
        "lit-card",
        CYAN_RGBA,
        "the card the tick did not choose keeps what the earlier tick drew",
    );

    let mut past_the_candidates = a_delta_of(&kept, 3);
    choosing(&mut past_the_candidates, &kept, "bloom", 2);
    let refused = helper.tick(&past_the_candidates);
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::SelectorChoicePastItsCandidates),
            0
        )
    );
}

/// Every candidate of a selector is checked at declare against what the
/// binding or target it chooses for takes, not only its first: a texture the
/// engine holds that is not created to be sampled, as a later candidate of a
/// sampled binding, is refused naming the selector and the candidate.
///
/// Red with only the first candidate checked: the declaration is kept, and
/// the tick choosing the later candidate binds a texture no shader may
/// sample.
#[test]
fn every_candidate_of_a_selector_is_checked_against_its_binding_at_declare() {
    let helper = HelperDeclaringPrograms::of_the_node("candidate_node");
    let _pictures = ["candidate-source", "candidate-target"]
        .map(|surface_id| a_registered_texture(&helper.sandbox, surface_id, SIDE));
    let refusal = helper
        .declare(a_program(
            "candidates",
            vec![
                a_surface("candidate-source"),
                EscalateRequestFrameProgramResource::Transient(
                    EscalateRequestTextureHeldByTheEngine {
                        name: "drawn only".to_string(),
                        shape: EscalateRequestTextureShapeDeclared {
                            extent_rule: a_fixed_square(SIDE),
                            format: "rgba8_unorm".to_string(),
                            usage: vec!["render_attachment".to_string()],
                        },
                    },
                ),
                a_surface("candidate-target"),
            ],
            vec![a_draw_pass(a_draw(
                &helper.invert,
                2,
                Some(0),
                None,
                a_fixed_square(SIDE),
            ))],
            vec![a_selector("bloom", the_source_image(), vec![0, 1])],
        ))
        .expect_err("a candidate the binding cannot sample is refused");
    assert!(
        refusal.contains(
            "selector `bloom` names resource 1 as a candidate, which is a rgba8_unorm texture \
             not created to be sampled, which the sampled binding it chooses for samples"
        ),
        "the refusal names the selector and the candidate: {refusal}"
    );
    assert_eq!(
        helper
            .registry
            .frame_programs_of_the_helper()
            .programs_kept(),
        0
    );
}

/// A frame program of the temporal history `history`, whose current view it
/// paints `color` into, named `program` or a one-shot.
fn painting_the_history(
    helper: &HelperDeclaringPrograms,
    program: Option<&str>,
    history: &str,
    color: [f32; 4],
) -> EscalateRequestDeclareFrameProgram {
    let mut request = a_program(
        program.unwrap_or("unused"),
        vec![EscalateRequestFrameProgramResource::History(
            EscalateRequestTemporalHistoryView {
                name: history.to_string(),
                shape: EscalateRequestTextureShapeDeclared {
                    extent_rule: a_fixed_square(SIDE),
                    format: "rgba8_unorm".to_string(),
                    usage: vec![
                        "render_attachment".to_string(),
                        "texture_binding".to_string(),
                    ],
                },
                view: EscalateRequestHistoryView::Current,
            },
        )],
        vec![a_draw_pass(a_draw(
            &helper.paint,
            0,
            None,
            Some(color),
            a_fixed_square(SIDE),
        ))],
        Vec::new(),
    );
    request.program = program.map(str::to_string);
    request
}

/// A retained program and a one-shot of one helper never share a name the
/// engine holds textures under, whichever declares it first: a retained
/// program naming a one-shot's temporal history is refused naming it, and
/// a one-shot naming a retained program's is refused naming it, so the
/// retained program's re-declaration never lets go of what a one-shot
/// reads.
///
/// Red with the names unchecked: the retained program is declared over the
/// one-shot's history, and its re-declaration without it lets the history
/// go.
#[test]
fn a_retained_program_and_a_one_shot_never_share_a_name() {
    let helper = HelperDeclaringPrograms::of_the_node("shared_name_node");
    let one_shot = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(painting_the_history(
            &helper,
            None,
            "one-shot trail",
            RED,
        )),
    );
    assert!(matches!(one_shot, EscalateResponse::Ok(_)), "{one_shot:?}");

    let refusal = helper
        .declare(painting_the_history(
            &helper,
            Some("trail keeper"),
            "one-shot trail",
            GREEN,
        ))
        .expect_err("a retained program naming a one-shot's history is refused");
    assert!(
        refusal.contains(
            "`one-shot trail` names textures the engine holds for a one-shot of this node"
        ),
        "{refusal}"
    );

    let kept = helper.declare_ok(painting_the_history(
        &helper,
        Some("trail keeper"),
        "kept trail",
        GREEN,
    ));
    helper.tick_ran(&a_delta_of(&kept, 1));
    let one_shot = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(painting_the_history(
            &helper,
            None,
            "kept trail",
            RED,
        )),
    );
    let EscalateResponse::Err(refused) = one_shot else {
        panic!("a one-shot naming a retained program's history is refused: {one_shot:?}");
    };
    assert!(
        refused
            .message
            .contains("`kept trail` names textures a retained frame program of this node holds"),
        "{}",
        refused.message
    );
}

/// A re-declaration waiting to be installed holds the names it declares from
/// the moment it is declared: a one-shot naming a history only the pending
/// declaration names is refused, before any delta installs it.
///
/// Red with the names noted only as a declaration is installed: the one-shot
/// takes the history the pending declaration will hold.
#[test]
fn a_pending_re_declaration_holds_its_names_before_it_is_installed() {
    let helper = HelperDeclaringPrograms::of_the_node("pending_name_node");
    let kept = helper.declare_ok(painting_the_history(
        &helper,
        Some("trail keeper"),
        "kept trail",
        GREEN,
    ));
    helper.tick_ran(&a_delta_of(&kept, 1));
    let pending = helper.declare_ok(painting_the_history(
        &helper,
        Some("trail keeper"),
        "pending trail",
        GREEN,
    ));
    assert_eq!(
        pending.epoch,
        kept.epoch + 1,
        "the re-declaration waits to be installed"
    );

    let one_shot = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(painting_the_history(
            &helper,
            None,
            "pending trail",
            RED,
        )),
    );
    let EscalateResponse::Err(refused) = one_shot else {
        panic!("a one-shot naming a pending declaration's history is refused: {one_shot:?}");
    };
    assert!(
        refused
            .message
            .contains("`pending trail` names textures a retained frame program of this node holds"),
        "{}",
        refused.message
    );
}

/// A tick refused as it runs names the pass that refused it: here a
/// mip-chain fill of a texture of one level, which only its tick resolves.
///
/// Red with the run's refusal naming no pass: the answer names the
/// sentinel.
#[test]
fn a_run_refused_names_the_pass_that_refused_it() {
    let helper = HelperDeclaringPrograms::of_the_node("run_refused_node");
    let _target = a_registered_texture(&helper.sandbox, "run-refused-target", SIDE);
    let kept = helper.declare_ok(a_program(
        "run refused",
        vec![a_surface("run-refused-target")],
        vec![
            a_draw_pass(a_draw(
                &helper.paint,
                0,
                None,
                Some(RED),
                a_fixed_square(SIDE),
            )),
            EscalateRequestPass::FillMipChain(EscalateRequestFillMipChainPass {
                name: None,
                resource: 0,
                enable_bit: None,
            }),
        ],
        Vec::new(),
    ));
    let refused = helper.tick(&a_delta_of(&kept, 1));
    assert_eq!(refused.outcome(), Some(FrameProgramTickOutcome::Refused));
    assert_eq!(
        (refusal_of(&refused), refused.refused_pass),
        (Some(FrameProgramTickRefusal::RunRefused), 1)
    );
}
