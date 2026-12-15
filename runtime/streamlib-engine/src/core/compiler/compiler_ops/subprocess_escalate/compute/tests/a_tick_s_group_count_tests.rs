// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A dispatch resolved once runs a tick with the group counts the tick hands
//! it in place of those it was resolved with.

use std::collections::HashMap;

use super::super::super::pass_lists::{
    DispatchValuesForOneTick, FrameProgramTick, PassValuesForOneTick, handle_one_tick,
    resolve_a_frame_program,
};
use super::dispatch_under_test::run_passes_of;
use super::*;

/// A dispatch resolved with one group of 8×8 invocations, which brightens
/// only the corner of a 64² texture, brightens all of it on a tick handing
/// it 8×8 groups.
///
/// Mental-revert: a tick dispatching the group counts its pass was resolved
/// with brightens only the corner, and the rest of the texture holds what it
/// held before.
#[test]
fn a_tick_s_group_counts_dispatch_in_place_of_those_resolved() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_tick_s_group_counts_dispatch_in_place_of_those_resolved: no GPU — skipping");
        return;
    };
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
        run_passes_of("group-count".to_string(), vec![dispatch]),
    )
    .expect("the list resolves");

    let answered = handle_one_tick(
        &sandbox,
        &registry,
        "group-count".to_string(),
        &mut resolved,
        &FrameProgramTick {
            frame_number: None,
            values_by_pass: HashMap::from([(
                0,
                PassValuesForOneTick::Dispatch(DispatchValuesForOneTick {
                    group_count: Some([8, 8, 1]),
                    ..DispatchValuesForOneTick::default()
                }),
            )]),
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
