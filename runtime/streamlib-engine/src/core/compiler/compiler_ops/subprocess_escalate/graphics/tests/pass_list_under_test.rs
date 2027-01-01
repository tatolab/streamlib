// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The draws and copies a test describes by surface id, and the
//! `declare_frame_program` op they become: every surface named once in the
//! list's resources, the copies before the draws at its front and those after
//! at its back.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGraphicsBindingKind, EscalateRequestCopyPass, EscalateRequestDeclareFrameProgram,
    EscalateRequestDrawPass, EscalateRequestDrawPassBinding, EscalateRequestDrawPassDraw,
    EscalateRequestDrawPassIndexBuffer, EscalateRequestDrawPassIndexRanges,
    EscalateRequestDrawPassIndexType, EscalateRequestDrawPassScissor,
    EscalateRequestDrawPassShadingRates, EscalateRequestDrawPassUniformBuffer,
    EscalateRequestDrawPassVertexBuffer, EscalateRequestDrawPassViewport, EscalateRequestExtent,
    EscalateRequestExtentRule, EscalateRequestFrameProgramResource, EscalateRequestPass,
    EscalateRequestPassTarget, EscalateRequestTargetLoadOp, EscalateRequestTargetStoreOp,
};

/// One resource a test's draw binds, by surface id.
#[derive(Debug, Clone)]
pub(super) struct DrawBindingUnderTest {
    pub(super) kind: EscalateGraphicsBindingKind,
    pub(super) name: String,
    pub(super) surface_uuid: String,
    pub(super) element: u32,
}

/// The geometry buffer one vertex input binding of a test's draw pulls from.
#[derive(Debug, Clone)]
pub(super) struct VertexBufferUnderTest {
    pub(super) binding: u32,
    pub(super) offset: String,
    pub(super) surface_uuid: String,
}

/// The geometry buffer an indexed test draw reads its indices from.
#[derive(Debug, Clone)]
pub(super) struct IndexBufferUnderTest {
    pub(super) index_type: EscalateRequestDrawPassIndexType,
    pub(super) offset: String,
    pub(super) surface_uuid: String,
}

/// One draw a test describes, each surface by its id: every target cleared
/// unless kept.
#[derive(Debug, Clone)]
pub(super) struct DrawUnderTest {
    pub(super) kernel_id: String,
    pub(super) bindings: Vec<DrawBindingUnderTest>,
    pub(super) vertex_buffers: Vec<VertexBufferUnderTest>,
    pub(super) color_target_uuids: Vec<String>,
    pub(super) color_target_mip_levels: Vec<u32>,
    pub(super) color_target_array_layers: Vec<u32>,
    pub(super) keep_color_targets: Vec<bool>,
    pub(super) keep_depth_target: bool,
    pub(super) extent_width: u32,
    pub(super) extent_height: u32,
    pub(super) push_constants_hex: String,
    pub(super) uniform_buffers: Vec<EscalateRequestDrawPassUniformBuffer>,
    pub(super) draw: EscalateRequestDrawPassDraw,
    pub(super) index_buffer: Option<IndexBufferUnderTest>,
    /// The surface id of the buffer of index ranges the draw reads.
    pub(super) index_ranges: Option<String>,
    pub(super) depth_target_uuid: Option<String>,
    /// The surface id of the texture of the rates the draw shades its tiles at.
    pub(super) shading_rates: Option<String>,
    pub(super) viewport: Option<EscalateRequestDrawPassViewport>,
    pub(super) scissor: Option<EscalateRequestDrawPassScissor>,
}

/// One copy a test describes, by surface id.
#[derive(Debug, Clone)]
pub(super) struct CopyUnderTest {
    pub(super) destination_surface_id: String,
    pub(super) source_surface_id: String,
}

/// A list of draws, with copies before and after them, a test sends as one
/// `declare_frame_program` op.
#[derive(Debug, Clone)]
pub(super) struct BatchUnderTest {
    pub(super) request_id: String,
    pub(super) draws: Vec<DrawUnderTest>,
    pub(super) copies_after_the_draws: Vec<CopyUnderTest>,
    pub(super) copies_before_the_draws: Vec<CopyUnderTest>,
    pub(super) frame_number: Option<u64>,
}

/// The resources of one list, each surface id once, in the order first named.
#[derive(Default)]
struct ResourcesUnderTest {
    surface_ids: Vec<String>,
}

impl ResourcesUnderTest {
    fn of(&mut self, surface_id: &str) -> u32 {
        let index = match self
            .surface_ids
            .iter()
            .position(|named| named == surface_id)
        {
            Some(index) => index,
            None => {
                self.surface_ids.push(surface_id.to_string());
                self.surface_ids.len() - 1
            }
        };
        u32::try_from(index).expect("a test names a handful of surfaces")
    }
}

