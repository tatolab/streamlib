// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Geometry buffers a helper fills, and the draws that pull vertices and
//! indices from them.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestCreateGeometryBuffer, EscalateRequestReleaseHandle,
};

/// Reads one `float2` position per vertex out of vertex binding 0.
const POSITION_ATTRIBUTE_VERTEX_SLANG: &str = "\
struct VertexInput {
    [[vk::location(0)]] float2 position : POSITION;
};
float4 main(VertexInput input) : SV_Position {
    return float4(input.position, 0.0, 1.0);
}
";

const OPAQUE_RED_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(1.0, 0.0, 0.0, 1.0);
}
";

const OPAQUE_RED_RGBA: [u8; 4] = [255, 0, 0, 255];

/// A quad over the left half of the target: four corners, two triangles.
const LEFT_HALF_QUAD_CORNERS: [[f32; 2]; 4] = [[-1.0, -1.0], [0.0, -1.0], [0.0, 1.0], [-1.0, 1.0]];
const LEFT_HALF_QUAD_INDICES: [u16; 6] = [0, 1, 2, 0, 2, 3];

const TARGET_SIDE: u32 = 64;

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn corner_bytes() -> Vec<u8> {
    LEFT_HALF_QUAD_CORNERS
        .iter()
        .flatten()
        .flat_map(|coordinate| coordinate.to_le_bytes())
        .collect()
}

fn index_bytes(indices: &[u16]) -> Vec<u8> {
    indices
        .iter()
        .flat_map(|index| index.to_le_bytes())
        .collect()
}

fn create_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    contents: &[u8],
    usage: Vec<EscalateGeometryBufferUsage>,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::CreateGeometryBuffer(EscalateRequestCreateGeometryBuffer {
            request_id: "create-geometry".to_string(),
            data_hex: hex_of(contents),
            usage,
        }),
    )
    .expect("must produce a response")
}

fn create_geometry_buffer_or_panic(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    contents: &[u8],
    usage: Vec<EscalateGeometryBufferUsage>,
) -> String {
    match create_geometry_buffer(sandbox, registry, contents, usage) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("creating the geometry buffer failed: {other:?}"),
    }
}

/// A kernel whose vertex stage reads `float2` positions from binding 0.
fn register_position_attribute_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> String {
    let mut req = make_register_req("reg-geometry", "", "");
    req.vertex_source = POSITION_ATTRIBUTE_VERTEX_SLANG.to_string();
    req.fragment_source = OPAQUE_RED_FRAGMENT_SLANG.to_string();
    req.pipeline_state.vertex_input_bindings =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
            binding: 0,
            stride: 8,
            input_rate:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Vertex,
        }];
    req.pipeline_state.vertex_input_attributes =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
            location: 0,
            binding: 0,
            format:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat::Rg32Float,
            offset: 0,
        }];
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

fn registered_colour_target(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let target = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(TARGET_SIDE, TARGET_SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture(surface_id, target.texture().clone());
            Ok(target)
        })
        .expect("a colour target")
}

/// An indexed draw of the left-half quad from `vertex_buffer` and
/// `index_buffer` into `target_surface_id`.
fn indexed_quad_draw_req(
    kernel_id: &str,
    target_surface_id: &str,
    vertex_buffer: &str,
    index_buffer: &str,
    index_count: u32,
) -> EscalateRequestRunGraphicsDraw {
    let mut run = make_run_req("run-geometry", kernel_id, target_surface_id);
    run.extent_width = TARGET_SIDE;
    run.extent_height = TARGET_SIDE;
    run.vertex_buffers = vec![EscalateRequestRunGraphicsDrawVertexBuffer {
        binding: 0,
        offset: "0".to_string(),
        surface_uuid: vertex_buffer.to_string(),
    }];
    run.index_buffer = Some(EscalateRequestRunGraphicsDrawIndexBuffer {
        index_type: EscalateRequestRunGraphicsDrawIndexBufferIndexType::Uint16,
        offset: "0".to_string(),
        surface_uuid: index_buffer.to_string(),
    });
    run.draw.kind = EscalateRequestRunGraphicsDrawDrawKind::DrawIndexed;
    run.draw.vertex_count = 0;
    run.draw.index_count = index_count;
    run
}

