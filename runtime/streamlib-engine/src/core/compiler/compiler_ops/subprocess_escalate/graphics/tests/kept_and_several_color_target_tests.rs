// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws that keep what their targets hold, so several draws build one
//! picture, and a draw that writes several color targets in one pass.

use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::A_TEST_READBACK_WAITS_AT_MOST_NS;
use super::*;

const SIDE: u32 = 64;

const RED_RGBA: [u8; 4] = [255, 0, 0, 255];
const GREEN_RGBA: [u8; 4] = [0, 255, 0, 255];
const BLUE_RGBA: [u8; 4] = [0, 0, 255, 255];

/// What the second color target of [`TWO_OUTPUTS_FRAGMENT_SLANG`] holds at
/// every pixel: exact in `r32_float`.
const SECOND_OUTPUT_VALUE: f32 = 0.25;

/// Paints blue into its first target and [`SECOND_OUTPUT_VALUE`] into its
/// second.
const TWO_OUTPUTS_FRAGMENT_SLANG: &str = "\
struct Outputs {
    float4 color : SV_Target0;
    float value : SV_Target1;
};
Outputs main(float4 fragment_position : SV_Position) {
    Outputs outputs;
    outputs.color = float4(0.0, 0.0, 1.0, 1.0);
    outputs.value = 0.25;
    return outputs;
}
";

/// The full-screen triangle, every vertex at depth `z`.
pub(super) fn full_screen_triangle_at_depth(z: f32) -> String {
    format!(
        "float4 main(uint vertex_index : SV_VulkanVertexID) : SV_Position {{\n    \
         float2 corner = float2((vertex_index << 1) & 2, vertex_index & 2);\n    \
         return float4(corner * 2.0 - 1.0, {z:.2}, 1.0);\n}}\n"
    )
}

/// Paints every fragment `rgba`.
pub(super) fn solid_color_fragment(rgba: [u8; 4]) -> String {
    let [r, g, b, a] = rgba.map(|channel| f32::from(channel) / 255.0);
    format!(
        "float4 main(float4 fragment_position : SV_Position) : SV_Target {{ return float4({r:.1}, {g:.1}, {b:.1}, {a:.1}); }}\n"
    )
}

/// A kernel painting the full-screen triangle `rgba`, with no depth test.
fn solid_color_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    label: &str,
    rgba: [u8; 4],
) -> String {
    register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang(label, &solid_color_fragment(rgba)),
    )
    .handle_id
}

/// A kernel painting the full-screen triangle `rgba` at depth `z`, behind a
/// `less` test that writes its depth.
fn depth_tested_solid_color_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    label: &str,
    rgba: [u8; 4],
    z: f32,
) -> String {
    let mut req = register_from_slang(label, &solid_color_fragment(rgba));
    req.vertex_source = full_screen_triangle_at_depth(z);
    depth_tested_with(
        &mut req.pipeline_state,
        EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Less,
    );
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

/// Which part of the target a draw covers.
#[derive(Clone, Copy)]
enum Covering {
    LeftHalf,
    RightHalf,
    Whole,
}

/// A draw of `kernel_id` into the color target `color_surface_id`, all
/// [`SIDE`]² of it, scissored to `covering`, keeping or clearing the target.
fn draw_req(
    kernel_id: &str,
    color_surface_id: &str,
    covering: Covering,
    keep: bool,
) -> DrawRequest {
    let mut run = make_run_req("", kernel_id, color_surface_id);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run.keep_color_targets = vec![keep];
    let half = SIDE / 2;
    let (x, width) = match covering {
        Covering::LeftHalf => (0, half),
        Covering::RightHalf => (half as i32, half),
        Covering::Whole => (0, SIDE),
    };
    run.scissor = Some(EscalateRequestDrawPassScissor {
        x,
        y: 0,
        width,
        height: SIDE,
    });
    run
}

/// Run `draws` as one batch, which must succeed.
fn run_batch(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    draws: Vec<DrawRequest>,
) {
    match answered(sandbox, registry, batch_of("kept-targets", draws)) {
        EscalateResponse::Ok(_) => {}
        other => panic!("the batch failed: {other:?}"),
    }
}

/// Require the left half of the [`SIDE`]² RGBA8 `pixels` to be `left` and
/// the right half `right`.
fn assert_halves(pixels: &[u8], left: [u8; 4], right: [u8; 4], what: &str) {
    for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let x = pixel_index as u32 % SIDE;
        let want = if x < SIDE / 2 { left } else { right };
        assert_eq!(
            *pixel,
            want,
            "pixel ({x}, {}): {what}",
            pixel_index as u32 / SIDE
        );
    }
}

