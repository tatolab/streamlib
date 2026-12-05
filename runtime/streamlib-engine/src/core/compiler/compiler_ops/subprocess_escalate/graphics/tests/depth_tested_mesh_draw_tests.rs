// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A mesh drawn the way a scene renderer draws one: an indexed triangle cube
//! out of vertex and index buffers, placed by a model, view and projection
//! transform in push constants, into a colour and a depth target. Its back
//! faces are hidden, by culling and by the depth test each on its own.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestCreateGeometryBuffer,
};

/// Places each vertex by the four rows of its model-view-projection
/// transform, carried in push constants, and hands its colour on.
const TRANSFORMED_POSITION_AND_COLOUR_VERTEX_SLANG: &str = "\
struct Transform {
    float4 row0;
    float4 row1;
    float4 row2;
    float4 row3;
};
[[vk::push_constant]] ConstantBuffer<Transform> transform;
struct VertexInput {
    [[vk::location(0)]] float3 position : POSITION;
    [[vk::location(1)]] float4 colour : COLOR0;
};
struct Shaded {
    float4 position : SV_Position;
    float4 colour : COLOR0;
};
Shaded main(VertexInput input) {
    float4 position = float4(input.position, 1.0);
    Shaded shaded;
    shaded.position = float4(
        dot(transform.row0, position),
        dot(transform.row1, position),
        dot(transform.row2, position),
        dot(transform.row3, position));
    shaded.colour = input.colour;
    return shaded;
}
";

const PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG: &str = "\
float4 main(float4 position : SV_Position, float4 colour : COLOR0) : SV_Target {
    return colour;
}
";

const TARGET_SIDE: u32 = 64;

/// Position (three floats) then colour (four floats).
const VERTEX_STRIDE: u32 = 28;

/// Each face of the unit cube: its outward normal, its four corners wound
/// counter-clockwise seen from outside, and its colour.
struct CubeFace {
    normal: [f32; 3],
    corners: [[f32; 3]; 4],
    rgba: [u8; 4],
}

const CUBE_FACES: [CubeFace; 6] = [
    CubeFace {
        normal: [1.0, 0.0, 0.0],
        corners: [
            [1.0, -1.0, 1.0],
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [1.0, 1.0, 1.0],
        ],
        rgba: [255, 0, 0, 255],
    },
    CubeFace {
        normal: [-1.0, 0.0, 0.0],
        corners: [
            [-1.0, -1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [-1.0, 1.0, -1.0],
        ],
        rgba: [0, 255, 255, 255],
    },
    CubeFace {
        normal: [0.0, 1.0, 0.0],
        corners: [
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, -1.0],
        ],
        rgba: [0, 255, 0, 255],
    },
    CubeFace {
        normal: [0.0, -1.0, 0.0],
        corners: [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, -1.0, 1.0],
            [-1.0, -1.0, 1.0],
        ],
        rgba: [255, 0, 255, 255],
    },
    CubeFace {
        normal: [0.0, 0.0, 1.0],
        corners: [
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
        ],
        rgba: [0, 0, 255, 255],
    },
    CubeFace {
        normal: [0.0, 0.0, -1.0],
        corners: [
            [1.0, -1.0, -1.0],
            [-1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, 1.0, -1.0],
        ],
        rgba: [255, 255, 0, 255],
    },
];

/// Where the camera stands, on +Z, looking down -Z at the cube.
const EYE_DISTANCE: f32 = 5.0;

type Matrix = [[f32; 4]; 4];

fn multiplied(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|row| {
        std::array::from_fn(|column| (0..4).map(|k| a[row][k] * b[k][column]).sum())
    })
}

/// The cube turned 35° about Y, then tilted 25° about X, so three faces face
/// the camera and three face away.
fn model() -> Matrix {
    let (sin_y, cos_y) = 35f32.to_radians().sin_cos();
    let (sin_x, cos_x) = 25f32.to_radians().sin_cos();
    let about_y = [
        [cos_y, 0.0, sin_y, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-sin_y, 0.0, cos_y, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let about_x = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, cos_x, -sin_x, 0.0],
        [0.0, sin_x, cos_x, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    multiplied(&about_x, &about_y)
}

/// A right-handed camera on +Z, projected into Vulkan's clip space: +Y down,
/// depth 0 at the near plane and 1 at the far one.
fn view_projection() -> Matrix {
    let (near, far) = (0.1f32, 20.0f32);
    let focal = 1.0 / 30f32.to_radians().tan();
    let projection = [
        [focal, 0.0, 0.0, 0.0],
        [0.0, -focal, 0.0, 0.0],
        [0.0, 0.0, far / (near - far), near * far / (near - far)],
        [0.0, 0.0, -1.0, 0.0],
    ];
    let view = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -EYE_DISTANCE],
        [0.0, 0.0, 0.0, 1.0],
    ];
    multiplied(&projection, &view)
}

