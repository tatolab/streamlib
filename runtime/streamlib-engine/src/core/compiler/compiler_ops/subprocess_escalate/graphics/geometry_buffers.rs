// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The vertex and index buffers a helper fills and a draw pulls from.
//!
//! A helper creates a geometry buffer, every byte zero, and fills it, whole or
//! in part and as often as it likes, through a pixel buffer it acquired and
//! wrote: the parent copies from that pixel buffer on the GPU into the
//! geometry buffer's DEVICE_LOCAL memory, which no host mapping reaches, so the
//! helper never reaches the geometry buffer's memory. A draw resolves every
//! buffer it names among those the drawing helper holds and checks each
//! against the kernel's vertex input before anything binds, so an index past
//! the end of a vertex buffer is refused by name rather than read out of
//! bounds on the GPU. The check reads a host copy of each index buffer, which
//! the refill writes too, and skips a range it already passed, so a draw
//! never reads geometry back from GPU memory. A batch of draws holds the
//! helper's geometry buffers from that check through its submit, and notes its
//! submission as one reading them. A refill is submitted to the queue the draws
//! run on, behind every one submitted before it and ahead of every one after,
//! and waits for none of them; past the bytes a helper's refills may hold
//! staged at once, it waits for every such submission to complete with the
//! buffers let go, then holds them for its copy. Either way no refill lands
//! while a draw reads the buffer.

use std::sync::Arc;

use super::super::handle_lifecycle::{
    EscalateHandleRegistry, HelperBuffersReadOrWritten, IndexBytesKeptOnTheHost, IndexRangeChecked,
    RegisteredHandle,
};
use super::super::pass_lists::DrawCountsForOneTick;
use super::helper_buffers_rewritten_once_unread::hold_the_helper_buffers_once_no_submission_reads_their_geometry;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestCreateGeometryBuffer,
    EscalateRequestDrawPassDrawKind, EscalateRequestDrawPassIndexBuffer,
    EscalateRequestDrawPassIndexRanges, EscalateRequestDrawPassIndexType,
    EscalateRequestDrawPassVertexBuffer, EscalateRequestRefillGeometryBuffer,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseErr, EscalateResponseOk,
};
use crate::core::context::{GpuContext, GpuContextLimitedAccess, OneOffAcquisitionShape};
use crate::core::error::{Error, Result};
use crate::core::rhi::{
    Buffer, BufferUsages, GpuQueueSubmissionsSnapshot, IndexRange, IndexType, PixelBuffer,
    PrimitiveTopology, VertexInputAttribute, VertexInputBinding, VertexInputRate, VertexInputState,
};
use crate::vulkan::rhi::{VulkanBufferLike as _, VulkanGraphicsKernel};

/// Create one geometry buffer, every byte zero, counted against the node's
/// one-offs of its size and usage, and answer the surface id it is registered
/// under.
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
    let byte_size = parse_byte_count("byte_size", &req.byte_size)?;
    if byte_size == 0 {
        return Err(Error::Configuration(
            "byte_size is 0; a geometry buffer holds at least one byte".to_string(),
        ));
    }
    if req.usage.is_empty() {
        return Err(Error::Configuration(
            "usage is empty; a geometry buffer is some of `vertex`, `index`, `storage` and \
             `acceleration_structure_input`"
                .to_string(),
        ));
    }
    let usages = buffer_usages_of_the_wire(&req.usage);
    if usages.contains(BufferUsages::STORAGE) {
        if usages == BufferUsages::STORAGE {
            return Err(Error::Configuration(
                "usage is `storage` alone, and a geometry buffer is read by a draw or a scene's \
                 build too; acquire a storage buffer instead"
                    .to_string(),
            ));
        }
        if usages.contains(BufferUsages::INDEX) {
            return Err(Error::Configuration(
                "usage names `index` and `storage`; a draw's indices are checked against what the \
                 buffer was filled with, which a kernel's writes would change unseen"
                    .to_string(),
            ));
        }
    }
    let handle_id = registry.acquire_a_one_off_for_the_helper_counted_under_its_shape(
        sandbox,
        OneOffAcquisitionShape::Buffer { byte_size, usages },
        |full| {
            let host = full.host_inner();
            let buffer = host.acquire_geometry_buffer(byte_size, usages)?;
            // Zeroed before anything can reach it, so a draw never reads what
            // the memory last held for somebody else.
            buffer.zero_every_byte_on_the_gpu()?;
            let handle_id = uuid::Uuid::new_v4().to_string();
            host.register_buffer_in_the_parent_wide_map(&handle_id, buffer.clone());
            Ok((handle_id, RegisteredHandle::Buffer { buffer }))
        },
    )?;
    // Kept once the acquisition's lock is let go, since a draw takes the
    // geometry hold before that lock; the helper learns the id only from this
    // answer, so nothing refills or draws on the buffer before the copy exists.
    if usages.contains(BufferUsages::INDEX) {
        registry
            .hold_the_helper_buffers()
            .index_bytes_kept_on_the_host()
            .keep_a_zeroed_copy(&handle_id, byte_size as usize);
    }
    Ok(handle_id)
}