/// Two shapes in two draws of one batch, the second keeping the target: the
/// target shows both, the first draw's pixels under the second's. A draw that
/// clears the target afterwards leaves only its own.
#[test]
fn a_kept_target_shows_an_earlier_draw_under_a_later_one() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_kept_target_shows_an_earlier_draw_under_a_later_one: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let red = solid_color_kernel(&sandbox, &registry, "kept-red", RED_RGBA);
    let green = solid_color_kernel(&sandbox, &registry, "kept-green", GREEN_RGBA);
    let (color, depth) =
        registered_color_and_depth_targets(&sandbox, "kept-color", "kept-depth", SIDE, SIDE);

    run_batch(
        &sandbox,
        &registry,
        vec![
            draw_req(&red, "kept-color", Covering::LeftHalf, false),
            draw_req(&green, "kept-color", Covering::RightHalf, true),
        ],
    );
    assert_halves(
        &every_pixel_of(&sandbox, color.texture(), SIDE),
        RED_RGBA,
        GREEN_RGBA,
        "the second draw kept the target, so the first draw's half shows under it",
    );

    run_batch(
        &sandbox,
        &registry,
        vec![draw_req(&green, "kept-color", Covering::RightHalf, false)],
    );
    assert_halves(
        &every_pixel_of(&sandbox, color.texture(), SIDE),
        TRANSPARENT_BLACK_RGBA,
        GREEN_RGBA,
        "a draw that clears the target discards what the earlier batch left",
    );
    drop((color, depth));
}

/// A draw keeps what an earlier batch left in its target, entering the pass
/// from the layout that batch published.
#[test]
fn a_kept_target_shows_what_an_earlier_batch_drew() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_kept_target_shows_what_an_earlier_batch_drew: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let red = solid_color_kernel(&sandbox, &registry, "kept-across-red", RED_RGBA);
    let green = solid_color_kernel(&sandbox, &registry, "kept-across-green", GREEN_RGBA);
    let (color, depth) = registered_color_and_depth_targets(
        &sandbox,
        "kept-across-color",
        "kept-across-depth",
        SIDE,
        SIDE,
    );

    run_batch(
        &sandbox,
        &registry,
        vec![draw_req(
            &red,
            "kept-across-color",
            Covering::LeftHalf,
            false,
        )],
    );
    run_batch(
        &sandbox,
        &registry,
        vec![draw_req(
            &green,
            "kept-across-color",
            Covering::RightHalf,
            true,
        )],
    );
    assert_halves(
        &every_pixel_of(&sandbox, color.texture(), SIDE),
        RED_RGBA,
        GREEN_RGBA,
        "the second batch kept the target, so the first batch's half shows",
    );
    drop((color, depth));
}

/// A second draw keeping the depth target is tested against the first draw's
/// depth: a far shape drawn over the whole target loses wherever the near
/// shape was drawn, and wins where nothing was.
#[test]
fn a_kept_depth_target_tests_a_later_draw_against_an_earlier_draws_depth() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_kept_depth_target_tests_a_later_draw: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let near_red =
        depth_tested_solid_color_kernel(&sandbox, &registry, "kept-depth-near", RED_RGBA, 0.3);
    let far_green =
        depth_tested_solid_color_kernel(&sandbox, &registry, "kept-depth-far", GREEN_RGBA, 0.6);
    let (color, depth) = registered_color_and_depth_targets(
        &sandbox,
        "kept-depth-color",
        "kept-depth-depth",
        SIDE,
        SIDE,
    );

    let mut near = draw_req(&near_red, "kept-depth-color", Covering::LeftHalf, false);
    near.depth_target_uuid = Some("kept-depth-depth".to_string());
    let mut far = draw_req(&far_green, "kept-depth-color", Covering::Whole, true);
    far.depth_target_uuid = Some("kept-depth-depth".to_string());
    far.keep_depth_target = true;
    run_batch(&sandbox, &registry, vec![near, far]);
    assert_halves(
        &every_pixel_of(&sandbox, color.texture(), SIDE),
        RED_RGBA,
        GREEN_RGBA,
        "the far draw kept the near draw's depth, so it fails the test over the near half",
    );
    drop((color, depth));
}

