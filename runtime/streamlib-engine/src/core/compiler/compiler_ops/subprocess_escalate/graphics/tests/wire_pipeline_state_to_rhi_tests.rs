// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The wire's graphics pipeline state translated into the RHI's.

use super::*;

/// Lock in the wire→RHI pipeline-state translation. Mentally reverting
/// any single arm of `graphics_pipeline_state_from_wire` (e.g. swapping
/// `Add ↔ Subtract`) must fail this test — nothing else checks the
/// ~200 lines of enum mapping in the handler, and a wrong arm builds a
/// pipeline the caller did not ask for without complaint.
#[test]
fn pipeline_state_translates_every_enum_arm() {
    use crate::core::rhi::{
        BlendFactor, BlendOp, ColorBlendState, ColorWriteMask, CullMode, DepthStencilState,
        FrontFace, GraphicsDynamicState, PolygonMode, PrimitiveTopology, VertexInputState,
    };

    // Every value is chosen to differ from the matching default, so a
    // wrong arm in the translation lands in the wrong RHI variant and
    // the assertion fails.
    let mut wire = baseline_pipeline_state();
    wire.topology = EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleStrip;
    wire.rasterization_polygon_mode =
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Line;
    wire.rasterization_cull_mode =
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Back;
    wire.rasterization_front_face =
        EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::Clockwise;
    wire.rasterization_line_width = 2.5;
    wire.color_blend_enabled = true;
    wire.color_write_mask = 0b0101; // R | B only
    wire.color_blend_src_color_factor =
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor::SrcAlpha;
    wire.color_blend_dst_color_factor =
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor::OneMinusSrcAlpha;
    wire.color_blend_color_op =
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp::Subtract;
    wire.color_blend_src_alpha_factor =
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor::ConstantAlpha;
    wire.color_blend_dst_alpha_factor =
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor::OneMinusConstantAlpha;
    wire.color_blend_alpha_op =
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp::Max;
    wire.attachment_color_formats = vec!["bgra8_unorm_srgb".to_string()];
    wire.dynamic_state = EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState::None;

    let state = graphics_pipeline_state_from_wire(wire).expect("a buildable shape");

    assert_eq!(state.topology, PrimitiveTopology::TriangleStrip);
    // Not a translated arm: both halves of a vertex input are refused
    // below, so the only vertex-input state this can produce is the
    // gl_VertexIndex-driven one.
    assert!(
        matches!(state.vertex_input, VertexInputState::None),
        "expected the gl_VertexIndex-driven shape, got {:?}",
        state.vertex_input
    );
    assert_eq!(state.rasterization.polygon_mode, PolygonMode::Line);
    assert_eq!(state.rasterization.cull_mode, CullMode::Back);
    assert_eq!(state.rasterization.front_face, FrontFace::Clockwise);
    assert_eq!(state.rasterization.line_width, 2.5);
    assert_eq!(state.multisample.samples, 1);
    // The baseline declares no depth attachment, so depth is off whatever
    // the compare op says; the depth arms are locked below.
    assert_eq!(state.depth_stencil, DepthStencilState::Disabled);
    match state.color_blend {
        ColorBlendState::Enabled(attachment) => {
            assert_eq!(attachment.src_color_blend_factor, BlendFactor::SrcAlpha);
            assert_eq!(
                attachment.dst_color_blend_factor,
                BlendFactor::OneMinusSrcAlpha
            );
            assert_eq!(attachment.color_blend_op, BlendOp::Subtract);
            assert_eq!(
                attachment.src_alpha_blend_factor,
                BlendFactor::ConstantAlpha
            );
            assert_eq!(
                attachment.dst_alpha_blend_factor,
                BlendFactor::OneMinusConstantAlpha
            );
            assert_eq!(attachment.alpha_blend_op, BlendOp::Max);
            assert_eq!(
                attachment.color_write_mask,
                ColorWriteMask::R | ColorWriteMask::B
            );
        }
        other => panic!("expected blending on, got {other:?}"),
    }
    assert_eq!(
        state.attachment_formats.color,
        vec![TextureFormat::Bgra8UnormSrgb]
    );
    assert_eq!(state.attachment_formats.depth, None);
    assert_eq!(state.dynamic_state, GraphicsDynamicState::None);
}

