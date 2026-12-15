// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A list resolved once and run tick after tick: each tick draws with the
//! values it hands a pass in place of those the pass was resolved with, and
//! a draw's geometry is checked again once a refill or a release may have
//! moved it, or once a tick reads it by other counts.

use std::collections::HashMap;

use super::super::super::pass_lists::{
    DrawCountsForOneTick, DrawValuesForOneTick, FrameProgramResolved, FrameProgramTick,
    PassValuesForOneTick, handle_one_tick, resolve_a_frame_program,
};
use super::geometry_buffer_draw_tests::{
    LEFT_HALF_QUAD_INDICES, corner_bytes, index_bytes, indexed_quad_draw_req,
    register_position_attribute_kernel, registered_color_target,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestDrawPassUniformBuffer, EscalateRequestRunPasses,
};
use crate::core::context::pass_declaration::UniformBufferFill;

/// Paints every pixel the red its push constant names, out of 255.
const PAINT_THE_PUSHED_RED_FRAGMENT_SLANG: &str = "\
struct Shade { uint red; };
[[vk::push_constant]] ConstantBuffer<Shade> shade;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(float(shade.red) / 255.0, 0.0, 0.0, 1.0);
}
";

/// Paints every pixel the color its uniform buffer holds.
const PAINT_THE_UNIFORM_COLOR_FRAGMENT_SLANG: &str = "\
cbuffer shade
{
    float4 color;
};
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return color;
}
";

/// The side of the target the tests draw into.
const SIDE: u32 = 64;

/// The list `request` is, as a `run_passes` op carries it.
pub(super) fn the_list_of(request: EscalateRequest) -> EscalateRequestRunPasses {
    let EscalateRequest::RunPasses(list) = request else {
        unreachable!("a list under test is a run_passes op")
    };
    list
}

/// A tick handing pass 0 `values`.
pub(super) fn a_tick_handing_the_first_pass(values: PassValuesForOneTick) -> FrameProgramTick {
    FrameProgramTick {
        frame_number: None,
        values_by_pass: HashMap::from([(0, values)]),
    }
}

/// A tick handing pass 0 of a draw `values`.
pub(super) fn a_tick_handing_the_first_draw(values: DrawValuesForOneTick) -> FrameProgramTick {
    a_tick_handing_the_first_pass(PassValuesForOneTick::Draw(values))
}

/// The bytes of a `float4` uniform buffer holding `color`.
fn bytes_of_the_color(color: [f32; 4]) -> Vec<u8> {
    color
        .iter()
        .flat_map(|channel| channel.to_le_bytes())
        .collect()
}

/// A kernel painting the color of its uniform buffer `shade` and the binding
/// the shaders declare `shade` at.
pub(super) fn register_the_uniform_color_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> (String, u32) {
    let kernel_id = register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang(
            "reg-paint-uniform-color",
            PAINT_THE_UNIFORM_COLOR_FRAGMENT_SLANG,
        ),
    )
    .handle_id;
    let binding = sandbox
        .host_inner()
        .graphics_kernel_by_id(&kernel_id)
        .expect("the kernel is registered")
        .bindings()
        .iter()
        .find(|spec| spec.name.as_deref() == Some("shade"))
        .expect("the shaders declare `shade`")
        .binding;
    (kernel_id, binding)
}

/// A list of one draw painting `color` from its uniform buffer into
/// `target`, resolved.
pub(super) fn a_uniform_color_draw_resolved(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    kernel_id: &str,
    target: &str,
    color: [f32; 4],
) -> FrameProgramResolved {
    let mut run = make_run_req("uniform-color", kernel_id, target);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run.uniform_buffers = vec![EscalateRequestDrawPassUniformBuffer {
        name: "shade".to_string(),
        bytes_hex: hex_of(&bytes_of_the_color(color)),
    }];
    resolve_a_frame_program(sandbox, registry, the_list_of(batch_of_one(run)))
        .expect("the list resolves")
}

/// Asserts every pixel of the `SIDE`² `target` is `expected`, within one
/// step of eight bits.
fn assert_every_pixel_is(
    sandbox: &GpuContextLimitedAccess,
    target: &crate::core::rhi::Texture,
    expected: [u8; 4],
    why: &str,
) {
    let pixels = every_pixel_of(sandbox, target, SIDE);
    for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let off_by = pixel
            .iter()
            .zip(expected)
            .map(|(got, want)| got.abs_diff(want))
            .max();
        assert!(
            off_by <= Some(1),
            "pixel {pixel_index} is {pixel:?}, not {expected:?}: {why}"
        );
    }
}