fn draw(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    run: EscalateRequestRunGraphicsDraw,
) -> EscalateResponse {
    handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::RunGraphicsDraw(run),
    )
    .expect("must produce a response")
}

#[test]
fn an_indexed_draw_paints_the_triangles_its_geometry_buffers_describe() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_indexed_draw_paints_the_triangles: no GPU — skipping");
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
    let target = registered_colour_target(&sandbox, "geometry-target");

    match draw(
        &sandbox,
        &registry,
        indexed_quad_draw_req(
            &kernel_id,
            "geometry-target",
            &vertex_buffer,
            &index_buffer,
            6,
        ),
    ) {
        EscalateResponse::Ok(_) => {}
        other => panic!("the indexed draw failed: {other:?}"),
    }

    let rendered = sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "geometry-readback",
                TARGET_SIDE,
                TARGET_SIDE,
                TextureFormat::Rgba8Unorm,
            )?;
            let ticket = readback.submit(
                target.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback.wait_and_read(ticket, 2_000_000_000)?.to_vec())
        })
        .expect("the colour target reads back");
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        let expected = if pixel_index % (TARGET_SIDE as usize) < (TARGET_SIDE / 2) as usize {
            OPAQUE_RED_RGBA
        } else {
            TRANSPARENT_BLACK_RGBA
        };
        assert_eq!(
            *pixel, expected,
            "pixel {pixel_index}: the quad covers exactly the left half of the target"
        );
    }
}

#[test]
fn an_index_past_the_end_of_the_vertex_buffer_is_refused_before_submission() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_index_past_the_end: no GPU — skipping");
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
    // The quad has four corners, so index 4 names a fifth vertex.
    let index_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &index_bytes(&[0, 1, 2, 0, 2, 4]),
        vec![EscalateGeometryBufferUsage::Index],
    );
    let _target = registered_colour_target(&sandbox, "overrun-target");

    let message = refusal_message(draw(
        &sandbox,
        &registry,
        indexed_quad_draw_req(
            &kernel_id,
            "overrun-target",
            &vertex_buffer,
            &index_buffer,
            6,
        ),
    ));
    assert!(
        message.contains("index 5 (value 4") && message.contains("hold 4 vertex(es)"),
        "the refusal names the index, its value and how many vertices there are: {message}"
    );

    // Reading more indices than the index buffer holds is refused the same way.
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        indexed_quad_draw_req(
            &kernel_id,
            "overrun-target",
            &vertex_buffer,
            &index_buffer,
            7,
        ),
    ));
    assert!(
        message.contains("reads indices 0..7") && message.contains("index buffer holds 6"),
        "{message}"
    );
}