/// The four blend-factor fields and the two blend-op fields share one
/// macro each, so a swapped arm there is wrong in every field at once
/// and the single-value test above would only catch the arm it picked.
#[test]
fn every_blend_factor_and_blend_op_arm_reaches_the_rhi_attachment() {
    use {
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp as AlphaOpWire,
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp as ColorOpWire,
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor as DstAlphaWire,
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor as DstColorWire,
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor as SrcAlphaWire,
        EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor as SrcColorWire,
    };

    use crate::core::rhi::{BlendFactor, BlendOp, ColorBlendState};

    let factor_arms = [
        (
            SrcColorWire::Zero,
            DstColorWire::Zero,
            SrcAlphaWire::Zero,
            DstAlphaWire::Zero,
            BlendFactor::Zero,
        ),
        (
            SrcColorWire::One,
            DstColorWire::One,
            SrcAlphaWire::One,
            DstAlphaWire::One,
            BlendFactor::One,
        ),
        (
            SrcColorWire::SrcColor,
            DstColorWire::SrcColor,
            SrcAlphaWire::SrcColor,
            DstAlphaWire::SrcColor,
            BlendFactor::SrcColor,
        ),
        (
            SrcColorWire::OneMinusSrcColor,
            DstColorWire::OneMinusSrcColor,
            SrcAlphaWire::OneMinusSrcColor,
            DstAlphaWire::OneMinusSrcColor,
            BlendFactor::OneMinusSrcColor,
        ),
        (
            SrcColorWire::DstColor,
            DstColorWire::DstColor,
            SrcAlphaWire::DstColor,
            DstAlphaWire::DstColor,
            BlendFactor::DstColor,
        ),
        (
            SrcColorWire::OneMinusDstColor,
            DstColorWire::OneMinusDstColor,
            SrcAlphaWire::OneMinusDstColor,
            DstAlphaWire::OneMinusDstColor,
            BlendFactor::OneMinusDstColor,
        ),
        (
            SrcColorWire::SrcAlpha,
            DstColorWire::SrcAlpha,
            SrcAlphaWire::SrcAlpha,
            DstAlphaWire::SrcAlpha,
            BlendFactor::SrcAlpha,
        ),
        (
            SrcColorWire::OneMinusSrcAlpha,
            DstColorWire::OneMinusSrcAlpha,
            SrcAlphaWire::OneMinusSrcAlpha,
            DstAlphaWire::OneMinusSrcAlpha,
            BlendFactor::OneMinusSrcAlpha,
        ),
        (
            SrcColorWire::DstAlpha,
            DstColorWire::DstAlpha,
            SrcAlphaWire::DstAlpha,
            DstAlphaWire::DstAlpha,
            BlendFactor::DstAlpha,
        ),
        (
            SrcColorWire::OneMinusDstAlpha,
            DstColorWire::OneMinusDstAlpha,
            SrcAlphaWire::OneMinusDstAlpha,
            DstAlphaWire::OneMinusDstAlpha,
            BlendFactor::OneMinusDstAlpha,
        ),
        (
            SrcColorWire::ConstantColor,
            DstColorWire::ConstantColor,
            SrcAlphaWire::ConstantColor,
            DstAlphaWire::ConstantColor,
            BlendFactor::ConstantColor,
        ),
        (
            SrcColorWire::OneMinusConstantColor,
            DstColorWire::OneMinusConstantColor,
            SrcAlphaWire::OneMinusConstantColor,
            DstAlphaWire::OneMinusConstantColor,
            BlendFactor::OneMinusConstantColor,
        ),
        (
            SrcColorWire::ConstantAlpha,
            DstColorWire::ConstantAlpha,
            SrcAlphaWire::ConstantAlpha,
            DstAlphaWire::ConstantAlpha,
            BlendFactor::ConstantAlpha,
        ),
        (
            SrcColorWire::OneMinusConstantAlpha,
            DstColorWire::OneMinusConstantAlpha,
            SrcAlphaWire::OneMinusConstantAlpha,
            DstAlphaWire::OneMinusConstantAlpha,
            BlendFactor::OneMinusConstantAlpha,
        ),
        (
            SrcColorWire::SrcAlphaSaturate,
            DstColorWire::SrcAlphaSaturate,
            SrcAlphaWire::SrcAlphaSaturate,
            DstAlphaWire::SrcAlphaSaturate,
            BlendFactor::SrcAlphaSaturate,
        ),
    ];
    for (src_color, dst_color, src_alpha, dst_alpha, expected) in factor_arms {
        let mut wire = baseline_pipeline_state();
        wire.color_blend_enabled = true;
        wire.color_blend_src_color_factor = src_color;
        wire.color_blend_dst_color_factor = dst_color;
        wire.color_blend_src_alpha_factor = src_alpha;
        wire.color_blend_dst_alpha_factor = dst_alpha;
        let state = graphics_pipeline_state_from_wire(wire).expect("a buildable shape");
        match state.color_blend {
            ColorBlendState::Enabled(attachment) => {
                assert_eq!(attachment.src_color_blend_factor, expected);
                assert_eq!(attachment.dst_color_blend_factor, expected);
                assert_eq!(attachment.src_alpha_blend_factor, expected);
                assert_eq!(attachment.dst_alpha_blend_factor, expected);
            }
            other => panic!("expected blending on, got {other:?}"),
        }
    }

    let op_arms = [
        (ColorOpWire::Add, AlphaOpWire::Add, BlendOp::Add),
        (
            ColorOpWire::Subtract,
            AlphaOpWire::Subtract,
            BlendOp::Subtract,
        ),
        (
            ColorOpWire::ReverseSubtract,
            AlphaOpWire::ReverseSubtract,
            BlendOp::ReverseSubtract,
        ),
        (ColorOpWire::Min, AlphaOpWire::Min, BlendOp::Min),
        (ColorOpWire::Max, AlphaOpWire::Max, BlendOp::Max),
    ];
    for (color_op, alpha_op, expected) in op_arms {
        let mut wire = baseline_pipeline_state();
        wire.color_blend_enabled = true;
        wire.color_blend_color_op = color_op;
        wire.color_blend_alpha_op = alpha_op;
        let state = graphics_pipeline_state_from_wire(wire).expect("a buildable shape");
        match state.color_blend {
            ColorBlendState::Enabled(attachment) => {
                assert_eq!(attachment.color_blend_op, expected);
                assert_eq!(attachment.alpha_blend_op, expected);
            }
            other => panic!("expected blending on, got {other:?}"),
        }
    }
}