/// `batch` as the one `declare_frame_program` op it is.
pub(super) fn frame_program_of(batch: BatchUnderTest) -> EscalateRequest {
    let mut resources = ResourcesUnderTest::default();
    let mut copy_pass = |copy: &CopyUnderTest, name: String| {
        EscalateRequestPass::Copy(EscalateRequestCopyPass {
            name: Some(name),
            source: resources.of(&copy.source_surface_id),
            destination: resources.of(&copy.destination_surface_id),
            enable_bit: None,
        })
    };
    let mut passes: Vec<EscalateRequestPass> = batch
        .copies_before_the_draws
        .iter()
        .enumerate()
        .map(|(index, copy)| copy_pass(copy, format!("copy {index} before this batch's draws")))
        .collect();
    let copies_after: Vec<EscalateRequestPass> = batch
        .copies_after_the_draws
        .iter()
        .enumerate()
        .map(|(index, copy)| copy_pass(copy, format!("copy {index} after this batch's draws")))
        .collect();
    for draw in &batch.draws {
        passes.push(EscalateRequestPass::Draw(Box::new(draw_pass_of(
            draw,
            &mut resources,
        ))));
    }
    passes.extend(copies_after);
    EscalateRequest::DeclareFrameProgram(EscalateRequestDeclareFrameProgram {
        resources: resources
            .surface_ids
            .into_iter()
            .map(EscalateRequestFrameProgramResource::SurfaceId)
            .collect(),
        passes,
        selectors: Vec::new(),
        extent: None,
        frame_number: batch.frame_number,
        request_id: batch.request_id,
        program: None,
    })
}

/// A target of `surface_id`, cleared to its kernel's default unless `kept`.
fn target_of(
    resources: &mut ResourcesUnderTest,
    surface_id: &str,
    mip_level: u32,
    array_layer: u32,
    kept: bool,
) -> EscalateRequestPassTarget {
    EscalateRequestPassTarget {
        resource: resources.of(surface_id),
        mip_level,
        array_layer,
        load: if kept {
            EscalateRequestTargetLoadOp::Load
        } else {
            EscalateRequestTargetLoadOp::Clear
        },
        clear_value: None,
        store: EscalateRequestTargetStoreOp::Store,
    }
}

/// `draw` as the draw pass it is, its surfaces named in `resources`.
fn draw_pass_of(
    draw: &DrawUnderTest,
    resources: &mut ResourcesUnderTest,
) -> EscalateRequestDrawPass {
    EscalateRequestDrawPass {
        draws: Vec::new(),
        name: None,
        kernel_id: draw.kernel_id.clone(),
        bindings: draw
            .bindings
            .iter()
            .map(|binding| EscalateRequestDrawPassBinding {
                kind: binding.kind,
                name: binding.name.clone(),
                resource: resources.of(&binding.surface_uuid),
                element: binding.element,
            })
            .collect(),
        color_targets: draw
            .color_target_uuids
            .iter()
            .enumerate()
            .map(|(index, surface_id)| {
                target_of(
                    resources,
                    surface_id,
                    draw.color_target_mip_levels
                        .get(index)
                        .copied()
                        .unwrap_or(0),
                    draw.color_target_array_layers
                        .get(index)
                        .copied()
                        .unwrap_or(0),
                    draw.keep_color_targets.get(index).copied().unwrap_or(false),
                )
            })
            .collect(),
        depth_target: draw
            .depth_target_uuid
            .as_deref()
            .map(|surface_id| target_of(resources, surface_id, 0, 0, draw.keep_depth_target)),
        shading_rates: draw.shading_rates.as_deref().map(|surface_id| {
            EscalateRequestDrawPassShadingRates {
                resource: resources.of(surface_id),
            }
        }),
        vertex_buffers: draw
            .vertex_buffers
            .iter()
            .map(|vertex_buffer| EscalateRequestDrawPassVertexBuffer {
                binding: vertex_buffer.binding,
                offset: vertex_buffer.offset.clone(),
                resource: resources.of(&vertex_buffer.surface_uuid),
            })
            .collect(),
        index_buffer: draw.index_buffer.as_ref().map(|index_buffer| {
            EscalateRequestDrawPassIndexBuffer {
                index_type: index_buffer.index_type.clone(),
                offset: index_buffer.offset.clone(),
                resource: resources.of(&index_buffer.surface_uuid),
            }
        }),
        index_ranges: draw.index_ranges.as_deref().map(|surface_id| {
            EscalateRequestDrawPassIndexRanges {
                resource: resources.of(surface_id),
            }
        }),
        draw: draw.draw.clone(),
        render_area: EscalateRequestExtentRule::Fixed(EscalateRequestExtent {
            width: draw.extent_width,
            height: draw.extent_height,
        }),
        push_constants_hex: draw.push_constants_hex.clone(),
        uniform_buffers: draw.uniform_buffers.clone(),
        scissor: draw.scissor.clone(),
        viewport: draw.viewport.clone(),
        enable_bit: None,
        slots: Default::default(),
    }
}