fn push_constants_hex(transform: &Matrix) -> String {
    transform
        .iter()
        .flatten()
        .flat_map(|element| element.to_le_bytes())
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn cube_vertex_bytes() -> Vec<u8> {
    CUBE_FACES
        .iter()
        .flat_map(|face| {
            let colour = face.rgba.map(|channel| f32::from(channel) / 255.0);
            face.corners
                .into_iter()
                .flat_map(move |corner| corner.into_iter().chain(colour))
                .collect::<Vec<f32>>()
        })
        .flat_map(f32::to_le_bytes)
        .collect()
}

/// Two counter-clockwise triangles a face, over its four corners.
fn cube_index_bytes() -> Vec<u8> {
    (0..CUBE_FACES.len() as u16)
        .flat_map(|face| {
            let first = face * 4;
            [first, first + 1, first + 2, first, first + 2, first + 3]
        })
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Whether `face`, turned by the model, points towards the eye: whether the
/// eye stands on the outside of the plane the face lies in.
fn faces_the_eye(face: &CubeFace) -> bool {
    let model = model();
    let turned = |vector: [f32; 3], w: f32| -> [f32; 3] {
        std::array::from_fn(|row| {
            (0..3).map(|k| model[row][k] * vector[k]).sum::<f32>() + model[row][3] * w
        })
    };
    let normal = turned(face.normal, 0.0);
    let centre = turned(face.normal, 1.0);
    let to_the_eye = [-centre[0], -centre[1], EYE_DISTANCE - centre[2]];
    (0..3).map(|k| normal[k] * to_the_eye[k]).sum::<f32>() > 0.0
}

fn create_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    contents: &[u8],
    usage: EscalateGeometryBufferUsage,
) -> String {
    match handle_escalate_op(
        sandbox,
        registry,
        &WhatAHelperPlacedNodeReaches::default(),
        EscalateRequest::CreateGeometryBuffer(EscalateRequestCreateGeometryBuffer {
            request_id: "create-cube-geometry".to_string(),
            data_hex: hex_of(contents),
            usage: vec![usage],
        }),
    )
    .expect("must produce a response")
    {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("creating the cube's geometry buffer failed: {other:?}"),
    }
}

/// A kernel drawing the cube, culling `cull_mode` and depth testing with
/// `Less` when `depth_tested`.
fn register_cube_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    cull_mode: EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,
    depth_tested: bool,
) -> String {
    let mut req = make_register_req("reg-cube", "", "");
    req.vertex_source = TRANSFORMED_POSITION_AND_COLOUR_VERTEX_SLANG.to_string();
    req.fragment_source = PASS_THE_COLOUR_THROUGH_FRAGMENT_SLANG.to_string();
    req.push_constant_size = 64;
    req.push_constant_stages = 1;
    req.pipeline_state.rasterization_cull_mode = cull_mode;
    req.pipeline_state.rasterization_front_face =
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::CounterClockwise;
    req.pipeline_state.vertex_input_bindings =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
            binding: 0,
            stride: VERTEX_STRIDE,
            input_rate:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Vertex,
        }];
    req.pipeline_state.vertex_input_attributes = vec![
        EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
            location: 0,
            binding: 0,
            format:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat::Rgb32Float,
            offset: 0,
        },
        EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
            location: 1,
            binding: 0,
            format:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat::Rgba32Float,
            offset: 12,
        },
    ];
    if depth_tested {
        req.pipeline_state.depth_stencil_enabled = true;
        req.pipeline_state.attachment_depth_format = Some("depth32_float".to_string());
        req.pipeline_state.depth_compare_op =
            EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp::Less;
        req.pipeline_state.depth_write = true;
    }
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

