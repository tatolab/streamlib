// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The vertex and index buffers a helper fills and a draw pulls from.
//!
//! A helper creates a geometry buffer from bytes it sends; the parent-wide
//! buffer map names it by surface id, as it names a tensor storage buffer. A
//! draw resolves every buffer it names and checks each against the kernel's
//! vertex input before anything binds, so an index past the end of a vertex
//! buffer is refused by name rather than read out of bounds on the GPU.

use super::super::handle_lifecycle::{EscalateHandleRegistry, RegisteredHandle};
use super::super::hex_encoded_wire_bytes::decode_hex;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestCreateGeometryBuffer,
    EscalateRequestRunGraphicsDraw, EscalateRequestRunGraphicsDrawDrawKind,
    EscalateRequestRunGraphicsDrawIndexBufferIndexType,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::{GpuContext, GpuContextLimitedAccess, OneOffAcquisitionShape};
use crate::core::error::{Error, Result};
use crate::core::rhi::{
    Buffer, BufferUsages, IndexType, VertexInputAttribute, VertexInputBinding, VertexInputRate,
    VertexInputState,
};
use crate::vulkan::rhi::VulkanBufferLike as _;

/// Create one geometry buffer filled with the helper's bytes, counted against
/// the node's one-offs of its size and usage, and answer the surface id it is
/// registered under.
pub(in super::super) fn handle_create_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestCreateGeometryBuffer,
) -> EscalateResponse {
    match create_geometry_buffer(sandbox, registry, &req) {
        Ok(handle_id) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id,
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("create_geometry_buffer refused: {e}"),
        }),
    }
}

fn create_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    req: &EscalateRequestCreateGeometryBuffer,
) -> Result<String> {
    let contents = decode_hex(&req.data_hex)
        .map_err(|e| Error::Configuration(format!("data_hex does not decode: {e}")))?;
    if contents.is_empty() {
        return Err(Error::Configuration(
            "data_hex is empty; a geometry buffer holds at least one byte".to_string(),
        ));
    }
    if req.usage.is_empty() {
        return Err(Error::Configuration(
            "usage is empty; a geometry buffer is bound as `vertex`, `index` or both".to_string(),
        ));
    }
    let usages = buffer_usages_of_the_wire(&req.usage);
    let byte_size = contents.len() as u64;
    registry.acquire_a_one_off_for_the_helper_counted_under_its_shape(
        sandbox,
        OneOffAcquisitionShape::Buffer { byte_size, usages },
        |full| {
            let host = full.host_inner();
            let buffer = host.acquire_buffer(byte_size, usages)?;
            let mapped = buffer.mapped_ptr();
            if mapped.is_null() {
                return Err(Error::GpuError(
                    "the geometry buffer allocated without a host mapping to fill it through"
                        .to_string(),
                ));
            }
            // SAFETY: `mapped` is the persistent HOST_VISIBLE | HOST_COHERENT
            // mapping of a buffer exactly `contents.len()` bytes long, which
            // nothing else can reach before it is registered below.
            unsafe { std::ptr::copy_nonoverlapping(contents.as_ptr(), mapped, contents.len()) };
            let handle_id = uuid::Uuid::new_v4().to_string();
            host.register_buffer_in_the_parent_wide_map(&handle_id, buffer.clone());
            Ok((handle_id, RegisteredHandle::Buffer { buffer }))
        },
    )
}

fn buffer_usages_of_the_wire(usage: &[EscalateGeometryBufferUsage]) -> BufferUsages {
    usage
        .iter()
        .fold(BufferUsages::NONE, |usages, wire| match wire {
            EscalateGeometryBufferUsage::Vertex => usages | BufferUsages::VERTEX,
            EscalateGeometryBufferUsage::Index => usages | BufferUsages::INDEX,
        })
}

/// One vertex buffer a draw binds: the kernel's binding it fills, the buffer
/// and the byte offset vertex 0 starts at.
pub(super) struct VertexBufferBoundForOneDraw {
    pub(super) binding: u32,
    pub(super) buffer: Buffer,
    pub(super) offset: u64,
}

/// The index buffer an indexed draw reads from.
pub(super) struct IndexBufferBoundForOneDraw {
    pub(super) buffer: Buffer,
    pub(super) offset: u64,
    pub(super) index_type: IndexType,
}