/// Copy the bytes the helper wrote into a pixel buffer it holds into a
/// geometry buffer it holds, behind every submission of the helper's draws that
/// read its geometry buffers.
pub(in super::super) fn handle_refill_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    rid: String,
    req: EscalateRequestRefillGeometryBuffer,
) -> EscalateResponse {
    match refill_geometry_buffer(sandbox, registry, &req) {
        Ok(()) => EscalateResponse::Ok(EscalateResponseOk {
            request_id: rid,
            handle_id: req.surface_id,
            ..Default::default()
        }),
        Err(e) => EscalateResponse::Err(EscalateResponseErr {
            request_id: rid,
            message: format!("refill_geometry_buffer refused: {e}"),
        }),
    }
}

fn refill_geometry_buffer(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    req: &EscalateRequestRefillGeometryBuffer,
) -> Result<()> {
    let byte_offset = parse_byte_count("byte_offset", &req.byte_offset)?;
    let byte_count = parse_byte_count("byte_count", &req.byte_count)?;
    let destination = geometry_buffer_the_helper_holds(registry, "the refill", &req.surface_id)?;
    let staging =
        registry.read_the_one_off_held_under(&req.staging_surface_id, |held| match held {
            Some(RegisteredHandle::PixelBuffer(staging)) => Ok(staging.clone()),
            _ => Err(Error::Configuration(format!(
                "staging_surface_id {:?} names no pixel buffer this helper holds",
                req.staging_surface_id
            ))),
        })?;
    let staging_size = staging.plane_size(0);
    if byte_count > staging_size {
        return Err(Error::Configuration(format!(
            "byte_count {byte_count} is more than the {staging_size} byte(s) the staging pixel \
             buffer holds"
        )));
    }
    if byte_offset
        .checked_add(byte_count)
        .is_none_or(|end| end > destination.byte_size())
    {
        return Err(Error::Configuration(format!(
            "{byte_count} byte(s) from byte {byte_offset} do not fit the geometry buffer, which \
             holds {}",
            destination.byte_size()
        )));
    }
    let host_gpu_context = sandbox.host_inner();
    // The stagings of the refills that have completed, which nothing else lets
    // go of while a helper uploads a scene and draws nothing.
    host_gpu_context.let_go_of_pass_list_holds_whose_submission_completed();
    let mut geometry_buffers = registry.hold_the_helper_buffers();
    let is_submitted_behind_the_draws =
        geometry_buffers.a_refill_fits_beside_those_in_flight(byte_count, |refill| {
            host_gpu_context
                .device()
                .every_queue_submission_in_snapshot_has_completed(refill)
                .unwrap_or(false)
        });
    if is_submitted_behind_the_draws {
        return submit_a_refill_behind_the_draws(
            host_gpu_context,
            &mut geometry_buffers,
            &req.surface_id,
            &destination,
            byte_offset,
            &bytes_read_from_the_staging(&staging, byte_count as usize)?,
        );
    }
    drop(geometry_buffers);
    let mut geometry_buffers =
        hold_the_helper_buffers_once_no_submission_reads_their_geometry(sandbox, registry)?;
    geometry_buffers.note_a_refill_or_a_release();
    let index_bytes_kept_on_the_host = geometry_buffers.index_bytes_kept_on_the_host();
    let host_copy = index_bytes_kept_on_the_host
        .host_copy_range_to_refill_forgetting_what_passed_there(
            &req.surface_id,
            byte_offset as usize,
            byte_count as usize,
        )?;
    let staging_is_a_copy_source = staging.buffer_usages().contains(BufferUsages::COPY_SRC);
    match host_copy {
        // An index buffer's staging is read once, and the buffer and then its
        // host copy are filled from what was read, so both hold the same bytes
        // even while the helper still writes the staging's pages.
        host_copy if host_copy.is_some() || !staging_is_a_copy_source => {
            let staged = bytes_read_from_the_staging(&staging, byte_count as usize)?;
            destination.copy_in_from_host_bytes_on_the_gpu(byte_offset, &staged)?;
            if let Some(host_copy) = host_copy {
                host_copy.copy_from_slice(&staged);
                index_bytes_kept_on_the_host.refilled(&req.surface_id);
            }
        }
        _ => destination.copy_in_from_buffer_on_the_gpu(byte_offset, &staging, 0, byte_count)?,
    }
    Ok(())
}

