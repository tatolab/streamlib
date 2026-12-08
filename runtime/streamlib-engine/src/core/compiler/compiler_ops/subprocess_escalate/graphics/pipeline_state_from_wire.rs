// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The RHI pipeline state a graphics kernel's wire registration names.

use super::super::acquisition::parse_texture_format;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestRegisterGraphicsKernelPipelineState,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,
    EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
    EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace,
    EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode,
    EscalateRequestRegisterGraphicsKernelPipelineStateTopology,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding,
    EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate,
};

/// One arm-for-arm mapping from a wire blend-factor enum to the RHI's.
///
/// A macro rather than a function per enum: the wire carries four separate
/// factor enums with identical arms, and four hand-written copies of the same
/// fifteen-arm match is four things to keep in step.
macro_rules! blend_factor_from_wire {
    ($enum:ident, $value:expr) => {{
        use $enum as W;

        use crate::core::rhi::BlendFactor;
        match $value {
            W::Zero => BlendFactor::Zero,
            W::One => BlendFactor::One,
            W::SrcColor => BlendFactor::SrcColor,
            W::OneMinusSrcColor => BlendFactor::OneMinusSrcColor,
            W::DstColor => BlendFactor::DstColor,
            W::OneMinusDstColor => BlendFactor::OneMinusDstColor,
            W::SrcAlpha => BlendFactor::SrcAlpha,
            W::OneMinusSrcAlpha => BlendFactor::OneMinusSrcAlpha,
            W::DstAlpha => BlendFactor::DstAlpha,
            W::OneMinusDstAlpha => BlendFactor::OneMinusDstAlpha,
            W::ConstantColor => BlendFactor::ConstantColor,
            W::OneMinusConstantColor => BlendFactor::OneMinusConstantColor,
            W::ConstantAlpha => BlendFactor::ConstantAlpha,
            W::OneMinusConstantAlpha => BlendFactor::OneMinusConstantAlpha,
            W::SrcAlphaSaturate => BlendFactor::SrcAlphaSaturate,
        }
    }};
}

/// One arm-for-arm mapping from a wire blend-op enum to the RHI's, for the same
/// reason [`blend_factor_from_wire`] is a macro.
macro_rules! blend_op_from_wire {
    ($enum:ident, $value:expr) => {{
        use $enum as W;

        use crate::core::rhi::BlendOp;
        match $value {
            W::Add => BlendOp::Add,
            W::Subtract => BlendOp::Subtract,
            W::ReverseSubtract => BlendOp::ReverseSubtract,
            W::Min => BlendOp::Min,
            W::Max => BlendOp::Max,
        }
    }};
}

/// The most colour attachments a graphics kernel declares: Vulkan's floor for
/// `maxColorAttachments`, so a kernel that builds on one device builds on all.
const MOST_COLOR_ATTACHMENTS_A_KERNEL_DECLARES: usize = 4;

