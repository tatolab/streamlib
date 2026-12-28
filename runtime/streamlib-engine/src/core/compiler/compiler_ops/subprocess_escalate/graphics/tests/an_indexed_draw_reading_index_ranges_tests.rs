// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A draw that reads ranges of its index buffer, by a buffer of them the
//! helper fills.

use super::geometry_buffer_draw_tests::{
    LEFT_HALF_QUAD_INDICES, OPAQUE_RED_RGBA, TARGET_SIDE, bytes_of_the_corners, expect_ok,
    index_bytes, indexed_quad_draw_req, register_position_attribute_kernel,
    register_position_attribute_kernel_assembling, registered_color_target,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestRegisterGraphicsKernelPipelineStateTopology,
};

/// `ranges` as a buffer of index ranges holds them.
fn index_range_bytes(ranges: &[[u32; 2]]) -> Vec<u8> {
    ranges
        .iter()
        .flatten()
        .flat_map(|count| count.to_le_bytes())
        .collect()
}

/// A draw reading ranges of its index buffer paints those triangles alone:
/// the quad's halves apart, and nothing by no range.
#[test]
fn an_indexed_draw_paints_only_the_index_ranges_it_reads() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_indexed_draw_paints_only_the_index_ranges_it_reads: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_position_attribute_kernel(&sandbox, &registry);
    // Three quads, each a quarter of the target wide from its left.
    let corners: Vec<[f32; 2]> = (0..3)
        .flat_map(|quad| {
            let left = -1.0 + 0.5 * quad as f32;
            [
                [left, -1.0],
                [left + 0.5, -1.0],
                [left + 0.5, 1.0],
                [left, 1.0],
            ]
        })
        .collect();
    let indices: Vec<u16> = (0..3)
        .flat_map(|quad| LEFT_HALF_QUAD_INDICES.map(|index| index + 4 * quad))
        .collect();
    let index_usage = || vec![EscalateGeometryBufferUsage::Index];
    let vertex_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &bytes_of_the_corners(&corners),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let index_buffer =
        create_geometry_buffer_or_panic(&sandbox, &registry, &index_bytes(&indices), index_usage());
    let ranges = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &index_range_bytes(&[[6, 6], [0, 6], [3, 0], [12, 6], [12, 7]]),
        index_usage(),
    );
    let target = registered_color_target(&sandbox, "ranges-target");
    let reading = |first_range: u32, range_count: u32| {
        let mut run = indexed_quad_draw_req(
            &kernel_id,
            "ranges-target",
            &vertex_buffer,
            &index_buffer,
            indices.len() as u32,
        );
        run.index_ranges = Some(ranges.clone());
        run.draw.first_range = first_range;
        run.draw.range_count = range_count;
        run
    };
    for (first_range, range_count, quarters_painted) in [
        (1, 3, [true, false, true, false]),
        (0, 1, [false, true, false, false]),
        (2, 0, [false; 4]),
    ] {
        expect_ok(
            draw(&sandbox, &registry, reading(first_range, range_count)),
            "the draw reading index ranges",
        );
        let rendered = every_pixel_of(&sandbox, target.texture(), TARGET_SIDE);
        for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
            let quarter = pixel_index % TARGET_SIDE as usize / (TARGET_SIDE as usize / 4);
            let expected = if quarters_painted[quarter] {
                OPAQUE_RED_RGBA
            } else {
                TRANSPARENT_BLACK_RGBA
            };
            assert_eq!(
                *pixel, expected,
                "pixel {pixel_index} by {range_count} range(s) from {first_range}"
            );
        }
    }

    let message = refusal_message(draw(&sandbox, &registry, reading(3, 2)));
    assert!(
        message.contains("index range 4 reads indices 12..19, and the draw reads within 0..18"),
        "a range past the draw's indices is refused by name: {message}"
    );
    let message = refusal_message(draw(&sandbox, &registry, reading(3, 3)));
    assert!(
        message.contains("the draw reads index ranges 3..6 and index_ranges holds 5"),
        "a range past the buffer of them is refused by name: {message}"
    );
}

/// Two strips lying one after the other in the index buffer stay two: nothing
/// is painted between the quads they are.
#[test]
fn ranges_going_on_from_each_other_stay_strips_of_their_own() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("ranges_going_on_from_each_other_stay_strips_of_their_own: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_position_attribute_kernel_assembling(
        &sandbox,
        &registry,
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleStrip,
    );
    let index_usage = || vec![EscalateGeometryBufferUsage::Index];
    // A quarter of the target wide each, a quarter apart.
    let corners: Vec<[f32; 2]> = [-1.0_f32, 0.0]
        .into_iter()
        .flat_map(|left| {
            [
                [left, -1.0],
                [left, 1.0],
                [left + 0.5, -1.0],
                [left + 0.5, 1.0],
            ]
        })
        .collect();
    let vertex_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &bytes_of_the_corners(&corners),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let index_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &index_bytes(&[0, 1, 2, 3, 4, 5, 6, 7]),
        index_usage(),
    );
    let ranges = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &index_range_bytes(&[[0, 4], [4, 4]]),
        index_usage(),
    );
    let target = registered_color_target(&sandbox, "strips-target");
    let mut run = indexed_quad_draw_req(
        &kernel_id,
        "strips-target",
        &vertex_buffer,
        &index_buffer,
        8,
    );
    run.index_ranges = Some(ranges);
    run.draw.range_count = 2;
    expect_ok(draw(&sandbox, &registry, run), "the draw of two strips");
    let rendered = every_pixel_of(&sandbox, target.texture(), TARGET_SIDE);
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        let quarter = pixel_index % TARGET_SIDE as usize / (TARGET_SIDE as usize / 4);
        let expected = if quarter.is_multiple_of(2) {
            OPAQUE_RED_RGBA
        } else {
            TRANSPARENT_BLACK_RGBA
        };
        assert_eq!(*pixel, expected, "pixel {pixel_index}");
    }
}