/// Submit a copy of `staged` into `destination`, the geometry buffer
/// `surface_id` names, from `byte_offset`: the draws submitted before it read
/// what the buffer held, and those checked once `geometry_buffers` are let go
/// what it holds then.
fn submit_a_refill_behind_the_draws(
    host_gpu_context: &GpuContext,
    geometry_buffers: &mut HelperBuffersReadOrWritten,
    surface_id: &str,
    destination: &Buffer,
    byte_offset: u64,
    staged: &[u8],
) -> Result<()> {
    if staged.is_empty() {
        return Ok(());
    }
    geometry_buffers.note_a_refill_or_a_release();
    let index_bytes_kept_on_the_host = geometry_buffers.index_bytes_kept_on_the_host();
    let host_copy = index_bytes_kept_on_the_host
        .host_copy_range_to_refill_forgetting_what_passed_there(
            surface_id,
            byte_offset as usize,
            staged.len(),
        )?;
    let copy = destination
        .host_inner()
        .submit_a_copy_in_of_host_bytes(byte_offset, staged)?;
    if let Some(host_copy) = host_copy {
        host_copy.copy_from_slice(staged);
        index_bytes_kept_on_the_host.refilled(surface_id);
    }
    let submission = GpuQueueSubmissionsSnapshot::of_vulkan_queue_submissions(copy.submission);
    geometry_buffers.note_a_refill_in_flight(submission, staged.len() as u64);
    host_gpu_context
        .hold_until_the_submission_completes(submission, Box::new((copy, destination.clone())));
    Ok(())
}

/// The first `byte_count` bytes of `staging`'s host mapping, read once.
fn bytes_read_from_the_staging(staging: &PixelBuffer, byte_count: usize) -> Result<Vec<u8>> {
    let staging_size = staging.plane_size(0);
    if byte_count as u64 > staging_size {
        return Err(Error::Configuration(format!(
            "{byte_count} byte(s) are more than the {staging_size} the staging pixel buffer holds"
        )));
    }
    let source = staging.plane_base_address(0);
    if source.is_null() {
        return Err(Error::GpuError(
            "the staging pixel buffer has no host mapping to copy from".to_string(),
        ));
    }
    let mut staged = vec![0; byte_count];
    // SAFETY: `source` maps `plane_size(0)` bytes, at least `byte_count` as
    // checked above, and `staged` is a separate host allocation of
    // `byte_count` bytes. The copy is a raw one because the helper may still
    // be writing the staging's pages: what it copies is whatever they hold.
    unsafe { std::ptr::copy_nonoverlapping(source.cast_const(), staged.as_mut_ptr(), byte_count) };
    Ok(staged)
}

fn parse_byte_count(what: &str, count: &str) -> Result<u64> {
    count.parse::<u64>().map_err(|_| {
        Error::Configuration(format!(
            "{what} {count:?} is not a byte count (a decimal string)"
        ))
    })
}

/// The geometry buffer `surface_id` names among those this helper holds.
pub(in super::super) fn geometry_buffer_the_helper_holds(
    registry: &EscalateHandleRegistry,
    what: &str,
    surface_id: &str,
) -> Result<Buffer> {
    registry.read_the_one_off_held_under(surface_id, |held| match held {
        // A tensor storage buffer is held as a buffer too; only one made to
        // be read as geometry is a geometry buffer.
        Some(RegisteredHandle::Buffer { buffer }) if buffer.is_bound_as_geometry() => {
            Ok(buffer.clone())
        }
        _ => Err(Error::Configuration(format!(
            "{what} names surface {surface_id:?}, which is not a geometry buffer this helper \
             holds"
        ))),
    })
}

