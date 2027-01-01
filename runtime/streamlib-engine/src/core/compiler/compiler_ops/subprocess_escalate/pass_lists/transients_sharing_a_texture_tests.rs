// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which transients of a program are held in one texture, as its declaration
//! decides it.

use super::frame_program_declared::declared_frame_program_of;
use super::frame_program_declared_tests::{a_color_shape, a_one_shot, fixed};
use super::resources_of_a_list::ResourceDeclared;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGraphicsBindingKind, EscalateRequestDeclareFrameProgram, EscalateRequestDrawPass,
    EscalateRequestDrawPassBinding, EscalateRequestDrawPassDraw, EscalateRequestDrawPassDrawKind,
    EscalateRequestExtentRule, EscalateRequestFrameProgramResource,
    EscalateRequestFrameProgramSelector, EscalateRequestPass, EscalateRequestPassTarget,
    EscalateRequestSelectedBinding, EscalateRequestSelectorChooses, EscalateRequestTargetLoadOp,
    EscalateRequestTargetStoreOp, EscalateRequestTextureHeldByTheEngine,
};
use crate::core::context::HeldForThePassListsAs;

fn a_transient_by(
    name: &str,
    extent_rule: EscalateRequestExtentRule,
) -> EscalateRequestFrameProgramResource {
    EscalateRequestFrameProgramResource::Transient(EscalateRequestTextureHeldByTheEngine {
        name: name.to_string(),
        shape: a_color_shape(extent_rule),
    })
}

/// A 64x32 color transient called `name`.
fn a_transient(name: &str) -> EscalateRequestFrameProgramResource {
    a_transient_by(name, fixed(64, 32))
}

/// A draw into the resource at `target`, cleared first, over 64x32, sampling
/// the one at `source`.
fn a_draw(target: u32, source: Option<u32>) -> EscalateRequestDrawPass {
    EscalateRequestDrawPass {
        draws: Vec::new(),
        name: Some(format!("draw into {target}")),
        kernel_id: "a kernel no test resolves".to_string(),
        bindings: source
            .map(|resource| EscalateRequestDrawPassBinding {
                kind: EscalateGraphicsBindingKind::SampledTexture,
                name: "source".to_string(),
                resource,
                element: 0,
            })
            .into_iter()
            .collect(),
        color_targets: vec![EscalateRequestPassTarget {
            resource: target,
            mip_level: 0,
            array_layer: 0,
            load: EscalateRequestTargetLoadOp::Clear,
            clear_value: None,
            store: EscalateRequestTargetStoreOp::Store,
        }],
        depth_target: None,
        shading_rates: None,
        vertex_buffers: Vec::new(),
        index_buffer: None,
        index_ranges: None,
        draw: EscalateRequestDrawPassDraw {
            first_index: 0,
            first_instance: 0,
            first_vertex: 0,
            index_count: 0,
            instance_count: 1,
            kind: EscalateRequestDrawPassDrawKind::Draw,
            vertex_count: 3,
            vertex_offset: 0,
            first_range: 0,
            range_count: 0,
        },
        render_area: fixed(64, 32),
        push_constants_hex: String::new(),
        uniform_buffers: Vec::new(),
        scissor: None,
        viewport: None,
        enable_bit: None,
        slots: Default::default(),
    }
}

/// The draws of a chain: one into the first of four resources, and one into
/// each of the others sampling the one before it.
fn a_chain_of_draws() -> Vec<EscalateRequestDrawPass> {
    vec![
        a_draw(0, None),
        a_draw(1, Some(0)),
        a_draw(2, Some(1)),
        a_draw(3, Some(2)),
    ]
}

/// The transients the chain draws through.
fn the_transients_of_a_chain() -> Vec<EscalateRequestFrameProgramResource> {
    ["first", "second", "third", "fourth"]
        .map(a_transient)
        .to_vec()
}

/// A retained program of `resources` and `draws`.
fn a_program(
    resources: Vec<EscalateRequestFrameProgramResource>,
    draws: Vec<EscalateRequestDrawPass>,
) -> EscalateRequestDeclareFrameProgram {
    let mut request = a_one_shot(
        resources,
        draws
            .into_iter()
            .map(|draw| EscalateRequestPass::Draw(Box::new(draw)))
            .collect(),
    );
    request.program = Some("chain".to_string());
    request
}