/// A depth attachment turns the test on with the wire's compare op and write
/// flag. Every compare op is driven through, so a swapped arm builds a
/// pipeline that orders fragments the other way and fails here.
#[test]
fn a_depth_attachment_carries_its_compare_op_and_write_flag() {
    use crate::core::rhi::{DepthCompareOp, DepthStencilState};
    use EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp as W;

    for (wire_op, rhi_op, depth_write) in [
        (W::Never, DepthCompareOp::Never, true),
        (W::Less, DepthCompareOp::Less, false),
        (W::Equal, DepthCompareOp::Equal, true),
        (W::LessOrEqual, DepthCompareOp::LessOrEqual, false),
        (W::Greater, DepthCompareOp::Greater, true),
        (W::NotEqual, DepthCompareOp::NotEqual, false),
        (W::GreaterOrEqual, DepthCompareOp::GreaterOrEqual, true),
        (W::Always, DepthCompareOp::Always, false),
    ] {
        let mut wire = baseline_pipeline_state();
        wire.depth_stencil_enabled = true;
        wire.attachment_depth_format = Some("depth32_float".to_string());
        wire.depth_compare_op = wire_op;
        wire.depth_write = depth_write;
        let state = graphics_pipeline_state_from_wire(wire).expect("a depth-tested pipeline");
        assert_eq!(
            state.depth_stencil,
            DepthStencilState::Enabled {
                depth_test: rhi_op,
                depth_write,
            }
        );
        assert_eq!(
            state.attachment_formats.depth,
            Some(TextureFormat::Depth32Float)
        );
    }
}