/// A `side`² texture of `format` a draw renders into and a readback reads,
/// registered as `surface_id`.
fn registered_color_target(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    format: TextureFormat,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let target = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, format)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture(surface_id, target.texture().clone());
            Ok(target)
        })
        .expect("a color target")
}

/// One pass writes two color targets of different formats, each from its own
/// fragment output; a draw naming them out of order, too few of them, or one
/// texture twice is refused by name.
#[test]
fn one_draw_writes_two_color_targets_each_with_its_own_format() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("one_draw_writes_two_color_targets: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut req = register_from_slang("two-outputs", TWO_OUTPUTS_FRAGMENT_SLANG);
    req.pipeline_state.attachment_color_formats =
        vec!["rgba8_unorm".to_string(), "r32_float".to_string()];
    let two_outputs = register_graphics_kernel_or_panic(&sandbox, &registry, req).handle_id;
    let color = registered_color_target(&sandbox, "two-outputs-color", TextureFormat::Rgba8Unorm);
    let value = registered_color_target(&sandbox, "two-outputs-value", TextureFormat::R32Float);

    let two_targets = |first: &str, second: &str| {
        let mut run = draw_req(&two_outputs, first, Covering::Whole, false);
        run.color_target_uuids = vec![first.to_string(), second.to_string()];
        run.keep_color_targets = vec![false, false];
        run
    };
    run_batch(
        &sandbox,
        &registry,
        vec![two_targets("two-outputs-color", "two-outputs-value")],
    );
    for (pixel_index, pixel) in every_pixel_of(&sandbox, color.texture(), SIDE)
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
    {
        assert_eq!(*pixel, BLUE_RGBA, "color target pixel {pixel_index}");
    }
    let values = sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "value-readback",
                SIDE,
                SIDE,
                TextureFormat::R32Float,
            )?;
            let ticket = readback.submit(
                value.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback
                .wait_and_read(ticket, A_TEST_READBACK_WAITS_AT_MOST_NS)?
                .to_vec())
        })
        .expect("the second target reads back");
    for (pixel_index, bytes) in values.as_chunks::<4>().0.iter().enumerate() {
        assert_eq!(
            f32::from_le_bytes(*bytes),
            SECOND_OUTPUT_VALUE,
            "second target pixel {pixel_index}"
        );
    }

    let swapped = refusal_message(answered(
        &sandbox,
        &registry,
        batch_of_one(two_targets("two-outputs-value", "two-outputs-color")),
    ));
    assert!(
        swapped.contains("color target 0 is r32_float")
            && swapped.contains("declares a rgba8_unorm"),
        "{swapped}"
    );
    let mut one_target = draw_req(&two_outputs, "two-outputs-color", Covering::Whole, false);
    one_target.keep_color_targets = vec![false];
    let too_few = refusal_message(answered(&sandbox, &registry, batch_of_one(one_target)));
    assert!(
        too_few.contains("names 1 color targets") && too_few.contains("declares 2"),
        "{too_few}"
    );
    let named_twice = refusal_message(answered(
        &sandbox,
        &registry,
        batch_of_one(two_targets("two-outputs-color", "two-outputs-color")),
    ));
    assert!(
        named_twice.contains("is also this draw's color target 0"),
        "{named_twice}"
    );
    // A published frame id and its pool slot are two spellings of one texture.
    let spelled_twice = refusal_message(answered(
        &sandbox,
        &registry,
        batch_of_one(two_targets("two-outputs-color", "two-outputs-color#3")),
    ));
    assert!(
        spelled_twice.contains("\"two-outputs-color#3\" is also this draw's color target 0"),
        "{spelled_twice}"
    );
    drop((color, value));
}
