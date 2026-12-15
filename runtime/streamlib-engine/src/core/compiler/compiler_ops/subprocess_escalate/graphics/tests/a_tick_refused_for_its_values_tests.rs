// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A tick refused for the values it hands a resolved list: values for a pass
//! the list does not hold, or of a kind the pass does not take, are refused
//! before the tick is numbered; a uniform buffer the kernel does not declare
//! at a binding, or one filled twice, is refused before anything is
//! submitted.

use std::collections::HashMap;

use super::super::super::pass_lists::{
    DispatchValuesForOneTick, DrawValuesForOneTick, FrameProgramResolved, FrameProgramTick,
    PassValuesForOneTick, handle_one_tick,
};
use super::a_resolved_list_runs_ticks_with_new_values_tests::{
    a_tick_handing_the_first_draw, a_tick_handing_the_first_pass, a_uniform_color_draw_resolved,
    register_the_uniform_color_kernel,
};
use super::geometry_buffer_draw_tests::registered_color_target;
use super::*;
use crate::core::context::pass_declaration::UniformBufferFill;

/// The number of the batch the tick `tick` of `resolved` is answered under.
fn batch_number_of_a_tick_run(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    resolved: &mut FrameProgramResolved,
    tick: &FrameProgramTick,
) -> u64 {
    match handle_one_tick(sandbox, registry, "run".to_string(), resolved, tick) {
        EscalateResponse::Ok(ok) => ok.batch_number.expect("a tick's reply carries its number"),
        other => panic!("the tick was refused: {other:?}"),
    }
}

/// Values for a pass past the end of the list are refused naming it, and the
/// tick after is numbered the next batch after the tick before, so the
/// refused tick was numbered nothing.
///
/// Mental-revert: checking the values only as each pass is declared numbers
/// the refused tick, and the tick after skips a batch.
#[test]
fn values_for_a_pass_the_list_does_not_hold_are_refused_before_the_tick_is_numbered() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("values_for_a_pass_the_list_does_not_hold: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, _) = register_the_uniform_color_kernel(&sandbox, &registry);
    let _target = registered_color_target(&sandbox, "past-the-passes-target");
    let mut resolved = a_uniform_color_draw_resolved(
        &sandbox,
        &registry,
        &kernel_id,
        "past-the-passes-target",
        [0.2, 0.0, 0.0, 1.0],
    );
    let before = batch_number_of_a_tick_run(
        &sandbox,
        &registry,
        &mut resolved,
        &FrameProgramTick::default(),
    );

    let refusal = refusal_message(handle_one_tick(
        &sandbox,
        &registry,
        "past-the-passes".to_string(),
        &mut resolved,
        &FrameProgramTick {
            frame_number: None,
            values_by_pass: HashMap::from([(
                3,
                PassValuesForOneTick::Draw(DrawValuesForOneTick::default()),
            )]),
        },
    ));
    assert!(
        refusal.contains("the tick hands values to pass 3, and the list holds 1 pass(es)"),
        "the tick is refused naming the pass past the list: {refusal}"
    );

    let after = batch_number_of_a_tick_run(
        &sandbox,
        &registry,
        &mut resolved,
        &FrameProgramTick::default(),
    );
    assert_eq!(after, before + 1, "the refused tick was numbered no batch");
}

/// The values of a dispatch handed to a draw are refused naming both kinds,
/// and the refused tick is numbered no batch.
///
/// Mental-revert: reading a draw's values out of whatever the tick hands it
/// draws the tick with the values it was resolved with and answers Ok.
#[test]
fn the_values_of_a_dispatch_handed_to_a_draw_are_refused_naming_both_kinds() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("the_values_of_a_dispatch_handed_to_a_draw: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, _) = register_the_uniform_color_kernel(&sandbox, &registry);
    let _target = registered_color_target(&sandbox, "kind-mismatch-target");
    let mut resolved = a_uniform_color_draw_resolved(
        &sandbox,
        &registry,
        &kernel_id,
        "kind-mismatch-target",
        [0.2, 0.0, 0.0, 1.0],
    );
    let before = batch_number_of_a_tick_run(
        &sandbox,
        &registry,
        &mut resolved,
        &FrameProgramTick::default(),
    );

    let refusal = refusal_message(handle_one_tick(
        &sandbox,
        &registry,
        "kind-mismatch".to_string(),
        &mut resolved,
        &a_tick_handing_the_first_pass(PassValuesForOneTick::Dispatch(DispatchValuesForOneTick {
            group_count: Some([1, 1, 1]),
            ..DispatchValuesForOneTick::default()
        })),
    ));
    assert!(
        refusal.contains("the tick hands pass 0, a draw, the values of a dispatch"),
        "the tick is refused naming both kinds: {refusal}"
    );

    let after = batch_number_of_a_tick_run(
        &sandbox,
        &registry,
        &mut resolved,
        &FrameProgramTick::default(),
    );
    assert_eq!(after, before + 1, "the refused tick was numbered no batch");
}

/// A tick filling a uniform buffer at a binding the kernel declares none at
/// is refused naming the binding and the uniform buffers the kernel
/// declares; one filling the same binding twice is refused naming it.
///
/// Mental-revert: filling only the bindings the draw was resolved with, and
/// skipping any other, draws the tick with the resolved bytes and answers Ok.
#[test]
fn a_tick_filling_an_undeclared_or_the_same_uniform_buffer_twice_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_tick_filling_an_undeclared_uniform_buffer: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, binding) = register_the_uniform_color_kernel(&sandbox, &registry);
    let _target = registered_color_target(&sandbox, "uniform-refusal-target");
    let mut resolved = a_uniform_color_draw_resolved(
        &sandbox,
        &registry,
        &kernel_id,
        "uniform-refusal-target",
        [0.2, 0.0, 0.0, 1.0],
    );
    let filled = |binding: u32| UniformBufferFill {
        binding,
        bytes: vec![0; 16],
    };
    let mut refusal_of = |uniform_buffers: Vec<UniformBufferFill>| {
        refusal_message(handle_one_tick(
            &sandbox,
            &registry,
            "uniform-refusal".to_string(),
            &mut resolved,
            &a_tick_handing_the_first_draw(DrawValuesForOneTick {
                uniform_buffers,
                ..DrawValuesForOneTick::default()
            }),
        ))
    };

    let undeclared = refusal_of(vec![filled(binding + 7)]);
    assert!(
        undeclared.contains(&format!(
            "the uniform buffer at binding {} is not one this kernel declares; it declares \
             `shade`",
            binding + 7
        )),
        "the tick is refused naming the binding and those declared: {undeclared}"
    );
    let twice = refusal_of(vec![filled(binding), filled(binding)]);
    assert!(
        twice.contains(&format!(
            "the uniform buffer at binding {binding} was filled twice"
        )),
        "the tick is refused naming the binding filled twice: {twice}"
    );
}