fn buffer_usages_of_the_wire(usage: &[EscalateGeometryBufferUsage]) -> BufferUsages {
    usage
        .iter()
        .fold(BufferUsages::NONE, |usages, wire| match wire {
            EscalateGeometryBufferUsage::Vertex => usages | BufferUsages::VERTEX,
            EscalateGeometryBufferUsage::Index => usages | BufferUsages::INDEX,
            EscalateGeometryBufferUsage::Storage => usages | BufferUsages::STORAGE,
            EscalateGeometryBufferUsage::AccelerationStructureInput => {
                usages | BufferUsages::ACCELERATION_STRUCTURE_INPUT
            }
        })
}

/// One vertex buffer a draw binds: the kernel's binding it fills, the buffer
/// and the byte offset vertex 0 starts at.
pub(super) struct VertexBufferBoundForOneDraw {
    /// Its place in the list's resources.
    pub(super) resource: u32,
    pub(super) binding: u32,
    pub(super) buffer: Buffer,
    pub(super) offset: u64,
}

/// The index buffer an indexed draw reads from.
pub(super) struct IndexBufferBoundForOneDraw {
    /// Its place in the list's resources.
    pub(super) resource: u32,
    pub(super) buffer: Buffer,
    pub(super) offset: u64,
    pub(super) index_type: IndexType,
}

/// Every geometry buffer one draw binds, resolved and checked against the
/// kernel's vertex input. Holding it keeps each buffer alive across the render.
pub(super) struct GeometryBoundForOneDraw {
    pub(super) vertex_buffers: Vec<VertexBufferBoundForOneDraw>,
    pub(super) index_buffer: Option<IndexBufferBoundForOneDraw>,
    /// The ranges of the index buffer the draw reads, where it names a
    /// buffer of them.
    pub(super) index_ranges: Option<Arc<[IndexRange]>>,
}

/// The geometry one draw names: the buffers it pulls vertices and indices
/// from, each by its place in the list's resources, and the kind of draw
/// call that reads them and the counts it reads by.
#[derive(Clone, Copy)]
pub(super) struct GeometryOfOneDrawNamed<'draw> {
    pub(super) vertex_buffers: &'draw [EscalateRequestDrawPassVertexBuffer],
    pub(super) index_buffer: Option<&'draw EscalateRequestDrawPassIndexBuffer>,
    pub(super) index_ranges: Option<&'draw EscalateRequestDrawPassIndexRanges>,
    pub(super) kind: &'draw EscalateRequestDrawPassDrawKind,
    pub(super) counts: DrawCountsForOneTick,
}