/// Up to four colour attachments, each format kept at its position: a
/// fragment output at location N lands in attachment N.
#[test]
fn several_colour_attachments_keep_their_formats_in_order() {
    let mut wire = baseline_pipeline_state();
    wire.attachment_color_formats = vec![
        "rgba16_float".to_string(),
        "rgba8_unorm".to_string(),
        "r32_float".to_string(),
        "rg16_float".to_string(),
    ];
    let state = graphics_pipeline_state_from_wire(wire).expect("four colour attachments");
    assert_eq!(
        state.attachment_formats.color,
        vec![
            TextureFormat::Rgba16Float,
            TextureFormat::Rgba8Unorm,
            TextureFormat::R32Float,
            TextureFormat::Rg16Float,
        ]
    );
}

/// The wire promises these refusals and nothing downstream enforces
/// them: an MSAA pipeline, one with no colour attachment, more than four or
/// a depth format among them, half of a depth attachment, a depth attachment
/// in a colour format, and either half of a vertex input are shapes a draw
/// over this op has no path for.
#[test]
fn a_pipeline_state_the_kernel_cannot_build_is_refused() {
    let mut multisampled = baseline_pipeline_state();
    multisampled.multisample_samples = 4;
    let message =
        graphics_pipeline_state_from_wire(multisampled).expect_err("MSAA must be refused");
    assert!(message.contains("single-sampled"), "{message}");

    let mut no_attachment = baseline_pipeline_state();
    no_attachment.attachment_color_formats = Vec::new();
    let message = graphics_pipeline_state_from_wire(no_attachment)
        .expect_err("no colour attachment must be refused");
    assert!(message.contains("1 to 4 colour attachments"), "{message}");

    let mut five_attachments = baseline_pipeline_state();
    five_attachments.attachment_color_formats = vec!["rgba8_unorm".to_string(); 5];
    let message = graphics_pipeline_state_from_wire(five_attachments)
        .expect_err("five colour attachments must be refused");
    assert!(message.contains("names 5 formats"), "{message}");

    let mut depth_among_colours = baseline_pipeline_state();
    depth_among_colours.attachment_color_formats =
        vec!["rgba8_unorm".to_string(), "depth32_float".to_string()];
    let message = graphics_pipeline_state_from_wire(depth_among_colours)
        .expect_err("a depth format among the colour formats must be refused");
    assert!(message.contains("a depth format"), "{message}");

    let mut test_without_attachment = baseline_pipeline_state();
    test_without_attachment.depth_stencil_enabled = true;
    let message = graphics_pipeline_state_from_wire(test_without_attachment)
        .expect_err("a depth test with no attachment must be refused");
    assert!(message.contains("no attachment_depth_format"), "{message}");

    let mut attachment_without_test = baseline_pipeline_state();
    attachment_without_test.attachment_depth_format = Some("depth32_float".to_string());
    let message = graphics_pipeline_state_from_wire(attachment_without_test)
        .expect_err("a depth attachment no test reads must be refused");
    assert!(message.contains("depth_stencil_enabled false"), "{message}");

    let mut colour_as_depth = baseline_pipeline_state();
    colour_as_depth.depth_stencil_enabled = true;
    colour_as_depth.attachment_depth_format = Some("rgba8_unorm".to_string());
    let message = graphics_pipeline_state_from_wire(colour_as_depth)
        .expect_err("a colour format as the depth attachment must be refused");
    assert!(message.contains("a colour format"), "{message}");

    let mut unnamed_depth_format = baseline_pipeline_state();
    unnamed_depth_format.depth_stencil_enabled = true;
    unnamed_depth_format.attachment_depth_format = Some("d32_sfloat".to_string());
    let message = graphics_pipeline_state_from_wire(unnamed_depth_format)
        .expect_err("a format the texture vocabulary does not name must be refused");
    assert!(message.contains("attachment_depth_format"), "{message}");

    let mut unowned_write_mask = baseline_pipeline_state();
    unowned_write_mask.color_write_mask = 0b1_0000;
    let message = graphics_pipeline_state_from_wire(unowned_write_mask)
        .expect_err("a bit no channel owns must be refused");
    assert!(message.contains("no colour channel owns"), "{message}");
}