/// Every geometry buffer one draw binds, resolved and checked against the
/// kernel's vertex input. Holding it keeps each buffer alive across the render.
pub(super) struct GeometryBoundForOneDraw {
    pub(super) vertex_buffers: Vec<VertexBufferBoundForOneDraw>,
    pub(super) index_buffer: Option<IndexBufferBoundForOneDraw>,
}

/// Resolve the draw's vertex and index buffers and check that every vertex
/// and instance the draw reads lies inside them, before anything binds.
pub(super) fn resolve_and_check_the_geometry_of_one_draw(
    host_gpu_context: &GpuContext,
    vertex_input: &VertexInputState,
    req: &EscalateRequestRunGraphicsDraw,
) -> Result<GeometryBoundForOneDraw> {
    let (declared_bindings, declared_attributes): (&[VertexInputBinding], &[VertexInputAttribute]) =
        match vertex_input {
            VertexInputState::None => (&[], &[]),
            VertexInputState::Buffers {
                bindings,
                attributes,
            } => (bindings, attributes),
        };

    let mut vertex_buffers = Vec::with_capacity(req.vertex_buffers.len());
    for supplied in &req.vertex_buffers {
        if !declared_bindings
            .iter()
            .any(|declared| declared.binding == supplied.binding)
        {
            return Err(Error::Configuration(format!(
                "vertex_buffers names binding {}, which the kernel's vertex input does not \
                 declare (it declares {})",
                supplied.binding,
                declared_binding_list(declared_bindings)
            )));
        }
        if vertex_buffers
            .iter()
            .any(|bound: &VertexBufferBoundForOneDraw| bound.binding == supplied.binding)
        {
            return Err(Error::Configuration(format!(
                "vertex_buffers names binding {} twice",
                supplied.binding
            )));
        }
        let what = format!("vertex binding {}", supplied.binding);
        let buffer = resolve_geometry_buffer(
            host_gpu_context,
            &what,
            &supplied.surface_uuid,
            BufferUsages::VERTEX,
        )?;
        // Every attribute address is the offset plus a multiple of the stride
        // plus the attribute's own offset, and registration made the last two
        // multiples of each attribute's component size, so the offset must be
        // one too.
        let alignment = declared_attributes
            .iter()
            .filter(|attribute| attribute.binding == supplied.binding)
            .map(|attribute| u64::from(attribute.format.component_byte_size()))
            .max()
            .unwrap_or(1);
        let offset = parse_byte_offset_inside(&what, &supplied.offset, &buffer, alignment)?;
        vertex_buffers.push(VertexBufferBoundForOneDraw {
            binding: supplied.binding,
            buffer,
            offset,
        });
    }
    if let Some(missing) = declared_bindings.iter().find(|declared| {
        !vertex_buffers
            .iter()
            .any(|bound| bound.binding == declared.binding)
    }) {
        return Err(Error::Configuration(format!(
            "the kernel's vertex input declares binding {}, and vertex_buffers supplies no \
             buffer for it",
            missing.binding
        )));
    }

    let is_indexed = matches!(
        req.draw.kind,
        EscalateRequestRunGraphicsDrawDrawKind::DrawIndexed
    );
    let index_buffer = match (&req.index_buffer, is_indexed) {
        (Some(supplied), true) => {
            let index_type = match supplied.index_type {
                EscalateRequestRunGraphicsDrawIndexBufferIndexType::Uint16 => IndexType::Uint16,
                EscalateRequestRunGraphicsDrawIndexBufferIndexType::Uint32 => IndexType::Uint32,
            };
            let buffer = resolve_geometry_buffer(
                host_gpu_context,
                "the index buffer",
                &supplied.surface_uuid,
                BufferUsages::INDEX,
            )?;
            let offset = parse_byte_offset_inside(
                "the index buffer",
                &supplied.offset,
                &buffer,
                index_type.byte_size(),
            )?;
            Some(IndexBufferBoundForOneDraw {
                buffer,
                offset,
                index_type,
            })
        }
        (None, false) => None,
        (None, true) => {
            return Err(Error::Configuration(
                "an indexed draw names no index_buffer to read its indices from".to_string(),
            ));
        }
        (Some(_), false) => {
            return Err(Error::Configuration(
                "index_buffer is set on a non-indexed draw; set draw.kind to draw_indexed to \
                 read from it"
                    .to_string(),
            ));
        }
    };

    let geometry = GeometryBoundForOneDraw {
        vertex_buffers,
        index_buffer,
    };
    check_every_vertex_and_instance_the_draw_reads_is_in_bounds(
        &geometry,
        declared_bindings,
        declared_attributes,
        req,
    )?;
    Ok(geometry)
}