/// Each tick of a list resolved once draws the red its own push constants
/// name, and a tick handing none draws the red the list was resolved with.
///
/// Mental-revert: a tick drawing with the push constants its pass was
/// resolved with paints the resolved red on every tick.
#[test]
fn a_resolved_list_runs_two_ticks_with_new_push_constants() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_resolved_list_runs_two_ticks_with_new_push_constants: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut paint =
        register_from_slang("reg-paint-pushed-red", PAINT_THE_PUSHED_RED_FRAGMENT_SLANG);
    paint.push_constant_size = 4;
    paint.push_constant_stages = 2;
    let paint_id = register_graphics_kernel_or_panic(&sandbox, &registry, paint).handle_id;
    let target = registered_color_target(&sandbox, "two-ticks-target");
    let mut run = make_run_req("two-ticks", &paint_id, "two-ticks-target");
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run.push_constants_hex = hex_of(&10u32.to_le_bytes());
    let mut resolved = resolve_a_frame_program(&sandbox, &registry, the_list_of(batch_of_one(run)))
        .expect("the list resolves");

    for (tick, pushed_red) in [(0, None), (1, Some(40u32)), (2, Some(200u32))] {
        let values = DrawValuesForOneTick {
            push_constants: pushed_red.map(|red| red.to_le_bytes().to_vec()),
            ..DrawValuesForOneTick::default()
        };
        let answered = handle_one_tick(
            &sandbox,
            &registry,
            format!("tick-{tick}"),
            &mut resolved,
            &a_tick_handing_the_first_draw(values),
        );
        assert!(
            matches!(answered, EscalateResponse::Ok(_)),
            "tick {tick} was refused: {answered:?}"
        );
        let red = pushed_red.unwrap_or(10) as u8;
        assert_every_pixel_is(
            &sandbox,
            target.texture(),
            [red, 0, 0, 255],
            &format!("tick {tick} draws the red it pushed"),
        );
    }
}

/// A tick filling a draw's uniform buffer by its binding draws the bytes the
/// tick filled it with, and the next tick, filling none, draws those the list
/// was resolved with.
///
/// Mental-revert: a tick drawing with the uniform buffers its pass was
/// resolved with paints the resolved color on the tick that filled another.
#[test]
fn a_tick_filling_a_uniform_buffer_by_its_binding_draws_its_bytes() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_tick_filling_a_uniform_buffer_by_its_binding: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let (kernel_id, binding) = register_the_uniform_color_kernel(&sandbox, &registry);
    let target = registered_color_target(&sandbox, "uniform-tick-target");
    let mut resolved = a_uniform_color_draw_resolved(
        &sandbox,
        &registry,
        &kernel_id,
        "uniform-tick-target",
        [0.2, 0.0, 0.0, 1.0],
    );

    let filled = handle_one_tick(
        &sandbox,
        &registry,
        "filled".to_string(),
        &mut resolved,
        &a_tick_handing_the_first_draw(DrawValuesForOneTick {
            uniform_buffers: vec![UniformBufferFill {
                binding,
                bytes: bytes_of_the_color([0.0, 0.6, 0.0, 1.0]),
            }],
            ..DrawValuesForOneTick::default()
        }),
    );
    assert!(
        matches!(filled, EscalateResponse::Ok(_)),
        "the tick filling the uniform buffer was refused: {filled:?}"
    );
    assert_every_pixel_is(
        &sandbox,
        target.texture(),
        [0, 153, 0, 255],
        "the tick draws the color it filled the uniform buffer with",
    );

    let resolved_with = handle_one_tick(
        &sandbox,
        &registry,
        "resolved-with".to_string(),
        &mut resolved,
        &FrameProgramTick::default(),
    );
    assert!(
        matches!(resolved_with, EscalateResponse::Ok(_)),
        "the tick filling nothing was refused: {resolved_with:?}"
    );
    assert_every_pixel_is(
        &sandbox,
        target.texture(),
        [51, 0, 0, 255],
        "a tick filling nothing draws the color the list was resolved with",
    );
}