#[test]
fn a_draw_binds_each_geometry_buffer_only_in_a_role_it_was_created_for() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_binds_each_geometry_buffer: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_position_attribute_kernel(&sandbox, &registry);
    let vertex_only = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &corner_bytes(),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let _target = registered_colour_target(&sandbox, "roles-target");

    // A buffer created for vertices only, named as the index buffer.
    let mut vertices_as_indices =
        indexed_quad_draw_req(&kernel_id, "roles-target", &vertex_only, &vertex_only, 3);
    vertices_as_indices.index_buffer = Some(EscalateRequestRunGraphicsDrawIndexBuffer {
        index_type: EscalateRequestRunGraphicsDrawIndexBufferIndexType::Uint16,
        offset: "0".to_string(),
        surface_uuid: vertex_only.clone(),
    });
    let message = refusal_message(draw(&sandbox, &registry, vertices_as_indices));
    assert!(
        message.contains("bound as index") && message.contains("vertex only"),
        "{message}"
    );

    // A kernel that declares a vertex binding draws nothing without a buffer in it.
    let mut no_vertex_buffer = make_run_req("run-missing", &kernel_id, "roles-target");
    no_vertex_buffer.extent_width = TARGET_SIDE;
    no_vertex_buffer.extent_height = TARGET_SIDE;
    let message = refusal_message(draw(&sandbox, &registry, no_vertex_buffer));
    assert!(
        message.contains("declares binding 0") && message.contains("supplies no buffer"),
        "{message}"
    );

    // An index buffer on a non-indexed draw would be ignored, so it is refused.
    let mut index_buffer_on_a_plain_draw =
        indexed_quad_draw_req(&kernel_id, "roles-target", &vertex_only, &vertex_only, 3);
    index_buffer_on_a_plain_draw.draw.kind = EscalateRequestRunGraphicsDrawDrawKind::Draw;
    index_buffer_on_a_plain_draw.draw.vertex_count = 3;
    let message = refusal_message(draw(&sandbox, &registry, index_buffer_on_a_plain_draw));
    assert!(message.contains("non-indexed draw"), "{message}");

    // A plain draw reading more vertices than the buffer holds is refused too.
    let mut plain_overrun = make_run_req("run-overrun", &kernel_id, "roles-target");
    plain_overrun.extent_width = TARGET_SIDE;
    plain_overrun.extent_height = TARGET_SIDE;
    plain_overrun.vertex_buffers = vec![EscalateRequestRunGraphicsDrawVertexBuffer {
        binding: 0,
        offset: "0".to_string(),
        surface_uuid: vertex_only.clone(),
    }];
    plain_overrun.draw.vertex_count = 6;
    let message = refusal_message(draw(&sandbox, &registry, plain_overrun));
    assert!(
        message.contains("reads vertices 0..6") && message.contains("hold 4 vertex(es)"),
        "{message}"
    );
}

#[test]
fn a_geometry_buffer_holds_the_helpers_bytes_until_its_handle_is_released() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_geometry_buffer_holds_the_helpers_bytes: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let contents = corner_bytes();
    let surface_id = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &contents,
        vec![
            EscalateGeometryBufferUsage::Vertex,
            EscalateGeometryBufferUsage::Index,
        ],
    );

    let buffer = sandbox
        .host_inner()
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(&surface_id)
        .expect("a created geometry buffer resolves by its surface id");
    assert_eq!(buffer.byte_size(), contents.len() as u64);
    assert!(
        buffer.usages().contains(
            crate::core::rhi::BufferUsages::VERTEX | crate::core::rhi::BufferUsages::INDEX
        )
    );
    // SAFETY: the buffer's persistent mapping is `byte_size` bytes long.
    let held = unsafe { std::slice::from_raw_parts(buffer.mapped_ptr(), contents.len()) };
    assert_eq!(held, contents.as_slice());
    drop(buffer);

    match handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
            request_id: "release-geometry".to_string(),
            handle_id: surface_id.clone(),
        }),
    )
    .expect("must produce a response")
    {
        EscalateResponse::Ok(_) => {}
        other => panic!("releasing the geometry buffer failed: {other:?}"),
    }
    assert!(
        sandbox
            .host_inner()
            .resolve_buffer_from_the_parent_wide_map_by_surface_id(&surface_id)
            .is_err(),
        "a released geometry buffer no longer resolves"
    );
}

#[test]
fn a_geometry_buffer_with_no_bytes_or_no_usage_is_refused_by_name() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_geometry_buffer_with_no_bytes: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let message = refusal_message(create_geometry_buffer(
        &sandbox,
        &registry,
        &[],
        vec![EscalateGeometryBufferUsage::Vertex],
    ));
    assert!(message.contains("data_hex is empty"), "{message}");

    let message = refusal_message(create_geometry_buffer(
        &sandbox,
        &registry,
        &corner_bytes(),
        Vec::new(),
    ));
    assert!(message.contains("usage is empty"), "{message}");
}