fn declared_binding_list(declared_bindings: &[VertexInputBinding]) -> String {
    if declared_bindings.is_empty() {
        return "none".to_string();
    }
    declared_bindings
        .iter()
        .map(|declared| declared.binding.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The geometry buffer `surface_id` names, refused unless it was created for
/// `role` — checked here, before its contents are read as that role.
fn resolve_geometry_buffer(
    host_gpu_context: &GpuContext,
    what: &str,
    surface_id: &str,
    role: BufferUsages,
) -> Result<Buffer> {
    let buffer = host_gpu_context
        .resolve_buffer_from_the_parent_wide_map_by_surface_id(surface_id)
        .map_err(|e| {
            Error::Configuration(format!(
                "{what} names surface {surface_id:?}, which is not a geometry buffer this graph \
                 can resolve: {e}"
            ))
        })?;
    buffer.vk_buffer_bound_as(role, || what.to_string())?;
    Ok(buffer)
}

/// The byte offset a draw binds `buffer` at, refused unless it lies inside the
/// buffer and is a multiple of `alignment` — what Vulkan requires of the
/// offset `vkCmdBindVertexBuffers` and `vkCmdBindIndexBuffer` are handed.
fn parse_byte_offset_inside(
    what: &str,
    offset: &str,
    buffer: &Buffer,
    alignment: u64,
) -> Result<u64> {
    let parsed = offset.parse::<u64>().map_err(|_| {
        Error::Configuration(format!(
            "{what}'s offset {offset:?} is not a byte count (a decimal string)"
        ))
    })?;
    if parsed >= buffer.byte_size() {
        return Err(Error::Configuration(format!(
            "{what}'s offset {parsed} is not inside the buffer, which holds {} byte(s)",
            buffer.byte_size()
        )));
    }
    if parsed % alignment != 0 {
        return Err(Error::Configuration(format!(
            "{what}'s offset {parsed} is not a multiple of {alignment} bytes, the size of each \
             component read from it"
        )));
    }
    Ok(parsed)
}

/// How many whole vertices (or instances) `binding` can be read for from a
/// buffer of `byte_size` bytes starting at `offset`: the last one reads only
/// as far as its furthest attribute, not a whole stride.
fn elements_readable_from_one_vertex_buffer(
    binding: &VertexInputBinding,
    attributes: &[VertexInputAttribute],
    byte_size: u64,
    offset: u64,
) -> u64 {
    let furthest_attribute_byte = attributes
        .iter()
        .filter(|attribute| attribute.binding == binding.binding)
        .map(|attribute| u64::from(attribute.offset) + u64::from(attribute.format.byte_size()))
        .max()
        .unwrap_or(0);
    let available = byte_size.saturating_sub(offset);
    if furthest_attribute_byte == 0 {
        return u64::MAX;
    }
    if available < furthest_attribute_byte {
        return 0;
    }
    match binding.stride {
        0 => u64::MAX,
        stride => (available - furthest_attribute_byte) / u64::from(stride) + 1,
    }
}

fn check_every_vertex_and_instance_the_draw_reads_is_in_bounds(
    geometry: &GeometryBoundForOneDraw,
    declared_bindings: &[VertexInputBinding],
    declared_attributes: &[VertexInputAttribute],
    req: &EscalateRequestRunGraphicsDraw,
) -> Result<()> {
    let draw = &req.draw;
    let instances_read_end = u64::from(draw.first_instance) + u64::from(draw.instance_count);
    let mut vertices_readable = u64::MAX;
    for bound in &geometry.vertex_buffers {
        let Some(declared) = declared_bindings
            .iter()
            .find(|declared| declared.binding == bound.binding)
        else {
            continue;
        };
        let readable = elements_readable_from_one_vertex_buffer(
            declared,
            declared_attributes,
            bound.buffer.byte_size(),
            bound.offset,
        );
        match declared.input_rate {
            VertexInputRate::Vertex => vertices_readable = vertices_readable.min(readable),
            VertexInputRate::Instance if instances_read_end > readable => {
                return Err(Error::Configuration(format!(
                    "the draw reads instances {}..{instances_read_end} and vertex binding {} \
                     holds {readable} instance(s)",
                    draw.first_instance, bound.binding
                )));
            }
            VertexInputRate::Instance => {}
        }
    }

    match &geometry.index_buffer {
        None => {
            let vertices_read_end = u64::from(draw.first_vertex) + u64::from(draw.vertex_count);
            if vertices_read_end > vertices_readable {
                return Err(Error::Configuration(format!(
                    "the draw reads vertices {}..{vertices_read_end} and its vertex buffers hold \
                     {vertices_readable} vertex(es)",
                    draw.first_vertex
                )));
            }
        }
        Some(index_buffer) => check_every_index_names_a_vertex_the_buffers_hold(
            index_buffer,
            draw.first_index,
            draw.index_count,
            draw.vertex_offset,
            vertices_readable,
        )?,
    }
    Ok(())
}

/// Read the draw's indices out of the index buffer's host mapping and refuse
/// the first one that, offset by `vertex_offset`, names a vertex the vertex
/// buffers do not hold.
fn check_every_index_names_a_vertex_the_buffers_hold(
    index_buffer: &IndexBufferBoundForOneDraw,
    first_index: u32,
    index_count: u32,
    vertex_offset: i32,
    vertices_readable: u64,
) -> Result<()> {
    let index_size = index_buffer.index_type.byte_size();
    // The offset is inside the buffer (checked when it was parsed) and a u32
    // count of at most 4-byte indices fits u64 many times over, so neither sum
    // can wrap.
    let read_start = index_buffer.offset + u64::from(first_index) * index_size;
    let read_end = read_start + u64::from(index_count) * index_size;
    let byte_size = index_buffer.buffer.byte_size();
    if read_end > byte_size {
        return Err(Error::Configuration(format!(
            "the draw reads indices {first_index}..{} and the index buffer holds {} from offset \
             {}",
            u64::from(first_index) + u64::from(index_count),
            byte_size.saturating_sub(index_buffer.offset) / index_size,
            index_buffer.offset
        )));
    }
    let mapped = index_buffer.buffer.mapped_ptr();
    if mapped.is_null() {
        return Err(Error::GpuError(
            "the index buffer has no host mapping to check its indices through".to_string(),
        ));
    }
    // SAFETY: a geometry buffer is a persistent HOST_VISIBLE | HOST_COHERENT
    // mapping of `byte_size` bytes, written once when it was created and never
    // by the GPU; `read_start..read_end` lies inside it, checked above.
    let index_bytes = unsafe {
        std::slice::from_raw_parts(
            mapped.add(read_start as usize).cast_const(),
            (read_end - read_start) as usize,
        )
    };
    let first_out_of_bounds = match index_buffer.index_type {
        IndexType::Uint16 => first_index_naming_no_vertex(
            index_bytes,
            u16::from_le_bytes,
            vertex_offset,
            vertices_readable,
        ),
        IndexType::Uint32 => first_index_naming_no_vertex(
            index_bytes,
            u32::from_le_bytes,
            vertex_offset,
            vertices_readable,
        ),
    };
    match first_out_of_bounds {
        None => Ok(()),
        Some((position, index, vertex)) => Err(Error::Configuration(format!(
            "index {} (value {index}, vertex_offset {vertex_offset}) names vertex {vertex}, and \
             the vertex buffers hold {vertices_readable} vertex(es)",
            u64::from(first_index) + position as u64
        ))),
    }
}

/// The position, value and vertex of the first index in `index_bytes` that,
/// offset by `vertex_offset`, names no vertex below `vertices_readable`.
fn first_index_naming_no_vertex<const N: usize, I: Into<u64>>(
    index_bytes: &[u8],
    decode: fn([u8; N]) -> I,
    vertex_offset: i32,
    vertices_readable: u64,
) -> Option<(usize, u64, i64)> {
    index_bytes
        .as_chunks::<N>()
        .0
        .iter()
        .enumerate()
        .find_map(|(position, bytes)| {
            let index: u64 = decode(*bytes).into();
            let vertex = index as i64 + i64::from(vertex_offset);
            (vertex < 0 || vertex as u64 >= vertices_readable).then_some((position, index, vertex))
        })
}
