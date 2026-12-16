// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A frame program declared over a real device: a per-frame slot naming a
//! value its kernel does not declare is refused naming it, a one-shot draws
//! into the first candidate of the selector choosing its target, and what
//! the program declares is recorded on the program resolved.

use super::super::super::pass_lists::{
    PerFrameSlotsOfOneDraw, PerFrameSlotsOfOnePass, PerFrameUniformBufferOfOneDraw,
    TemporalHistoryFallback, WhenNeverWritten, resolve_a_frame_program,
};
use super::a_resolved_list_runs_ticks_with_new_values_tests::{
    SIDE, assert_every_pixel_is, bytes_of_the_color, register_the_uniform_color_kernel, the_list_of,
};
use super::geometry_buffer_draw_tests::registered_color_target;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDeclareFrameProgram, EscalateRequestDrawPassSlots,
    EscalateRequestDrawPassUniformBuffer, EscalateRequestExtent, EscalateRequestExtentRule,
    EscalateRequestFrameProgramResource, EscalateRequestFrameProgramSelector,
    EscalateRequestHistoryView, EscalateRequestHistoryWhenNeverWritten, EscalateRequestPass,
    EscalateRequestPerFrameUniformBuffer, EscalateRequestSelectorChooses,
    EscalateRequestTemporalHistoryView, EscalateRequestTextureShapeDeclared, PerFrameValueNumber,
};
use crate::core::context::pass_declaration::ClearValue;

/// The uniform buffer `name` of a draw, read per frame from the value
/// numbered `value`.
fn a_uniform_buffer_reading(name: &str, value: u32) -> EscalateRequestPerFrameUniformBuffer {
    EscalateRequestPerFrameUniformBuffer {
        name: name.to_string(),
        per_frame_value_number: PerFrameValueNumber(value),
        patched_at_offsets: None,
    }
}

/// A one-shot of one draw painting `color` from its uniform buffer `shade`
/// into `target`, its draw's per-frame values `slots`.
fn a_uniform_color_one_shot(
    kernel_id: &str,
    target: &str,
    color: [f32; 4],
    slots: EscalateRequestDrawPassSlots,
) -> EscalateRequestDeclareFrameProgram {
    let mut run = make_run_req("uniform-color-one-shot", kernel_id, target);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run.uniform_buffers = vec![EscalateRequestDrawPassUniformBuffer {
        name: "shade".to_string(),
        bytes_hex: hex_of(&bytes_of_the_color(color)),
    }];
    let mut one_shot = the_list_of(batch_of_one(run));
    let EscalateRequestPass::Draw(draw) = &mut one_shot.passes[0] else {
        unreachable!("the one-shot's pass is its draw")
    };
    draw.slots = slots;
    one_shot
}

/// A per-frame slot naming a uniform buffer the kernel does not declare is
/// refused naming the uniform buffer and those the kernel declares; one
/// naming push constants of a kernel that declares none is refused naming
/// the kernel; and a uniform buffer given two slots is refused naming it.
///
/// Mental-revert: dropping the check accepts the declaration, and a retained
/// program's later tick fills a binding the shaders never read.
#[test]
fn a_slot_naming_a_value_the_kernel_does_not_declare_is_refused_naming_it() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, _) = register_the_uniform_color_kernel(&sandbox, &registry);
    let _target = registered_color_target(&sandbox, "undeclared-slot-target");

    let uniform_buffer_refused = refusal_message(answered(
        &sandbox,
        &registry,
        EscalateRequest::DeclareFrameProgram(a_uniform_color_one_shot(
            &kernel_id,
            "undeclared-slot-target",
            [0.2, 0.0, 0.0, 1.0],
            EscalateRequestDrawPassSlots {
                uniform_buffers: vec![a_uniform_buffer_reading("tint", 0)],
                ..EscalateRequestDrawPassSlots::default()
            },
        )),
    ));
    let push_constants_refused = refusal_message(answered(
        &sandbox,
        &registry,
        EscalateRequest::DeclareFrameProgram(a_uniform_color_one_shot(
            &kernel_id,
            "undeclared-slot-target",
            [0.2, 0.0, 0.0, 1.0],
            EscalateRequestDrawPassSlots {
                push_constants: Some(PerFrameValueNumber(0)),
                ..EscalateRequestDrawPassSlots::default()
            },
        )),
    ));

    let uniform_buffer_named_twice = refusal_message(answered(
        &sandbox,
        &registry,
        EscalateRequest::DeclareFrameProgram(a_uniform_color_one_shot(
            &kernel_id,
            "undeclared-slot-target",
            [0.2, 0.0, 0.0, 1.0],
            EscalateRequestDrawPassSlots {
                uniform_buffers: vec![
                    a_uniform_buffer_reading("shade", 0),
                    a_uniform_buffer_reading("shade", 1),
                ],
                ..EscalateRequestDrawPassSlots::default()
            },
        )),
    ));

    assert_eq!(
        uniform_buffer_refused,
        "declare_frame_program failed: GPU operation failed: the per-frame slot of uniform \
         buffer `tint` is not one this kernel declares; it declares `shade`"
    );
    assert_eq!(
        push_constants_refused,
        format!(
            "declare_frame_program failed: GPU operation failed: a per-frame slot names the push \
             constants of kernel {kernel_id:?}, which declares none"
        )
    );
    assert_eq!(
        uniform_buffer_named_twice,
        "declare_frame_program failed: GPU operation failed: uniform buffer `shade` has two \
         per-frame slots; a draw names each once"
    );
}