/// Resolve the draw's vertex and index buffers and check that every vertex
/// and instance the draw reads lies inside them, before anything binds. The
/// caller holds the helper's geometry buffers from here through the draw's
/// submit.
pub(super) fn resolve_and_check_the_geometry_of_one_draw<'list>(
    registry: &EscalateHandleRegistry,
    index_bytes_kept_on_the_host: &mut IndexBytesKeptOnTheHost,
    kernel: &VulkanGraphicsKernel,
    named: GeometryOfOneDrawNamed<'_>,
    surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
) -> Result<GeometryBoundForOneDraw> {
    let (declared_bindings, declared_attributes): (&[VertexInputBinding], &[VertexInputAttribute]) =
        match kernel.vertex_input() {
            VertexInputState::None => (&[], &[]),
            VertexInputState::Buffers {
                bindings,
                attributes,
            } => (bindings, attributes),
        };

    let mut vertex_buffers = Vec::with_capacity(named.vertex_buffers.len());
    for supplied in named.vertex_buffers {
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
        let surface_id = surface_id_of(supplied.resource)?;
        let buffer = resolve_geometry_buffer(registry, &what, surface_id, BufferUsages::VERTEX)?;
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
            resource: supplied.resource,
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

    let is_indexed = matches!(named.kind, EscalateRequestDrawPassDrawKind::DrawIndexed);
    let index_buffer = match (named.index_buffer, is_indexed) {
        (Some(supplied), true) => {
            let index_type = match supplied.index_type {
                EscalateRequestDrawPassIndexType::Uint16 => IndexType::Uint16,
                EscalateRequestDrawPassIndexType::Uint32 => IndexType::Uint32,
            };
            let surface_id = surface_id_of(supplied.resource)?;
            let buffer = resolve_geometry_buffer(
                registry,
                "the index buffer",
                surface_id,
                BufferUsages::INDEX,
            )?;
            let offset = parse_byte_offset_inside(
                "the index buffer",
                &supplied.offset,
                &buffer,
                index_type.byte_size(),
            )?;
            Some(IndexBufferBoundForOneDraw {
                resource: supplied.resource,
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

    let index_ranges = match (named.index_ranges, is_indexed) {
        (Some(named_ranges), true) => Some(index_ranges_one_draw_reads(
            registry,
            index_bytes_kept_on_the_host,
            surface_id_of(named_ranges.resource)?,
            named.counts,
            kernel.topology(),
        )?),
        (Some(_), false) => {
            return Err(Error::Configuration(
                "index_ranges is set on a non-indexed draw, which reads no index buffer"
                    .to_string(),
            ));
        }
        (None, _) => None,
    };

    let geometry = GeometryBoundForOneDraw {
        vertex_buffers,
        index_buffer,
        index_ranges,
    };
    check_every_vertex_and_instance_the_draw_reads_is_in_bounds(
        &geometry,
        index_bytes_kept_on_the_host,
        declared_bindings,
        declared_attributes,
        named.counts,
        surface_id_of,
    )?;
    Ok(geometry)
}

/// The bytes one range takes in a buffer of index ranges: its first index and
/// how many, each a little-endian `u32`.
const INDEX_RANGE_BYTES: u64 = 8;

/// The ranges `counts` names of the buffer of index ranges held under
/// `surface_id`, read out of its host copy; refused where the buffer ends
/// before the last of them, and for one reading an index outside those
/// `counts` names. A range of no index is left out, and one that goes on from
/// the one before it is drawn with it where both draw the same primitives so.
fn index_ranges_one_draw_reads(
    registry: &EscalateHandleRegistry,
    index_bytes_kept_on_the_host: &IndexBytesKeptOnTheHost,
    surface_id: &str,
    counts: DrawCountsForOneTick,
    topology: PrimitiveTopology,
) -> Result<Arc<[IndexRange]>> {
    let buffer =
        resolve_geometry_buffer(registry, "index_ranges", surface_id, BufferUsages::INDEX)?;
    let read_start = u64::from(counts.first_range) * INDEX_RANGE_BYTES;
    let read_end = read_start + u64::from(counts.range_count) * INDEX_RANGE_BYTES;
    if read_end > buffer.byte_size() {
        return Err(Error::Configuration(format!(
            "the draw reads index ranges {}..{} and index_ranges holds {}",
            counts.first_range,
            u64::from(counts.first_range) + u64::from(counts.range_count),
            buffer.byte_size() / INDEX_RANGE_BYTES
        )));
    }
    let may_read = u64::from(counts.first_index)
        ..u64::from(counts.first_index) + u64::from(counts.index_count);
    let held = index_bytes_kept_on_the_host
        .bytes_a_draw_may_read(surface_id, read_start..read_end)?
        .as_chunks::<4>()
        .0
        .as_chunks::<2>()
        .0;
    let mut ranges: Vec<IndexRange> = Vec::with_capacity(held.len());
    for ([first_index, index_count], position) in held.iter().zip(u64::from(counts.first_range)..) {
        let range = IndexRange {
            first_index: u32::from_le_bytes(*first_index),
            index_count: u32::from_le_bytes(*index_count),
        };
        if range.index_count == 0 {
            continue;
        }
        let reads = u64::from(range.first_index)
            ..u64::from(range.first_index) + u64::from(range.index_count);
        if reads.start < may_read.start || may_read.end < reads.end {
            return Err(Error::Configuration(format!(
                "index range {position} reads indices {}..{}, and the draw reads within {}..{}",
                reads.start, reads.end, may_read.start, may_read.end
            )));
        }
        match ranges.last_mut() {
            Some(last)
                if u64::from(last.first_index) + u64::from(last.index_count) == reads.start
                    && topology.ends_a_primitive_after(last.index_count) =>
            {
                last.index_count += range.index_count;
            }
            _ => ranges.push(range),
        }
    }
    Ok(ranges.into())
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

/// The geometry buffer `surface_id` names among those the drawing helper
/// holds, refused unless it was created for `role` — checked here, before its
/// contents are read as that role.
fn resolve_geometry_buffer(
    registry: &EscalateHandleRegistry,
    what: &str,
    surface_id: &str,
    role: BufferUsages,
) -> Result<Buffer> {
    let buffer = geometry_buffer_the_helper_holds(registry, what, surface_id)?;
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
    let parsed = parse_byte_count(&format!("{what}'s offset"), offset)?;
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

fn check_every_vertex_and_instance_the_draw_reads_is_in_bounds<'list>(
    geometry: &GeometryBoundForOneDraw,
    index_bytes_kept_on_the_host: &mut IndexBytesKeptOnTheHost,
    declared_bindings: &[VertexInputBinding],
    declared_attributes: &[VertexInputAttribute],
    counts: DrawCountsForOneTick,
    surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
) -> Result<()> {
    let instances_read_end = u64::from(counts.first_instance) + u64::from(counts.instance_count);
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
                    counts.first_instance, bound.binding
                )));
            }
            VertexInputRate::Instance => {}
        }
    }

    match &geometry.index_buffer {
        None => {
            let vertices_read_end = u64::from(counts.first_vertex) + u64::from(counts.vertex_count);
            if vertices_read_end > vertices_readable {
                return Err(Error::Configuration(format!(
                    "the draw reads vertices {}..{vertices_read_end} and its vertex buffers hold \
                     {vertices_readable} vertex(es)",
                    counts.first_vertex
                )));
            }
        }
        Some(index_buffer) => check_every_index_names_a_vertex_the_buffers_hold(
            index_buffer,
            surface_id_of(index_buffer.resource)?,
            index_bytes_kept_on_the_host,
            counts.first_index,
            counts.index_count,
            counts.vertex_offset,
            vertices_readable,
        )?,
    }
    Ok(())
}