/// An indexed draw over the left-half quad into `target`, its geometry
/// buffers created, resolved; answered with the vertex buffer's and the index
/// buffer's surface ids.
fn an_indexed_quad_resolved(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    target: &str,
) -> (FrameProgramResolved, String, String) {
    let kernel_id = register_position_attribute_kernel(sandbox, registry);
    let vertex_buffer = create_geometry_buffer_or_panic(
        sandbox,
        registry,
        &corner_bytes(),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let index_buffer = create_geometry_buffer_or_panic(
        sandbox,
        registry,
        &index_bytes(&LEFT_HALF_QUAD_INDICES),
        vec![EscalateGeometryBufferUsage::Index],
    );
    let resolved = resolve_a_frame_program(
        sandbox,
        registry,
        the_list_of(batch_of_one(indexed_quad_draw_req(
            &kernel_id,
            target,
            &vertex_buffer,
            &index_buffer,
            LEFT_HALF_QUAD_INDICES.len() as u32,
        ))),
    )
    .expect("the list resolves");
    (resolved, vertex_buffer, index_buffer)
}

/// A draw resolved over an index buffer whose indices all name a vertex the
/// vertex buffer holds runs its first tick, and once a refill writes an
/// index naming a vertex past them, its next tick is refused naming that
/// index, before anything is submitted.
///
/// Mental-revert: a tick drawing with the geometry its pass was checked for
/// when it was resolved draws the refilled index past the vertex buffer.
#[test]
fn a_refill_rechecks_the_index_bounds_of_a_resolved_draw() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_refill_rechecks_the_index_bounds_of_a_resolved_draw: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let _target = registered_color_target(&sandbox, "refilled-target");
    let (mut resolved, _, index_buffer) =
        an_indexed_quad_resolved(&sandbox, &registry, "refilled-target");
    let first = handle_one_tick(
        &sandbox,
        &registry,
        "before-the-refill".to_string(),
        &mut resolved,
        &FrameProgramTick::default(),
    );
    assert!(
        matches!(first, EscalateResponse::Ok(_)),
        "the first tick was refused: {first:?}"
    );

    let past_the_vertices: [u16; 6] = [0, 1, 2, 0, 2, 9];
    let refilled = refill_geometry_buffer(
        &sandbox,
        &registry,
        &index_buffer,
        0,
        &index_bytes(&past_the_vertices),
    );
    assert!(
        matches!(refilled, EscalateResponse::Ok(_)),
        "the refill was refused: {refilled:?}"
    );
    let refusal = refusal_message(handle_one_tick(
        &sandbox,
        &registry,
        "after-the-refill".to_string(),
        &mut resolved,
        &FrameProgramTick::default(),
    ));
    assert!(
        refusal.contains("index 5 (value 9, vertex_offset 0) names vertex 9"),
        "the tick after the refill is refused naming the index past the vertices: {refusal}"
    );
}

/// A draw resolved over a vertex buffer the helper then releases is refused,
/// on its next tick, naming the released buffer, before anything is
/// submitted.
///
/// Mental-revert: a release that leaves the refill generation as it was
/// lets the tick draw from the buffer it was checked against when it was
/// resolved, which the helper no longer holds.
#[test]
fn a_release_rechecks_the_geometry_of_a_resolved_draw() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_release_rechecks_the_geometry_of_a_resolved_draw: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let _target = registered_color_target(&sandbox, "released-target");
    let (mut resolved, vertex_buffer, _) =
        an_indexed_quad_resolved(&sandbox, &registry, "released-target");
    let first = handle_one_tick(
        &sandbox,
        &registry,
        "before-the-release".to_string(),
        &mut resolved,
        &FrameProgramTick::default(),
    );
    assert!(
        matches!(first, EscalateResponse::Ok(_)),
        "the first tick was refused: {first:?}"
    );

    assert!(
        registry.remove_handle(&vertex_buffer).is_some(),
        "the helper held the vertex buffer"
    );
    let refusal = refusal_message(handle_one_tick(
        &sandbox,
        &registry,
        "after-the-release".to_string(),
        &mut resolved,
        &FrameProgramTick::default(),
    ));
    assert!(
        refusal.contains(&format!(
            "vertex binding 0 names surface {vertex_buffer:?}, which is not a geometry buffer \
             this helper holds"
        )),
        "the tick after the release is refused naming the released buffer: {refusal}"
    );
}

/// A tick reading a resolved draw by counts that reach past the vertex
/// buffer is refused naming the index that does, with no refill since the
/// draw was resolved, and the next tick, reading by the counts the draw was
/// resolved with, runs.
///
/// Mental-revert: checking a tick's geometry only when a refill or a release
/// moved it draws the tick's counts unchecked, past the vertex buffer.
#[test]
fn a_tick_s_draw_counts_past_the_vertex_buffer_are_refused_naming_the_index() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_tick_s_draw_counts_past_the_vertex_buffer: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let _target = registered_color_target(&sandbox, "counted-target");
    let (mut resolved, _, _) = an_indexed_quad_resolved(&sandbox, &registry, "counted-target");
    let past_the_vertices = DrawCountsForOneTick {
        vertex_count: 0,
        first_vertex: 0,
        index_count: LEFT_HALF_QUAD_INDICES.len() as u32,
        first_index: 0,
        vertex_offset: 2,
        instance_count: 1,
        first_instance: 0,
    };

    let refusal = refusal_message(handle_one_tick(
        &sandbox,
        &registry,
        "past-the-vertices".to_string(),
        &mut resolved,
        &a_tick_handing_the_first_draw(DrawValuesForOneTick {
            draw_counts: Some(past_the_vertices),
            ..DrawValuesForOneTick::default()
        }),
    ));
    assert!(
        refusal.contains("index 2 (value 2, vertex_offset 2) names vertex 4"),
        "the tick is refused naming the index its counts reach past the vertices with: {refusal}"
    );
    let resolved_with = handle_one_tick(
        &sandbox,
        &registry,
        "resolved-with".to_string(),
        &mut resolved,
        &FrameProgramTick::default(),
    );
    assert!(
        matches!(resolved_with, EscalateResponse::Ok(_)),
        "a tick reading by the counts the draw was resolved with was refused: {resolved_with:?}"
    );
}
