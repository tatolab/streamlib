// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A refill whose write fails once it was submitted, and the draws on its
//! index buffer refused until a refill of the bytes it wrote succeeds.

use super::geometry_buffer_draw_tests::{
    LEFT_HALF_QUAD_INDICES, bytes_held_by, corner_bytes, expect_ok, index_bytes,
    indexed_quad_draw_req, register_position_attribute_kernel, registered_color_target,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateGeometryBufferUsage;

#[test]
fn a_refill_that_fails_after_its_write_was_submitted_leaves_draws_refused_until_a_refill_succeeds()
{
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_refill_that_fails_after_its_write_was_submitted: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_position_attribute_kernel(&sandbox, &registry);
    let vertex_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &corner_bytes(),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let index_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &index_bytes(&LEFT_HALF_QUAD_INDICES),
        vec![EscalateGeometryBufferUsage::Index],
    );
    let _target = registered_color_target(&sandbox, "failed-refill-target");
    let draw_the_quad = || {
        draw(
            &sandbox,
            &registry,
            indexed_quad_draw_req(
                &kernel_id,
                "failed-refill-target",
                &vertex_buffer,
                &index_buffer,
                6,
            ),
        )
    };
    expect_ok(draw_the_quad(), "the draw of the quad before any refill");

    // The write lands on the GPU, then reports a failure: the buffer now holds
    // an index naming a fifth vertex the host copy never saw.
    sandbox
        .host_inner()
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(&index_buffer)
        .expect("the index buffer resolves by its surface id")
        .host_inner()
        .fail_the_next_gpu_write_after_submission();
    let message = refusal_message(refill_geometry_buffer(
        &sandbox,
        &registry,
        &index_buffer,
        10,
        &index_bytes(&[4]),
    ));
    assert!(
        message.contains("submitted and then failed"),
        "the refill reports its failure: {message}"
    );
    assert_eq!(
        bytes_held_by(&sandbox, &index_buffer)[10..12],
        index_bytes(&[4]),
        "the failed write still reached the buffer"
    );
    let message = refusal_message(draw_the_quad());
    assert!(
        message.contains("refills of bytes within 10..12 failed"),
        "the draw after the failed refill is refused: {message}"
    );

    // A refill of other bytes succeeding leaves the failed one's unconfirmed.
    expect_ok(
        refill_geometry_buffer(&sandbox, &registry, &index_buffer, 0, &index_bytes(&[0])),
        "the refill of the first index",
    );
    let message = refusal_message(draw_the_quad());
    assert!(
        message.contains("refills of bytes within 10..12 failed"),
        "the draw after a refill of other bytes is still refused: {message}"
    );

    expect_ok(
        refill_geometry_buffer(&sandbox, &registry, &index_buffer, 10, &index_bytes(&[3])),
        "the refill of the bytes the failed one wrote",
    );
    expect_ok(
        draw_the_quad(),
        "the draw after a refill of those bytes succeeded",
    );
}
