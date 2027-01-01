// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The meshes a helper names in its vertex buffers, and a draw taken apart by them for a recording
//! that counts each.

use std::sync::Arc;

use super::super::handle_lifecycle::{
    EscalateHandleRegistry, HelperBuffersReadOrWritten, IndicesADrawReads,
};
use super::super::pass_lists::DrawCountsForOneTick;
use super::geometry_buffers::{GeometryBoundForOneDraw, geometry_buffer_the_helper_holds};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestNameTheMeshesOfAVertexBuffer;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::error::Result;
use crate::core::rhi::{
    BufferUsages, IndexRange, MeshesNamedInAVertexBuffer, MeshesOfADraw, PrimitiveTopology,
};
use crate::vulkan::rhi::{VulkanBufferLike as _, VulkanGraphicsKernel};

/// Keep the names of the meshes a vertex buffer the helper holds is filled with, in place of those
/// it had; none forgets them.
pub(in super::super) fn handle_name_the_meshes_of_a_vertex_buffer(
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestNameTheMeshesOfAVertexBuffer,
) -> EscalateResponse {
    let EscalateRequestNameTheMeshesOfAVertexBuffer {
        request_id: _,
        surface_id,
        first_vertices,
        names,
    } = req;
    let named = MeshesNamedInAVertexBuffer::beginning_at(first_vertices, names).and_then(|named| {
        geometry_buffer_the_helper_holds(registry, "the naming of meshes", &surface_id)?
            .vk_buffer_bound_as(BufferUsages::VERTEX, || {
                "the buffer whose meshes are named".to_owned()
            })?;
        registry
            .hold_the_helper_buffers()
            .name_the_meshes_of_the_vertex_buffer(&surface_id, named);
        Ok(())
    });
    match named {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: surface_id,
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("name_the_meshes_of_a_vertex_buffer refused: {e}"),
        }),
    }
}

/// The draw of `geometry` reading by `counts`, taken apart by the meshes named in the vertex buffer
/// it pulls from. `None` where the helper named none there, and for a draw that reads no indices or
/// draws no separate triangles. `None` too for several instances whose order shows: a draw draws
/// every mesh of one instance before the next, and its parts every instance of one mesh.
pub(super) fn meshes_of_one_draw<'list>(
    geometry_buffers: &mut HelperBuffersReadOrWritten,
    geometry: &GeometryBoundForOneDraw,
    kernel: &VulkanGraphicsKernel,
    counts: DrawCountsForOneTick,
    surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
) -> Result<Option<Arc<MeshesOfADraw>>> {
    let Some(index_buffer) = geometry
        .index_buffer
        .as_ref()
        .filter(|_| kernel.topology() == PrimitiveTopology::TriangleList)
        .filter(|_| counts.instance_count <= 1 || !kernel.draws_by_the_order_of_its_triangles())
    else {
        return Ok(None);
    };
    let mut named = None;
    for vertex_buffer in &geometry.vertex_buffers {
        let surface_id = surface_id_of(vertex_buffer.resource)?;
        named = named.or_else(|| geometry_buffers.meshes_named_in_the_vertex_buffer(surface_id));
    }
    let Some(named) = named else {
        return Ok(None);
    };
    let stretches = geometry_buffers
        .index_bytes_kept_on_the_host()
        .stretches_of_one_mesh(
            surface_id_of(index_buffer.resource)?,
            IndicesADrawReads {
                offset: index_buffer.offset,
                index_type: index_buffer.index_type,
                first_index: counts.first_index,
                index_count: counts.index_count,
                vertex_offset: counts.vertex_offset,
            },
            &named,
        )?;
    let the_calls_own = [IndexRange {
        first_index: counts.first_index,
        index_count: counts.index_count,
    }];
    Ok(MeshesOfADraw::of_a_draw_reading(
        geometry.index_ranges.as_deref().unwrap_or(&the_calls_own),
        counts.first_index,
        &stretches,
        named,
    )
    .map(Arc::new))
}
