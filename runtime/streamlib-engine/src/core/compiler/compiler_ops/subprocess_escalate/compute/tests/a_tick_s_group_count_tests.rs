// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A dispatch resolved once runs a tick with the group counts the tick hands
//! it in place of those it was resolved with.

use super::super::super::pass_lists::{
    DispatchValuesForOneTick, FrameProgramTick, PassValuesForOneTick, handle_one_tick,
    resolve_a_frame_program,
};
use super::dispatch_under_test::frame_program_of;
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestPass;

/// A dispatch resolved with one group of 8×8 invocations, which brightens
/// only the corner of a 64² texture, brightens all of it on a tick handing
/// it 8×8 groups.
///
/// Mental-revert: a tick dispatching the group counts its pass was resolved
/// with brightens only the corner, and the rest of the texture holds what it
/// held before.
#[test]
fn a_tick_s_group_counts_dispatch_in_place_of_those_resolved() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let brighten = register_slang_kernel(&sandbox, BRIGHTEN_SLANG);
    let held = seeded_chain_textures(&sandbox, ["group-count-source", "group-count-output"]);
    let mut dispatch = batched_dispatch(
        &brighten,
        ("unbrightened_image", "group-count-source"),
        ("brightened_image", "group-count-output"),
    );
    dispatch.group_count_x = 1;
    dispatch.group_count_y = 1;
    let mut resolved = resolve_a_frame_program(
        &sandbox,
        &registry,
        frame_program_of("group-count".to_string(), vec![dispatch]),
    )
    .expect("the list resolves");

    let answered = handle_one_tick(
        &sandbox,
        &registry,
        "group-count".to_string(),
        &mut resolved,
        FrameProgramTick {
            frame_number: None,
            values_by_pass: vec![Some(PassValuesForOneTick::Dispatch(
                DispatchValuesForOneTick {
                    group_count: Some([8, 8, 1]),
                    ..DispatchValuesForOneTick::default()
                },
            ))],
            ..FrameProgramTick::default()
        },
    );
    assert!(
        matches!(answered, EscalateResponse::Ok(_)),
        "the tick was refused: {answered:?}"
    );
    let pixels = read_back_rgba8(
        &sandbox,
        "group-count-output",
        held[1].texture(),
        "group-count-readback",
    );
    assert_every_pixel_is(
        &pixels,
        CHAIN_BRIGHTENED_RGBA,
        "the output of a tick dispatching 8×8 groups",
    );
}

/// A dispatch whose per-frame slot names the push constants of a kernel
/// declaring none is refused naming the kernel.
///
/// Mental-revert: dropping the check accepts the declaration, and a retained
/// program's later tick hands push constants to a kernel with nowhere to
/// put them.
#[test]
fn a_dispatch_slot_naming_push_constants_its_kernel_does_not_declare_is_refused() {
    let sandbox = a_gpu_sandbox();
    let registry = EscalateHandleRegistry::new();
    let brighten = register_slang_kernel(&sandbox, BRIGHTEN_SLANG);
    let _held = seeded_chain_textures(&sandbox, ["slot-source", "slot-output"]);
    let dispatch = batched_dispatch(
        &brighten,
        ("unbrightened_image", "slot-source"),
        ("brightened_image", "slot-output"),
    );
    let mut declaration = frame_program_of("push-constant-slot".to_string(), vec![dispatch]);
    let EscalateRequestPass::Dispatch(wire) = &mut declaration.passes[0] else {
        unreachable!("the one pass is the dispatch")
    };
    wire.slots.push_constants = Some(crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::PerFrameValueNumber(0));

    let refusal = match resolve_a_frame_program(&sandbox, &registry, declaration) {
        Ok(_) => panic!("a push-constant slot on a kernel declaring none was resolved"),
        Err(refusal) => refusal.to_string(),
    };

    assert_eq!(
        refusal,
        format!(
            "GPU operation failed: a per-frame slot names the push constants of kernel \
             {brighten:?}, which declares none"
        )
    );
}