fn vertex_binding(
    binding: u32,
    stride: u32,
) -> EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
        binding,
        stride,
        input_rate:
            EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Vertex,
    }
}

fn vertex_attribute(
    location: u32,
    binding: u32,
    offset: u32,
) -> EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
        location,
        binding,
        format:
            EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat::Rg32Float,
        offset,
    }
}

#[test]
fn a_vertex_input_reaches_the_rhi_pipeline_state_binding_for_binding() {
    let mut buffer_fed_vertices = baseline_pipeline_state();
    buffer_fed_vertices.vertex_input_bindings = vec![vertex_binding(0, 16)];
    buffer_fed_vertices.vertex_input_attributes =
        vec![vertex_attribute(0, 0, 0), vertex_attribute(1, 0, 8)];
    let state = graphics_pipeline_state_from_wire(buffer_fed_vertices)
        .expect("a self-consistent vertex input is accepted");
    let crate::core::rhi::VertexInputState::Buffers {
        bindings,
        attributes,
    } = state.vertex_input
    else {
        panic!("a declared vertex input must reach the RHI as buffers");
    };
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].stride, 16);
    assert_eq!(
        attributes
            .iter()
            .map(|attribute| (attribute.location, attribute.offset))
            .collect::<Vec<_>>(),
        vec![(0, 0), (1, 8)]
    );

    let state = graphics_pipeline_state_from_wire(baseline_pipeline_state())
        .expect("no vertex input is accepted");
    assert!(matches!(
        state.vertex_input,
        crate::core::rhi::VertexInputState::None
    ));
}

#[test]
fn a_vertex_input_that_disagrees_with_itself_is_refused_by_name() {
    let mut undeclared_binding = baseline_pipeline_state();
    undeclared_binding.vertex_input_bindings = vec![vertex_binding(0, 8)];
    undeclared_binding.vertex_input_attributes = vec![vertex_attribute(0, 1, 0)];
    let message = graphics_pipeline_state_from_wire(undeclared_binding)
        .expect_err("an attribute reading an undeclared binding must be refused");
    assert!(message.contains("location 0 reads binding 1"), "{message}");

    let mut repeated_binding = baseline_pipeline_state();
    repeated_binding.vertex_input_bindings = vec![vertex_binding(0, 8), vertex_binding(0, 8)];
    let message = graphics_pipeline_state_from_wire(repeated_binding)
        .expect_err("a binding declared twice must be refused");
    assert!(message.contains("binding 0 twice"), "{message}");

    let mut repeated_location = baseline_pipeline_state();
    repeated_location.vertex_input_bindings = vec![vertex_binding(0, 16)];
    repeated_location.vertex_input_attributes =
        vec![vertex_attribute(0, 0, 0), vertex_attribute(0, 0, 8)];
    let message = graphics_pipeline_state_from_wire(repeated_location)
        .expect_err("a location declared twice must be refused");
    assert!(message.contains("location 0 twice"), "{message}");

    let mut past_the_stride = baseline_pipeline_state();
    past_the_stride.vertex_input_bindings = vec![vertex_binding(0, 12)];
    past_the_stride.vertex_input_attributes = vec![vertex_attribute(0, 0, 8)];
    let message = graphics_pipeline_state_from_wire(past_the_stride)
        .expect_err("an attribute past its binding's stride must be refused");
    assert!(
        message.contains("bytes 8..16") && message.contains("stride of 12"),
        "{message}"
    );
}