#[test]
fn an_offset_outside_its_buffer_or_off_the_index_size_is_refused_and_an_inside_one_counts() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_offset_outside_its_buffer: no GPU — skipping");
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
    let _target = registered_colour_target(&sandbox, "offset-target");
    let with_index_offset = |offset: &str, index_count: u32| {
        let mut run = indexed_quad_draw_req(
            &kernel_id,
            "offset-target",
            &vertex_buffer,
            &index_buffer,
            index_count,
        );
        if let Some(index_buffer) = run.index_buffer.as_mut() {
            index_buffer.offset = offset.to_string();
        }
        run
    };

    // An offset that would wrap the read range round to the buffer's start.
    let message = refusal_message(draw(
        &sandbox,
        &registry,
        with_index_offset(&u64::MAX.to_string(), 6),
    ));
    assert!(
        message.contains("the index buffer's offset") && message.contains("not inside"),
        "{message}"
    );

    let message = refusal_message(draw(&sandbox, &registry, with_index_offset("1", 3)));
    assert!(message.contains("not a multiple of 2 bytes"), "{message}");

    // Two indices in, four remain: reading five is refused, reading four draws.
    let message = refusal_message(draw(&sandbox, &registry, with_index_offset("4", 5)));
    assert!(
        message.contains("reads indices 0..5") && message.contains("holds 4 from offset 4"),
        "{message}"
    );
    match draw(&sandbox, &registry, with_index_offset("4", 4)) {
        EscalateResponse::Ok(_) => {}
        other => panic!("four indices from offset 4 lie inside the buffer: {other:?}"),
    }

    // A vertex buffer offset past its end, with the vertices it would read
    // counted from the offset.
    let mut vertex_offset_past_the_end = indexed_quad_draw_req(
        &kernel_id,
        "offset-target",
        &vertex_buffer,
        &index_buffer,
        6,
    );
    vertex_offset_past_the_end.vertex_buffers[0].offset = "32".to_string();
    let message = refusal_message(draw(&sandbox, &registry, vertex_offset_past_the_end));
    assert!(
        message.contains("vertex binding 0's offset 32") && message.contains("not inside"),
        "{message}"
    );
    // An offset that would misalign the float positions it reads.
    let mut misaligned_vertex_offset = indexed_quad_draw_req(
        &kernel_id,
        "offset-target",
        &vertex_buffer,
        &index_buffer,
        6,
    );
    misaligned_vertex_offset.vertex_buffers[0].offset = "2".to_string();
    let message = refusal_message(draw(&sandbox, &registry, misaligned_vertex_offset));
    assert!(
        message.contains("vertex binding 0's offset 2") && message.contains("multiple of 4"),
        "{message}"
    );
    let mut one_vertex_in = indexed_quad_draw_req(
        &kernel_id,
        "offset-target",
        &vertex_buffer,
        &index_buffer,
        6,
    );
    one_vertex_in.vertex_buffers[0].offset = "8".to_string();
    let message = refusal_message(draw(&sandbox, &registry, one_vertex_in));
    assert!(
        message.contains("value 3") && message.contains("hold 3 vertex(es)"),
        "one vertex in, index 3 names a fourth vertex of three: {message}"
    );
}

#[test]
fn an_instance_rate_binding_refuses_a_draw_reading_instances_past_its_end() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_instance_rate_binding_refuses: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let mut req = make_register_req("reg-instanced", "", "");
    req.vertex_source = POSITION_ATTRIBUTE_VERTEX_SLANG.to_string();
    req.fragment_source = OPAQUE_RED_FRAGMENT_SLANG.to_string();
    req.pipeline_state.vertex_input_bindings =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
            binding: 0,
            stride: 8,
            input_rate:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Instance,
        }];
    req.pipeline_state.vertex_input_attributes =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
            location: 0,
            binding: 0,
            format:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat::Rg32Float,
            offset: 0,
        }];
    let kernel_id = register_graphics_kernel_or_panic(&sandbox, &registry, req).handle_id;
    let per_instance = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &corner_bytes(),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let _target = registered_colour_target(&sandbox, "instanced-target");

    let mut run = make_run_req("run-instanced", &kernel_id, "instanced-target");
    run.extent_width = TARGET_SIDE;
    run.extent_height = TARGET_SIDE;
    run.vertex_buffers = vec![EscalateRequestRunGraphicsDrawVertexBuffer {
        binding: 0,
        offset: "0".to_string(),
        surface_uuid: per_instance,
    }];
    run.draw.vertex_count = 3;
    run.draw.first_instance = 2;
    run.draw.instance_count = 3;
    let message = refusal_message(draw(&sandbox, &registry, run));
    assert!(
        message.contains("reads instances 2..5") && message.contains("holds 4 instance(s)"),
        "{message}"
    );
}