/// Read the draw's indices out of the index buffer's host copy and refuse
/// the first one that, offset by `vertex_offset`, names a vertex the vertex
/// buffers do not hold. An index that passed since its bytes last changed,
/// against the same vertices, is not read again. `surface_id` is the one the
/// helper holds the index buffer under, which names its host copy.
fn check_every_index_names_a_vertex_the_buffers_hold(
    index_buffer: &IndexBufferBoundForOneDraw,
    surface_id: &str,
    index_bytes_kept_on_the_host: &mut IndexBytesKeptOnTheHost,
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
    let range = IndexRangeChecked {
        read_start,
        read_end,
        index_byte_size: index_size,
        vertex_offset,
        vertices_readable,
    };
    index_bytes_kept_on_the_host.check_what_has_not_passed(surface_id, range, |indices_before, index_bytes_read| {
        let first_out_of_bounds = match index_buffer.index_type {
            IndexType::Uint16 => first_index_naming_no_vertex(
                index_bytes_read,
                u16::from_le_bytes,
                vertex_offset,
                vertices_readable,
            ),
            IndexType::Uint32 => first_index_naming_no_vertex(
                index_bytes_read,
                u32::from_le_bytes,
                vertex_offset,
                vertices_readable,
            ),
        };
        match first_out_of_bounds {
            None => Ok(()),
            Some((position, index, vertex)) => Err(Error::Configuration(format!(
                "index {} (value {index}, vertex_offset {vertex_offset}) names vertex {vertex}, \
                 and the vertex buffers hold {vertices_readable} vertex(es)",
                u64::from(first_index) + indices_before + position as u64
            ))),
        }
    })
}

/// How many indices are compared at once with the vertices a draw may name.
const INDICES_COMPARED_AT_ONCE: usize = 4096;

/// The position, value and vertex of the first index in `index_bytes` that,
/// offset by `vertex_offset`, names no vertex below `vertices_readable`.
pub(super) fn first_index_naming_no_vertex<const N: usize, I: Copy + Ord + Into<u64>>(
    index_bytes: &[u8],
    decode: impl Fn([u8; N]) -> I,
    vertex_offset: i32,
    vertices_readable: u64,
) -> Option<(usize, u64, i64)> {
    let vertex_named_by = |index: I| {
        let index: u64 = index.into();
        index as i64 + i64::from(vertex_offset)
    };
    let holds = |vertex: i64| vertex >= 0 && (vertex as u64) < vertices_readable;
    let indices = index_bytes.as_chunks::<N>().0;
    // The smallest and the largest of many are found at once, each on its own only where
    // one of those names no vertex.
    let (many_at, many) =
        indices
            .chunks(INDICES_COMPARED_AT_ONCE)
            .enumerate()
            .find(|(_, many)| {
                let first = decode(many[0]);
                let (smallest, largest) =
                    many.iter().fold((first, first), |(least, most), bytes| {
                        let index = decode(*bytes);
                        (least.min(index), most.max(index))
                    });
                !(holds(vertex_named_by(smallest)) && holds(vertex_named_by(largest)))
            })?;
    many.iter().enumerate().find_map(|(position, bytes)| {
        let index = decode(*bytes);
        let vertex = vertex_named_by(index);
        (!holds(vertex)).then_some((
            many_at * INDICES_COMPARED_AT_ONCE + position,
            index.into(),
            vertex,
        ))
    })
}