/// A one-shot whose selector chooses its draw's color target draws into the
/// selector's first candidate, not the target the draw named.
///
/// Mental-revert: leaving the target at the resource the draw named paints
/// the second target and leaves the first as it was.
#[test]
fn a_one_shot_draws_into_the_first_candidate_of_the_selector_choosing_its_target() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, _) = register_the_uniform_color_kernel(&sandbox, &registry);
    let named = registered_color_target(&sandbox, "the-target-the-draw-names");
    let chosen = registered_color_target(&sandbox, "the-first-candidate");
    let mut one_shot = a_uniform_color_one_shot(
        &kernel_id,
        "the-target-the-draw-names",
        [0.0, 1.0, 0.0, 1.0],
        EscalateRequestDrawPassSlots::default(),
    );
    one_shot
        .resources
        .push(EscalateRequestFrameProgramResource::SurfaceId(
            "the-first-candidate".to_string(),
        ));
    one_shot.selectors = vec![EscalateRequestFrameProgramSelector {
        name: "picture".to_string(),
        pass: 0,
        chooses: EscalateRequestSelectorChooses::ColorTarget(0),
        candidates: vec![1, 0],
    }];
    // Every pixel of the named target starts red, so a draw landing there
    // shows.
    let mut paint_red = make_run_req("paint-red", &kernel_id, "the-target-the-draw-names");
    paint_red.extent_width = SIDE;
    paint_red.extent_height = SIDE;
    paint_red.uniform_buffers = vec![EscalateRequestDrawPassUniformBuffer {
        name: "shade".to_string(),
        bytes_hex: hex_of(&bytes_of_the_color([1.0, 0.0, 0.0, 1.0])),
    }];
    run_and_assert_ok(&sandbox, &registry, batch_of_one(paint_red));

    run_and_assert_ok(
        &sandbox,
        &registry,
        EscalateRequest::DeclareFrameProgram(one_shot),
    );

    assert_every_pixel_is(
        &sandbox,
        chosen.texture(),
        [0, 255, 0, 255],
        "the draw paints the selector's first candidate",
    );
    assert_every_pixel_is(
        &sandbox,
        named.texture(),
        [255, 0, 0, 255],
        "the target the draw named keeps what it held",
    );
}

/// Answer `request`, which must be answered Ok.
fn run_and_assert_ok(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    request: EscalateRequest,
) {
    let response = answered(sandbox, registry, request);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the declaration was refused: {response:?}"
    );
}

/// A one-shot resolved records each pass's enable bit and per-frame slots,
/// each uniform buffer by its binding, each selector and each history
/// fallback, as the program declares them.
///
/// Mental-revert: dropping a pass's slots once they are checked resolves the
/// draw with no per-frame values, and a retained program could take none.
#[test]
fn a_one_shot_resolved_records_what_its_program_declares() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, shade_binding) = register_the_uniform_color_kernel(&sandbox, &registry);
    let _target = registered_color_target(&sandbox, "recorded-target");
    let mut one_shot = a_uniform_color_one_shot(
        &kernel_id,
        "recorded-target",
        [0.2, 0.0, 0.0, 1.0],
        EscalateRequestDrawPassSlots {
            push_constants: None,
            uniform_buffers: vec![a_uniform_buffer_reading("shade", 0)],
            draw_counts: Some(PerFrameValueNumber(1)),
            viewport_scissor: None,
        },
    );
    let EscalateRequestPass::Draw(draw) = &mut one_shot.passes[0] else {
        unreachable!("the one-shot's pass is its draw")
    };
    draw.enable_bit = Some(9);
    one_shot
        .resources
        .push(EscalateRequestFrameProgramResource::History(
            EscalateRequestTemporalHistoryView {
                name: "trail".to_string(),
                shape: EscalateRequestTextureShapeDeclared {
                    extent_rule: EscalateRequestExtentRule::Fixed(EscalateRequestExtent {
                        width: SIDE,
                        height: SIDE,
                    }),
                    format: "rgba8_unorm".to_string(),
                    usage: vec!["texture_binding".to_string()],
                },
                view: EscalateRequestHistoryView::Previous {
                    when_never_written: Some(EscalateRequestHistoryWhenNeverWritten::Clear(vec![
                        0.5, 0.5, 0.5, 1.0,
                    ])),
                },
            },
        ));
    one_shot.selectors = vec![EscalateRequestFrameProgramSelector {
        name: "picture".to_string(),
        pass: 0,
        chooses: EscalateRequestSelectorChooses::ColorTarget(0),
        candidates: vec![0],
    }];

    let resolved =
        resolve_a_frame_program(&sandbox, &registry, one_shot).expect("the one-shot resolves");

    let (pass_name, enable_bit, slots) = (
        resolved.passes[0].name.as_str(),
        resolved.passes[0].enable_bit,
        &resolved.passes[0].slots,
    );
    assert_eq!((pass_name, enable_bit), ("", Some(9)));
    assert_eq!(
        slots,
        &PerFrameSlotsOfOnePass::Draw(PerFrameSlotsOfOneDraw {
            push_constants: None,
            uniform_buffers: vec![PerFrameUniformBufferOfOneDraw {
                binding: shade_binding,
                per_frame_value_number: PerFrameValueNumber(0),
                patched_at_offsets: None,
            }],
            draw_counts: Some(PerFrameValueNumber(1)),
            viewport_scissor: None,
        })
    );
    assert_eq!(
        resolved
            .selectors
            .iter()
            .map(|selector| (selector.name.as_str(), selector.candidates()))
            .collect::<Vec<_>>(),
        vec![("picture", vec![0])]
    );
    assert_eq!(
        resolved.history_fallbacks,
        vec![TemporalHistoryFallback {
            resource: 1,
            history: "trail".to_string(),
            when_never_written: WhenNeverWritten::Clear(ClearValue::Color([0.5, 0.5, 0.5, 1.0])),
        }]
    );
}