/// The colours a draw of the cube by a kernel culling `cull_mode`, depth
/// tested when `depth_tested`, leaves in a fresh 64×64 target.
fn colours_of_a_cube_drawn(
    sandbox: &GpuContextLimitedAccess,
    cull_mode: EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,
    depth_tested: bool,
) -> std::collections::BTreeSet<[u8; 4]> {
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_cube_kernel(sandbox, &registry, cull_mode, depth_tested);
    let vertex_buffer = create_geometry_buffer(
        sandbox,
        &registry,
        &cube_vertex_bytes(),
        EscalateGeometryBufferUsage::Vertex,
    );
    let index_buffer = create_geometry_buffer(
        sandbox,
        &registry,
        &cube_index_bytes(),
        EscalateGeometryBufferUsage::Index,
    );
    let (colour, _depth) = sandbox
        .escalate(|full| {
            let colour = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(TARGET_SIDE, TARGET_SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            let depth = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(TARGET_SIDE, TARGET_SIDE, TextureFormat::Depth32Float)
                    .with_usage(TextureUsages::DEPTH_ATTACHMENT),
            )?;
            full.register_texture("cube-colour", colour.texture().clone());
            full.register_texture("cube-depth", depth.texture().clone());
            Ok((colour, depth))
        })
        .expect("a colour target and a depth target");

    let mut run = make_run_req("run-cube", &kernel_id, "cube-colour");
    run.extent_width = TARGET_SIDE;
    run.extent_height = TARGET_SIDE;
    run.push_constants_hex = push_constants_hex(&multiplied(&view_projection(), &model()));
    run.vertex_buffers = vec![EscalateRequestRunGraphicsDrawVertexBuffer {
        binding: 0,
        offset: "0".to_string(),
        surface_uuid: vertex_buffer,
    }];
    run.index_buffer = Some(EscalateRequestRunGraphicsDrawIndexBuffer {
        index_type: EscalateRequestRunGraphicsDrawIndexBufferIndexType::Uint16,
        offset: "0".to_string(),
        surface_uuid: index_buffer,
    });
    run.draw.kind = EscalateRequestRunGraphicsDrawDrawKind::DrawIndexed;
    run.draw.vertex_count = 0;
    run.draw.index_count = 36;
    run.depth_target_uuid = depth_tested.then(|| "cube-depth".to_string());
    match draw(sandbox, &registry, run) {
        EscalateResponse::Ok(_) => {}
        other => panic!("the cube's draw failed: {other:?}"),
    }

    let pixels = sandbox
        .escalate(|full| {
            let readback = full.create_texture_readback(
                "cube-readback",
                TARGET_SIDE,
                TARGET_SIDE,
                TextureFormat::Rgba8Unorm,
            )?;
            let ticket = readback.submit(
                colour.texture(),
                crate::core::rhi::TextureSourceLayout::ColorAttachment,
            )?;
            Ok(readback.wait_and_read(ticket, 2_000_000_000)?.to_vec())
        })
        .expect("the colour target reads back");
    pixels.as_chunks::<4>().0.iter().copied().collect()
}

fn colours_of_the_faces(facing_the_eye: bool) -> std::collections::BTreeSet<[u8; 4]> {
    CUBE_FACES
        .iter()
        .filter(|face| faces_the_eye(face) == facing_the_eye)
        .map(|face| face.rgba)
        .collect()
}

#[test]
fn a_culled_and_depth_tested_cube_shows_its_three_near_faces_and_none_of_its_back_faces() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_culled_and_depth_tested_cube: no GPU — skipping");
        return;
    };
    let near_faces = colours_of_the_faces(true);
    assert_eq!(near_faces.len(), 3, "the turned cube shows three faces");

    let drawn = colours_of_a_cube_drawn(
        &sandbox,
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Back,
        true,
    );

    let mut expected = near_faces;
    expected.insert(TRANSPARENT_BLACK_RGBA);
    assert_eq!(
        drawn, expected,
        "the near faces and the cleared background, nothing else"
    );
}

/// Each of culling and the depth test hides the back faces on its own, and
/// drawing with neither shows them, which is what makes the first test
/// discriminate: the back faces come later in the index buffer than some of
/// the near ones they overlap.
#[test]
fn culling_alone_and_depth_testing_alone_each_hide_the_back_faces_and_neither_does_not() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("culling_alone_and_depth_testing_alone: no GPU — skipping");
        return;
    };
    let back_faces = colours_of_the_faces(false);

    let culled = colours_of_a_cube_drawn(
        &sandbox,
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Back,
        false,
    );
    let depth_tested = colours_of_a_cube_drawn(
        &sandbox,
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::None,
        true,
    );
    let neither = colours_of_a_cube_drawn(
        &sandbox,
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::None,
        false,
    );

    assert!(culled.is_disjoint(&back_faces), "culled: {culled:?}");
    assert!(
        depth_tested.is_disjoint(&back_faces),
        "depth tested: {depth_tested:?}"
    );
    assert!(
        !neither.is_disjoint(&back_faces),
        "with neither, a back face drawn later paints over a near one: {neither:?}"
    );
}