#[test]
fn a_vertex_input_past_what_every_device_supports_is_refused_by_name() {
    let mut binding_past_the_floor = baseline_pipeline_state();
    binding_past_the_floor.vertex_input_bindings = vec![vertex_binding(16, 8)];
    let message = graphics_pipeline_state_from_wire(binding_past_the_floor)
        .expect_err("binding 16 is past the 16 bindings every device supports");
    assert!(
        message.contains("binding 16") && message.contains("0..16"),
        "{message}"
    );

    let mut stride_past_the_floor = baseline_pipeline_state();
    stride_past_the_floor.vertex_input_bindings = vec![vertex_binding(0, 2049)];
    let message = graphics_pipeline_state_from_wire(stride_past_the_floor)
        .expect_err("a stride past 2048 bytes must be refused");
    assert!(message.contains("stride of 2049"), "{message}");

    let mut location_past_the_floor = baseline_pipeline_state();
    location_past_the_floor.vertex_input_bindings = vec![vertex_binding(0, 8)];
    location_past_the_floor.vertex_input_attributes = vec![vertex_attribute(16, 0, 0)];
    let message = graphics_pipeline_state_from_wire(location_past_the_floor)
        .expect_err("location 16 is past the 16 attributes every device supports");
    assert!(message.contains("location 16"), "{message}");

    let mut offset_past_the_floor = baseline_pipeline_state();
    offset_past_the_floor.vertex_input_bindings = vec![vertex_binding(0, 0)];
    offset_past_the_floor.vertex_input_attributes = vec![vertex_attribute(0, 0, 2048)];
    let message = graphics_pipeline_state_from_wire(offset_past_the_floor)
        .expect_err("an attribute starting past byte 2047 must be refused");
    assert!(message.contains("starts at byte 2048"), "{message}");
}

#[test]
fn a_vertex_attribute_whose_addresses_would_be_misaligned_is_refused_by_name() {
    let mut misaligned_offset = baseline_pipeline_state();
    misaligned_offset.vertex_input_bindings = vec![vertex_binding(0, 12)];
    misaligned_offset.vertex_input_attributes = vec![vertex_attribute(0, 0, 2)];
    let message = graphics_pipeline_state_from_wire(misaligned_offset)
        .expect_err("a float attribute at byte 2 is misaligned");
    assert!(
        message.contains("at byte 2") && message.contains("multiples of 4"),
        "{message}"
    );

    let mut misaligned_stride = baseline_pipeline_state();
    misaligned_stride.vertex_input_bindings = vec![vertex_binding(0, 10)];
    misaligned_stride.vertex_input_attributes = vec![vertex_attribute(0, 0, 0)];
    let message = graphics_pipeline_state_from_wire(misaligned_stride)
        .expect_err("a 10-byte stride misaligns every other float vertex");
    assert!(message.contains("10-byte stride"), "{message}");

    let mut aligned = baseline_pipeline_state();
    aligned.vertex_input_bindings = vec![vertex_binding(0, 12)];
    aligned.vertex_input_attributes = vec![vertex_attribute(0, 0, 4)];
    graphics_pipeline_state_from_wire(aligned).expect("offset 4 of a 12-byte stride is aligned");
}