/// Flatten the wire's one-level pipeline state into the RHI's nested one.
///
/// The wire is flat because JSON has no sum types: every field is present and
/// the flags decide which ones mean anything. The RHI's sum types are what the
/// pipeline is actually built from, so the two shapes meet here.
///
/// Refuses what a draw over this op has no path for — MSAA beyond one sample,
/// no colour attachment or more than [`MOST_COLOR_ATTACHMENTS_A_KERNEL_DECLARES`],
/// half of a depth attachment, an `attachment_depth_format` naming a colour
/// format or an `attachment_color_formats` entry naming a depth one, a vertex
/// input that disagrees with itself, a colour format the texture vocabulary
/// doesn't name, and a write mask naming a bit no channel owns.
pub(super) fn graphics_pipeline_state_from_wire(
    p: EscalateRequestRegisterGraphicsKernelPipelineState,
) -> std::result::Result<crate::core::rhi::GraphicsPipelineState, String> {
    use crate::core::rhi::{
        AttachmentFormats, ColorBlendAttachment, ColorBlendState, ColorWriteMask, CullMode,
        DepthStencilState, FrontFace, GraphicsDynamicState, GraphicsPipelineState,
        MultisampleState, PolygonMode, PrimitiveTopology, RasterizationState,
    };

    if p.multisample_samples != 1 {
        return Err(format!(
            "multisample_samples is {}; the graphics kernel builds single-sampled pipelines only",
            p.multisample_samples
        ));
    }
    if p.attachment_color_formats.is_empty()
        || p.attachment_color_formats.len() > MOST_COLOR_ATTACHMENTS_A_KERNEL_DECLARES
    {
        return Err(format!(
            "attachment_color_formats names {} formats; a graphics kernel draws into 1 to \
             {MOST_COLOR_ATTACHMENTS_A_KERNEL_DECLARES} colour attachments, the most every \
             Vulkan device attaches",
            p.attachment_color_formats.len()
        ));
    }
    // A depth attachment with no test would be cleared and stored for nothing,
    // and a test with no attachment has nothing to compare against, so the two
    // halves arrive together or not at all.
    let depth_format = match (&p.attachment_depth_format, p.depth_stencil_enabled) {
        (None, false) => None,
        (Some(format), true) => {
            let format = parse_texture_format(format)
                .map_err(|e| format!("attachment_depth_format: {e}"))?;
            if !format.is_depth() {
                return Err(format!(
                    "attachment_depth_format is {:?}, a colour format; a depth attachment takes \
                     a depth format such as {}",
                    format.wire_name(),
                    crate::core::rhi::TextureFormat::Depth32Float.wire_name()
                ));
            }
            Some(format)
        }
        (None, true) => {
            return Err(
                "depth_stencil_enabled is set with no attachment_depth_format, so the depth test \
                 has no attachment to compare against"
                    .to_string(),
            );
        }
        (Some(_), false) => {
            return Err(
                "attachment_depth_format names a depth attachment with depth_stencil_enabled \
                 false; a depth attachment no test reads would be cleared and stored for nothing"
                    .to_string(),
            );
        }
    };

    let vertex_input =
        vertex_input_state_from_wire(&p.vertex_input_bindings, &p.vertex_input_attributes)?;

    let topology = match p.topology {
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::PointList => {
            PrimitiveTopology::PointList
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::LineList => {
            PrimitiveTopology::LineList
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::LineStrip => {
            PrimitiveTopology::LineStrip
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleList => {
            PrimitiveTopology::TriangleList
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleStrip => {
            PrimitiveTopology::TriangleStrip
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateTopology::TriangleFan => {
            PrimitiveTopology::TriangleFan
        }
    };

    let rasterization = RasterizationState {
        polygon_mode: match p.rasterization_polygon_mode {
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Fill => {
                PolygonMode::Fill
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Line => {
                PolygonMode::Line
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationPolygonMode::Point => {
                PolygonMode::Point
            }
        },
        cull_mode: match p.rasterization_cull_mode {
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::None => {
                CullMode::None
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Front => {
                CullMode::Front
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::Back => {
                CullMode::Back
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationCullMode::FrontAndBack => {
                CullMode::FrontAndBack
            }
        },
        front_face: match p.rasterization_front_face {
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::CounterClockwise => {
                FrontFace::CounterClockwise
            }
            EscalateRequestRegisterGraphicsKernelPipelineStateRasterizationFrontFace::Clockwise => {
                FrontFace::Clockwise
            }
        },
        line_width: p.rasterization_line_width,
    };

    let color_write_mask = ColorWriteMask::from_bits(p.color_write_mask).ok_or_else(|| {
        format!(
            "color_write_mask {:#b} sets a bit no colour channel owns (1 = R, 2 = G, 4 = B, \
             8 = A)",
            p.color_write_mask
        )
    })?;
    let color_blend = if p.color_blend_enabled {
        ColorBlendState::Enabled(ColorBlendAttachment {
            src_color_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcColorFactor,
                p.color_blend_src_color_factor
            ),
            dst_color_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstColorFactor,
                p.color_blend_dst_color_factor
            ),
            color_blend_op: blend_op_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendColorOp,
                p.color_blend_color_op
            ),
            src_alpha_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendSrcAlphaFactor,
                p.color_blend_src_alpha_factor
            ),
            dst_alpha_blend_factor: blend_factor_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendDstAlphaFactor,
                p.color_blend_dst_alpha_factor
            ),
            alpha_blend_op: blend_op_from_wire!(
                EscalateRequestRegisterGraphicsKernelPipelineStateColorBlendAlphaOp,
                p.color_blend_alpha_op
            ),
            color_write_mask,
        })
    } else {
        ColorBlendState::Disabled { color_write_mask }
    };

    let mut color = Vec::with_capacity(p.attachment_color_formats.len());
    for format in &p.attachment_color_formats {
        let format =
            parse_texture_format(format).map_err(|e| format!("attachment_color_formats: {e}"))?;
        if format.is_depth() {
            return Err(format!(
                "attachment_color_formats names {}, a depth format; a depth target is declared \
                 with attachment_depth_format",
                format.wire_name()
            ));
        }
        color.push(format);
    }
    let attachment_formats = AttachmentFormats {
        color,
        depth: depth_format,
    };
    let depth_stencil = if depth_format.is_some() {
        DepthStencilState::Enabled {
            depth_test: depth_compare_op_from_wire(p.depth_compare_op),
            depth_write: p.depth_write,
        }
    } else {
        DepthStencilState::Disabled
    };

    let dynamic_state = match p.dynamic_state {
        EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState::None => {
            GraphicsDynamicState::None
        }
        EscalateRequestRegisterGraphicsKernelPipelineStateDynamicState::ViewportScissor => {
            GraphicsDynamicState::ViewportScissor
        }
    };

    Ok(GraphicsPipelineState {
        topology,
        vertex_input,
        rasterization,
        multisample: MultisampleState {
            samples: p.multisample_samples,
        },
        depth_stencil,
        color_blend,
        attachment_formats,
        dynamic_state,
    })
}

fn depth_compare_op_from_wire(
    op: EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp,
) -> crate::core::rhi::DepthCompareOp {
    use crate::core::rhi::DepthCompareOp;
    use EscalateRequestRegisterGraphicsKernelPipelineStateDepthCompareOp as W;
    match op {
        W::Never => DepthCompareOp::Never,
        W::Less => DepthCompareOp::Less,
        W::Equal => DepthCompareOp::Equal,
        W::LessOrEqual => DepthCompareOp::LessOrEqual,
        W::Greater => DepthCompareOp::Greater,
        W::NotEqual => DepthCompareOp::NotEqual,
        W::GreaterOrEqual => DepthCompareOp::GreaterOrEqual,
        W::Always => DepthCompareOp::Always,
    }
}

/// The RHI vertex input the wire's two flat arrays describe, refusing
/// attributes that name a binding the arrays do not declare, a binding or a
/// location declared twice, and an attribute reaching past its binding's
/// stride. Both arrays empty is a vertex stage that makes its own positions.
/// The vertex-input limits every Vulkan device guarantees at least
/// (`maxVertexInputBindings`, `maxVertexInputAttributes`,
/// `maxVertexInputBindingStride`, `maxVertexInputAttributeOffset`). A wire
/// shape is held to these floors so a pipeline is never created past what the
/// device it lands on supports.
const VERTEX_INPUT_BINDINGS_EVERY_DEVICE_SUPPORTS: u32 = 16;
const VERTEX_INPUT_ATTRIBUTES_EVERY_DEVICE_SUPPORTS: u32 = 16;
const VERTEX_INPUT_BINDING_STRIDE_EVERY_DEVICE_SUPPORTS: u32 = 2048;
const VERTEX_INPUT_ATTRIBUTE_OFFSET_EVERY_DEVICE_SUPPORTS: u32 = 2047;

fn vertex_input_state_from_wire(
    wire_bindings: &[EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding],
    wire_attributes: &[EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute],
) -> std::result::Result<crate::core::rhi::VertexInputState, String> {
    use crate::core::rhi::{
        VertexAttributeFormat, VertexInputAttribute, VertexInputBinding, VertexInputRate,
        VertexInputState,
    };
    use EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat as W;

    if wire_bindings.is_empty() && wire_attributes.is_empty() {
        return Ok(VertexInputState::None);
    }
    let mut bindings: Vec<VertexInputBinding> = Vec::with_capacity(wire_bindings.len());
    for wire in wire_bindings {
        if wire.binding >= VERTEX_INPUT_BINDINGS_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "vertex_input_bindings declares binding {}, and bindings run 0..\
                 {VERTEX_INPUT_BINDINGS_EVERY_DEVICE_SUPPORTS} on every device",
                wire.binding
            ));
        }
        if wire.stride > VERTEX_INPUT_BINDING_STRIDE_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "binding {}'s stride of {} is past the \
                 {VERTEX_INPUT_BINDING_STRIDE_EVERY_DEVICE_SUPPORTS} bytes every device supports",
                wire.binding, wire.stride
            ));
        }
        if bindings.iter().any(|b| b.binding == wire.binding) {
            return Err(format!(
                "vertex_input_bindings declares binding {} twice",
                wire.binding
            ));
        }
        bindings.push(VertexInputBinding {
            binding: wire.binding,
            stride: wire.stride,
            input_rate: match wire.input_rate {
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Vertex => {
                    VertexInputRate::Vertex
                }
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Instance => {
                    VertexInputRate::Instance
                }
            },
        });
    }
    let mut attributes: Vec<VertexInputAttribute> = Vec::with_capacity(wire_attributes.len());
    for wire in wire_attributes {
        if wire.location >= VERTEX_INPUT_ATTRIBUTES_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "vertex_input_attributes declares location {}, and locations run 0..\
                 {VERTEX_INPUT_ATTRIBUTES_EVERY_DEVICE_SUPPORTS} on every device",
                wire.location
            ));
        }
        if wire.offset > VERTEX_INPUT_ATTRIBUTE_OFFSET_EVERY_DEVICE_SUPPORTS {
            return Err(format!(
                "vertex input location {} starts at byte {}, past the \
                 {VERTEX_INPUT_ATTRIBUTE_OFFSET_EVERY_DEVICE_SUPPORTS} every device supports",
                wire.location, wire.offset
            ));
        }
        let Some(binding) = bindings.iter().find(|b| b.binding == wire.binding) else {
            return Err(format!(
                "vertex input location {} reads binding {}, which vertex_input_bindings does not \
                 declare",
                wire.location, wire.binding
            ));
        };
        if attributes.iter().any(|a| a.location == wire.location) {
            return Err(format!(
                "vertex_input_attributes declares location {} twice",
                wire.location
            ));
        }
        let format = match wire.format {
            W::R32Float => VertexAttributeFormat::R32Float,
            W::R32Sint => VertexAttributeFormat::R32Sint,
            W::R32Uint => VertexAttributeFormat::R32Uint,
            W::Rg32Float => VertexAttributeFormat::Rg32Float,
            W::Rg32Sint => VertexAttributeFormat::Rg32Sint,
            W::Rg32Uint => VertexAttributeFormat::Rg32Uint,
            W::Rgb32Float => VertexAttributeFormat::Rgb32Float,
            W::Rgb32Sint => VertexAttributeFormat::Rgb32Sint,
            W::Rgb32Uint => VertexAttributeFormat::Rgb32Uint,
            W::Rgba32Float => VertexAttributeFormat::Rgba32Float,
            W::Rgba32Sint => VertexAttributeFormat::Rgba32Sint,
            W::Rgba32Uint => VertexAttributeFormat::Rgba32Uint,
            W::Rgba8Snorm => VertexAttributeFormat::Rgba8Snorm,
            W::Rgba8Unorm => VertexAttributeFormat::Rgba8Unorm,
        };
        let component_size = format.component_byte_size();
        if wire.offset % component_size != 0 || binding.stride % component_size != 0 {
            return Err(format!(
                "vertex input location {} reads its {component_size}-byte components at byte {} \
                 of a {}-byte stride; both must be multiples of {component_size}, or the \
                 attribute's addresses are misaligned",
                wire.location, wire.offset, binding.stride
            ));
        }
        let attribute_end = u64::from(wire.offset) + u64::from(format.byte_size());
        if binding.stride != 0 && attribute_end > u64::from(binding.stride) {
            return Err(format!(
                "vertex input location {} reads bytes {}..{attribute_end} of each vertex, past \
                 binding {}'s stride of {}",
                wire.location, wire.offset, wire.binding, binding.stride
            ));
        }
        attributes.push(VertexInputAttribute {
            location: wire.location,
            binding: wire.binding,
            format,
            offset: wire.offset,
        });
    }
    Ok(VertexInputState::Buffers {
        bindings,
        attributes,
    })
}