/// The name each transient of `request` is held under, in its order.
#[track_caller]
fn held_under(request: EscalateRequestDeclareFrameProgram) -> Vec<String> {
    declared_frame_program_of(request)
        .unwrap_or_else(|refusal| panic!("the program is declared: {refusal}"))
        .resources
        .into_iter()
        .filter_map(|resource| match resource {
            ResourceDeclared::Transient { held_under, .. } => Some(held_under),
            _ => None,
        })
        .collect()
}

/// The names of the transients of `request` held in textures the nodes of the
/// project share, in its order.
#[track_caller]
fn shared_with_the_project(request: EscalateRequestDeclareFrameProgram) -> Vec<String> {
    declared_frame_program_of(request)
        .unwrap_or_else(|refusal| panic!("the program is declared: {refusal}"))
        .resources
        .into_iter()
        .filter_map(|resource| match resource {
            ResourceDeclared::Transient {
                name,
                held_as: HeldForThePassListsAs::TransientOfTheProject,
                ..
            } => Some(name),
            _ => None,
        })
        .collect()
}

/// Of a chain of draws each sampling the one before, every other transient
/// is held in one texture: the one a draw samples and the one it draws into
/// never are. A one-shot holds each in its own.
///
/// Red with a texture free from the last pass naming it on: a draw samples
/// the texture it draws into.
#[test]
fn a_chain_of_draws_is_held_in_two_textures() {
    let request = a_program(the_transients_of_a_chain(), a_chain_of_draws());
    let mut one_shot = request.clone();
    one_shot.program = None;

    assert_eq!(held_under(request), ["first", "second", "first", "second"]);
    assert_eq!(held_under(one_shot), ["first", "second", "third", "fourth"]);
}

/// A transient that could read what an earlier frame left, or that is not of
/// the shape of the one before it, keeps a texture of its own: one whose
/// first draw keeps what it held, renders over a part of it or may not run
/// when a later pass naming it does, and one of another size. Of these the
/// first three are kept from the other nodes of the project too.
///
/// Red with each condition left out: the third transient is held in the
/// first one's texture and shows it. Red with every transient shared with the
/// project: the third shows what another node drew.
#[test]
fn a_transient_a_frame_may_not_draw_whole_first_keeps_a_texture_of_its_own() {
    let mut loaded = a_chain_of_draws();
    loaded[2].color_targets[0].load = EscalateRequestTargetLoadOp::Load;
    let mut in_part = a_chain_of_draws();
    in_part[2].render_area = fixed(32, 32);
    let mut not_always_run = a_chain_of_draws();
    not_always_run[2].enable_bit = Some(0);
    for (why, draws) in [
        ("loaded", loaded),
        ("drawn in part", in_part),
        ("not always run", not_always_run),
    ] {
        let request = a_program(the_transients_of_a_chain(), draws);
        assert_eq!(
            shared_with_the_project(request.clone()),
            ["first", "second", "fourth"],
            "{why}"
        );
        assert_eq!(
            held_under(request),
            ["first", "second", "third", "first"],
            "{why}"
        );
    }

    let mut another_size = the_transients_of_a_chain();
    another_size[2] = a_transient_by("third", fixed(32, 32));
    let mut draws = a_chain_of_draws();
    draws[2].render_area = fixed(32, 32);
    assert_eq!(
        held_under(a_program(another_size, draws)),
        ["first", "second", "third", "first"]
    );
}

/// A transient whose first draw and every pass naming it run by one enable
/// bit is held in an earlier one's texture.
#[test]
fn a_transient_whose_passes_all_run_by_one_enable_bit_shares_a_texture() {
    let mut draws = a_chain_of_draws();
    draws[2].enable_bit = Some(0);
    draws[3].enable_bit = Some(0);

    assert_eq!(
        held_under(a_program(the_transients_of_a_chain(), draws)),
        ["first", "second", "first", "second"]
    );
}

/// A transient a selector may choose is needed until the selector's pass,
/// whichever candidate its pass names.
///
/// Red with the candidates past the first left out: the third transient is
/// held in the texture the last draw may sample the first one from.
#[test]
fn a_transient_a_selector_may_choose_is_needed_until_its_pass() {
    let mut request = a_program(the_transients_of_a_chain(), a_chain_of_draws());
    request.selectors = vec![EscalateRequestFrameProgramSelector {
        name: "source of the last".to_string(),
        pass: 3,
        chooses: EscalateRequestSelectorChooses::Binding(EscalateRequestSelectedBinding {
            name: "source".to_string(),
            element: 0,
        }),
        candidates: vec![2, 0],
    }];

    assert_eq!(held_under(request), ["first", "second", "third", "second"]);
}
