// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::python_attached_from_any_thread::{
    detached_from_any_thread, words_of_an_error_from_any_thread,
};
use crate::python_helper_process_pixel_exchange::AcquiredTextureShape;
use std::os::fd::{IntoRawFd as _, OwnedFd, RawFd};
use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib_consumer_rhi::ConsumerVulkanDevice;
use streamlib_consumer_rhi::{
    ConsumerVulkanTexture, ConsumerVulkanTimelineSemaphore, TextureFormat, VulkanLayout,
};

use crate::python_helper_process_pixel_exchange::{
    AcquireAnswered, HelperProcessGpuExchangeClient, HelperSurfaceHeldAgainstProducerReuse,
    HelperSurfaceReleaseDebt, NodeOutputPoolRequest, escalate_round_trip_to_parent,
    pooled_frame_an_acquire_answered, required_positive_u32_check_out_metadata_field,
    vk_image_creation_recipe_of_check_out, write_copied_into_by_a_frame_program_onto_escalate_op,
    write_stays_in_the_node_onto_escalate_op,
};
use crate::python_node_context::{ExportedVkImageCreationRecipe, OpaqueFdExportContract};

use super::{
    OpaqueFdAllocationExportDescription, close_single_plane_dup_vulkan_refused,
    duplicate_first_plane_fd_for_export, duplicate_plane_fds_for_import,
    opaque_fd_export_contract_stated_by_a_registration, plane_u64_array_check_out_metadata_field,
    response_field,
};

/// The refusal both export spellings share for a device texture acquired
/// by name: no memory was checked out into this process, so there is no
/// fd to hand out.
pub(super) fn an_acquired_device_texture_carries_no_exportable_fd_error() -> PyErr {
    PyRuntimeError::new_err(
        "this surface is a device texture acquired by name: no memory was checked out \
         into this process, so there is no fd to export. Resolve its surface id to \
         check the texture handle out",
    )
}

/// Import one timeline edge of a texture's or a tensor's checkout, or refuse
/// the checkout naming the edge — a consumer outside the pair is an
/// unsynchronized reader.
pub(super) fn import_timeline_edge_of_a_check_out(
    vulkan_device: &Arc<ConsumerVulkanDevice>,
    surface_id: &str,
    edge_name: &str,
    edge_fd: Option<OwnedFd>,
) -> PyResult<Option<ConsumerVulkanTimelineSemaphore>> {
    let Some(edge_fd) = edge_fd else {
        return Ok(None);
    };
    ConsumerVulkanTimelineSemaphore::from_imported_owned_fd(vulkan_device, edge_fd)
        .map(Some)
        .map_err(|import_failure| {
            PyRuntimeError::new_err(format!(
                "surface {surface_id:?}'s {edge_name} timeline would not import \
                 ({import_failure}); a consumer outside the timeline pair is an \
                 unsynchronized reader"
            ))
        })
}

/// The layout the producer left a texture in, as a checkout reports it.
pub(super) fn current_image_layout_of_a_texture_check_out(
    surface_id: &str,
    response: &serde_json::Value,
) -> PyResult<VulkanLayout> {
    let current_image_layout_raw = response
        .get("current_image_layout")
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    i32::try_from(current_image_layout_raw)
        .map(VulkanLayout)
        .map_err(|_| {
            PyRuntimeError::new_err(format!(
                "texture {surface_id:?} reports image layout {current_image_layout_raw}, \
                 which is not a VkImageLayout"
            ))
        })
}

/// The registration metadata a texture checkout must carry, parsed and
/// validated before any fd changes hands — a refusal here leaves no
/// duplicated fd behind.
struct TextureCheckOutRegistrationMetadata {
    width: u32,
    height: u32,
    format: TextureFormat,
    handle_is_opaque_fd: bool,
    allocation_byte_size: u64,
    drm_format_modifier: u64,
    plane_offsets: Vec<u64>,
    plane_strides: Vec<u64>,
    vk_image_creation_recipe: ExportedVkImageCreationRecipe,
    /// `Some` on every OPAQUE_FD registration (refused otherwise),
    /// `None` for DMA-BUF flavors, which never carry it.
    opaque_fd_export_contract: Option<OpaqueFdExportContract>,
}

impl TextureCheckOutRegistrationMetadata {
    fn from_check_out_response(surface_id: &str, response: &serde_json::Value) -> PyResult<Self> {
        let width = required_positive_u32_check_out_metadata_field(response, surface_id, "width")?;
        let height =
            required_positive_u32_check_out_metadata_field(response, surface_id, "height")?;
        let format_wire_name = response
            .get("format")
            .and_then(|value| value.as_str())
            .unwrap_or("unknown");
        let format = TextureFormat::from_wire_name(format_wire_name).ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "texture {surface_id:?} is registered with format {format_wire_name:?}, \
                 which this consumer does not know"
            ))
        })?;
        let handle_is_opaque_fd = match response
            .get("handle_type")
            .and_then(|value| value.as_str())
            .unwrap_or("dma_buf")
        {
            "opaque_fd" => true,
            "dma_buf" => false,
            other => {
                return Err(PyRuntimeError::new_err(format!(
                    "texture {surface_id:?} is registered with handle type {other:?}, which \
                     this consumer does not know"
                )));
            }
        };
        let allocation_byte_size = response
            .get("vk_image_allocation_size")
            .and_then(|value| value.as_u64())
            .filter(|size| *size > 0)
            .ok_or_else(|| {
                PyRuntimeError::new_err(format!(
                    "texture {surface_id:?} was registered without its allocation byte size; \
                     binding imported memory of unknown extent reads past the allocation \
                     instead of failing here"
                ))
            })?;
        let drm_format_modifier = response
            .get("drm_format_modifier")
            .and_then(|value| value.as_u64())
            .unwrap_or(0);
        if !handle_is_opaque_fd && drm_format_modifier == 0 {
            return Err(PyRuntimeError::new_err(format!(
                "texture {surface_id:?} was registered without an explicit DRM modifier: its \
                 image layout is driver-opaque and no other process can reconstruct it. \
                 Acquire the texture with a cross-process-importable flavor (a \
                 render-attachment usage, or a CUDA-mappable format within the OPAQUE_FD \
                 usage set)"
            )));
        }
        let opaque_fd_export_contract = handle_is_opaque_fd
            .then(|| {
                opaque_fd_export_contract_stated_by_a_registration(
                    format_args!("texture {surface_id:?}"),
                    response,
                )
            })
            .transpose()?;
        Ok(Self {
            width,
            height,
            format,
            handle_is_opaque_fd,
            allocation_byte_size,
            drm_format_modifier,
            plane_offsets: plane_u64_array_check_out_metadata_field(response, "plane_offsets"),
            plane_strides: plane_u64_array_check_out_metadata_field(response, "plane_strides"),
            vk_image_creation_recipe: vk_image_creation_recipe_of_check_out(response),
            opaque_fd_export_contract,
        })
    }
}

pub(crate) struct HelperAcquiredTexture {
    pub(crate) surface_id: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    #[expect(
        dead_code,
        reason = "the field is the release; its Drop pays the parent"
    )]
    pub(crate) release_to_parent: Option<HelperSurfaceReleaseDebt>,
    pub(crate) exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

/// One texture pool slot as this helper imported it: the engine's tiled image
/// reconstructed as a `VkImage` on this process's own device, plus the
/// timeline edges that keep the crossing coordinated.
///
/// The memory is tiled DEVICE_LOCAL, so this maps nothing: what it offers is
/// the image itself for this process's Vulkan work, and the fds it was
/// checked out with for native code that imports memory. The CPU reaches
/// these pixels through the surface's host-visible export staging, which is
/// a different allocation and a different checkout.
pub(crate) struct HelperTexturePoolSlotImport {
    consumer_texture: ConsumerVulkanTexture,
    width: u32,
    height: u32,
    format: TextureFormat,
    /// True when the registration's handle type is OPAQUE_FD — the fds then
    /// import through Vulkan/CUDA external memory, never as DMA-BUFs.
    handle_is_opaque_fd: bool,
    /// The host allocation's byte size, from the registration — what a
    /// native import must pass to its own allocator.
    allocation_byte_size: u64,
    /// The producer's edge of the single-writer-per-edge pair, when the
    /// registration carried one: a batch of graphics draws writing the
    /// texture signals it, and the frame's descriptor names the value, which
    /// a frame read waits for before it reads.
    produce_done_timeline: Option<ConsumerVulkanTimelineSemaphore>,
    /// This side's edge, signaled once at each frame's release.
    consume_done_timeline: Option<ConsumerVulkanTimelineSemaphore>,
    /// The plane fds the slot was delivered, kept so `export_dma_buf` and
    /// `export_opaque_fd` can hand the texture itself to native code.
    exported_plane_fds: Vec<OwnedFd>,
    /// The VkImageCreateInfo recipe off the registration — what
    /// `export_opaque_fd` states so a foreign re-import reproduces the
    /// exporter's image byte-for-byte.
    vk_image_creation_recipe: ExportedVkImageCreationRecipe,
    /// `Some` on every OPAQUE_FD checkout (the parse refused otherwise),
    /// `None` for DMA-BUF flavors, which never carry it.
    opaque_fd_export_contract: Option<OpaqueFdExportContract>,
}

/// One frame checked out over a texture pool slot's import.
pub(crate) struct HelperCheckedOutTextureSurface {
    pub(crate) surface_id: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    texture_pool_slot_import: Arc<HelperTexturePoolSlotImport>,
    /// The layout this side's image sits in — seeded from the checkout's
    /// published cell or the frame's descriptor; a checked-out frame
    /// republishes it at release so the next consumer's acquire barrier names
    /// the right source.
    current_image_layout: VulkanLayout,
    /// What holds this frame against producer reuse; settled after this
    /// surface's own release.
    held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    pub(crate) exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

#[cfg(test)]
impl HelperCheckedOutTextureSurface {
    /// The slot's shared import this frame reads through.
    pub(crate) fn texture_pool_slot_import(&self) -> &Arc<HelperTexturePoolSlotImport> {
        &self.texture_pool_slot_import
    }
}

impl HelperCheckedOutTextureSurface {
    /// A DMA-BUF fd for the texture's first plane and the allocation's
    /// byte size — the handle itself, not a linear view of it.
    ///
    /// Refused by name for an OPAQUE_FD-flavored texture, pointing at
    /// `export_opaque_fd`: that fd is not a DMA-BUF, and handing it out
    /// under this name would fail at the receiver's EGL or V4L2 import
    /// with a driver error instead of here.
    pub(crate) fn export_dma_buf(&self) -> PyResult<(RawFd, u64)> {
        let imported = &self.texture_pool_slot_import;
        if imported.handle_is_opaque_fd {
            return Err(PyRuntimeError::new_err(
                "this texture's memory is OPAQUE_FD-flavored: it imports through Vulkan or \
                 CUDA external memory, not as a DMA-BUF, and `export_opaque_fd` hands its \
                 handle out under its own name. Only an explicit-DRM-modifier DMA-BUF \
                 texture exports under this one",
            ));
        }
        let exported =
            duplicate_first_plane_fd_for_export(&imported.exported_plane_fds, "texture")?;
        Ok((exported.into_raw_fd(), imported.allocation_byte_size))
    }

    /// The OPAQUE_FD memory fd plus the allocation-stable shape a foreign
    /// Vulkan or CUDA external-memory import must reproduce.
    ///
    /// The mirror of the refusal above: a DMA-BUF-flavored texture is
    /// refused by name, pointing at `export_dma_buf`.
    pub(crate) fn export_opaque_fd(&self) -> PyResult<OpaqueFdAllocationExportDescription> {
        let imported = &self.texture_pool_slot_import;
        if !imported.handle_is_opaque_fd {
            return Err(PyRuntimeError::new_err(
                "this texture's memory is DMA-BUF-flavored: `export_dma_buf` hands its fd \
                 out under that name. Only an OPAQUE_FD texture — the flavor storage-usage \
                 kernel outputs take — exports under this one",
            ));
        }
        let export_contract = imported.opaque_fd_export_contract.ok_or_else(|| {
            PyRuntimeError::new_err(
                "this OPAQUE_FD checkout carries no export contract fields; its \
                 registration predates the raw-handle export contract",
            )
        })?;
        let exported_memory_fd =
            duplicate_first_plane_fd_for_export(&imported.exported_plane_fds, "texture")?;
        Ok(OpaqueFdAllocationExportDescription {
            exported_memory_fd,
            allocation_byte_size: imported.allocation_byte_size,
            width: self.width,
            height: self.height,
            format_wire_name: self.format.wire_name(),
            vk_image_creation_recipe: Some(imported.vk_image_creation_recipe),
            // DEDICATED_MEMORY by construction for the flavor
            // (`HostVulkanTexture::new_opaque_fd_export`); a Vulkan importer
            // chains `VkMemoryDedicatedAllocateInfo`, a CUDA importer sets
            // `cudaExternalMemoryDedicated`.
            dedicated_allocation: true,
            export_contract,
        })
    }
}

impl Drop for HelperCheckedOutTextureSurface {
    /// The release half of the crossing: signal this side's consume edge,
    /// hand queue-family ownership back, republish the layout. Best-effort
    /// throughout — a parent that is gone reclaims everything with the
    /// connection — and the lease debt field settles after this body.
    ///
    /// The QFOT release is a fence wait and the publish is a socket round
    /// trip, so both run detached — this can be a capsule deleter running
    /// under the child's GIL, the same hazard every debt Drop here names, or
    /// one running once the interpreter is gone, when both still run.
    fn drop(&mut self) {
        let release_failures = detached_from_any_thread(|| {
            let mut release_failures: Vec<String> = Vec::new();
            let imported = &self.texture_pool_slot_import;
            if let Some(consume_done) = &imported.consume_done_timeline {
                let signaled = consume_done
                    .current_value()
                    .and_then(|value| consume_done.signal_host(value + 1));
                if let Err(signal_failure) = signaled {
                    release_failures.push(format!("consume_done signal failed: {signal_failure}"));
                }
            }
            if self.current_image_layout != VulkanLayout::UNDEFINED {
                if let Err(barrier_failure) = imported
                    .consumer_texture
                    .release_to_foreign_layout(self.current_image_layout, self.current_image_layout)
                {
                    release_failures.push(format!("QFOT release failed: {barrier_failure}"));
                }
                let held_by_a_check_out = matches!(
                    self.held_against_producer_reuse,
                    HelperSurfaceHeldAgainstProducerReuse::CheckOutLease(_)
                );
                if held_by_a_check_out
                    && let Err(publish_failure) =
                        self.exchange_client.publish_image_layout_to_surface_share(
                            &self.surface_id,
                            self.current_image_layout.0,
                        )
                {
                    release_failures.push(format!(
                        "layout publish failed: {}",
                        words_of_an_error_from_any_thread(&publish_failure)
                    ));
                }
            }
            release_failures
        });
        if !release_failures.is_empty() {
            tracing::warn!(
                "releasing texture surface {} left the crossing uncoordinated ({}); the \
                 service reclaims the claim when this helper's connection closes",
                self.surface_id,
                release_failures.join("; ")
            );
        }
    }
}

impl HelperProcessGpuExchangeClient {
    #[expect(
        clippy::too_many_arguments,
        reason = "each is one field of the acquire the wire carries"
    )]
    pub(crate) fn acquire_texture(
        self: &Arc<Self>,
        python: Python<'_>,
        width: u32,
        height: u32,
        wire_format_name: &str,
        usage: &[String],
        mip_level_count: u32,
        shape: AcquiredTextureShape,
        node_output_pool: Option<NodeOutputPoolRequest<'_>>,
        copied_into_by_a_frame_program: bool,
        stays_in_the_node: bool,
    ) -> PyResult<HelperAcquiredTexture> {
        let op = PyDict::new(python);
        op.set_item("op", "acquire_texture")?;
        op.set_item("width", width)?;
        op.set_item("height", height)?;
        op.set_item("format", wire_format_name)?;
        op.set_item("usage", usage)?;
        // The wire reads an absent mip_level_count as one level.
        if mip_level_count != 1 {
            op.set_item("mip_level_count", mip_level_count)?;
        }
        shape.write_onto_escalate_op(&op)?;
        NodeOutputPoolRequest::write_onto_escalate_op(node_output_pool, python, &op)?;
        write_copied_into_by_a_frame_program_onto_escalate_op(copied_into_by_a_frame_program, &op)?;
        write_stays_in_the_node_onto_escalate_op(stays_in_the_node, &op)?;
        let response =
            escalate_round_trip_to_parent(python, &self.escalate_request_to_parent, &op)?;
        let answered = AcquireAnswered {
            handle_id: response_field(&response, "handle_id")?.extract()?,
            gpu_pool_slot_frame: pooled_frame_an_acquire_answered(&response),
            width,
            height,
            format: wire_format_name,
            mip_level_count,
            shape,
        };
        self.texture_an_acquire_answered(python, answered, node_output_pool)
    }

    /// The texture a parent's answer to an acquire names: an
    /// `acquire_texture`'s, or a pass list's for a frame it exported, which
    /// is pooled. A texture acquired from no pool owes its release once
    /// dropped. The helper holds it by its handle id alone, whatever its mip
    /// chain or shape.
    pub(crate) fn texture_an_acquire_answered(
        self: &Arc<Self>,
        python: Python<'_>,
        answered: AcquireAnswered<'_, '_>,
        node_output_pool: Option<NodeOutputPoolRequest<'_>>,
    ) -> PyResult<HelperAcquiredTexture> {
        let AcquireAnswered {
            handle_id: surface_id,
            gpu_pool_slot_frame,
            width,
            height,
            format: format_wire_name,
            mip_level_count: _,
            shape: _,
        } = answered;
        self.note_the_pooled_frame_an_acquire_answered(&surface_id, gpu_pool_slot_frame.as_ref())?;
        // The debt exists from the moment the parent allocated: dropping it
        // hands the pool slot back rather than stranding it. Bound before the
        // format is read below, so a malformed answer still pays the release
        // — the same ordering `acquire_pixel_buffer` documents.
        let release_to_parent =
            self.release_debt_unless_pooled(python, node_output_pool, &surface_id);
        let format = TextureFormat::from_wire_name(format_wire_name).ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "the texture the parent's acquire answered is in an unknown format \
                 {format_wire_name:?}"
            ))
        })?;
        Ok(HelperAcquiredTexture {
            width,
            height,
            format,
            release_to_parent,
            exchange_client: Arc::clone(self),
            surface_id,
        })
    }

    /// The texture arm of a checkout: parse and validate the registration,
    /// rebuild the engine's tiled image on this process's device from the
    /// flavor it carries, and join the timeline pair.
    pub(super) fn import_checked_out_texture(
        self: &Arc<Self>,
        surface_id: &str,
        response: &serde_json::Value,
        plane_fds: Vec<OwnedFd>,
        produce_done_fd: Option<OwnedFd>,
        consume_done_fd: Option<OwnedFd>,
    ) -> PyResult<HelperTexturePoolSlotImport> {
        let metadata =
            TextureCheckOutRegistrationMetadata::from_check_out_response(surface_id, response)?;
        // Both flavors travel as exactly one memory fd — OPAQUE_FD is the
        // whole allocation, and the engine's DMA-BUF texture export is one
        // fd with per-plane offsets. Refused before any dup exists to leak:
        // the import consumes only the first fd, so a foreign registration
        // shipping more would leak one dup per extra plane per checkout.
        if plane_fds.len() != 1 {
            return Err(PyRuntimeError::new_err(format!(
                "texture {surface_id:?} arrived with {} fds; a texture checkout carries \
                 its memory as exactly one",
                plane_fds.len()
            )));
        }

        let vulkan_device = self.consumer_vulkan_device()?;
        let dup_raw_fds = duplicate_plane_fds_for_import(&plane_fds)?;
        // The export contract is present exactly on an OPAQUE_FD
        // registration — the metadata parse refuses one without it.
        let imported = match (
            metadata.opaque_fd_export_contract.as_ref(),
            dup_raw_fds.as_slice(),
        ) {
            (Some(opaque_fd_export_contract), &[opaque_memory_fd]) => {
                ConsumerVulkanTexture::from_opaque_fd(
                    &vulkan_device,
                    opaque_memory_fd,
                    metadata.width,
                    metadata.height,
                    metadata.format,
                    metadata.vk_image_creation_recipe.vk_image_usage_flags,
                    metadata.allocation_byte_size,
                    opaque_fd_export_contract.vk_memory_type_index,
                )
            }
            // Unreachable past the arity refusal above; destructured rather
            // than indexed so a broken invariant refuses instead of panicking.
            (Some(_), _) => {
                close_single_plane_dup_vulkan_refused(&dup_raw_fds);
                return Err(PyRuntimeError::new_err(format!(
                    "opaque_fd texture {surface_id:?} duplicated {} fds where its whole \
                     allocation travels as exactly one",
                    dup_raw_fds.len()
                )));
            }
            (None, _) => ConsumerVulkanTexture::import_render_target_dma_buf(
                &vulkan_device,
                &dup_raw_fds,
                &metadata.plane_offsets,
                &metadata.plane_strides,
                metadata.drm_format_modifier,
                metadata.width,
                metadata.height,
                metadata.format,
                metadata.allocation_byte_size,
            ),
        };
        let consumer_texture = imported.map_err(|import_failure| {
            close_single_plane_dup_vulkan_refused(&dup_raw_fds);
            PyRuntimeError::new_err(format!(
                "Vulkan could not import texture {surface_id:?}: {import_failure}"
            ))
        })?;

        let produce_done_timeline = import_timeline_edge_of_a_check_out(
            &vulkan_device,
            surface_id,
            "produce_done",
            produce_done_fd,
        )?;
        let consume_done_timeline = import_timeline_edge_of_a_check_out(
            &vulkan_device,
            surface_id,
            "consume_done",
            consume_done_fd,
        )?;

        Ok(HelperTexturePoolSlotImport {
            consumer_texture,
            width: metadata.width,
            height: metadata.height,
            format: metadata.format,
            handle_is_opaque_fd: metadata.handle_is_opaque_fd,
            allocation_byte_size: metadata.allocation_byte_size,
            produce_done_timeline,
            consume_done_timeline,
            exported_plane_fds: plane_fds,
            vk_image_creation_recipe: metadata.vk_image_creation_recipe,
            opaque_fd_export_contract: metadata.opaque_fd_export_contract,
        })
    }

    /// One frame over a texture pool slot's import, starting from the layout
    /// its producer left it in, once the slot's `produce_done` timeline has
    /// reached `produce_done_value`, as
    /// [`streamlib_consumer_rhi::wait_for_the_producers_write_at_most`] waits, at most
    /// [`Self::longest_a_read_waits_for_its_producers_write`]: the GPU
    /// has finished the write the frame's descriptor names. A frame reached
    /// through a checkout rather than its descriptor passes 0: the engine's
    /// answer to the checkout waited for every write of the surface
    /// submitted before it.
    pub(super) fn texture_checked_out_over_a_pool_slot_import(
        self: &Arc<Self>,
        surface_id: &str,
        current_image_layout: VulkanLayout,
        produce_done_value: u64,
        texture_pool_slot_import: Arc<HelperTexturePoolSlotImport>,
        held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    ) -> PyResult<HelperCheckedOutTextureSurface> {
        streamlib_consumer_rhi::wait_for_the_producers_write_at_most(
            texture_pool_slot_import.produce_done_timeline.as_ref(),
            produce_done_value,
            self.longest_a_read_waits_for_its_producers_write(),
        )
        .map_err(|unwaited| {
            PyRuntimeError::new_err(format!("texture {surface_id:?}: {unwaited}"))
        })?;
        // The consumer-side acquire barrier per the layout protocol: start
        // this side's layout tracking from the layout the producer
        // published. A no-op while the published layout is UNDEFINED, which
        // it is until a producer publishes one.
        texture_pool_slot_import
            .consumer_texture
            .acquire_from_foreign_layout(current_image_layout)
            .map_err(|acquire_failure| {
                PyRuntimeError::new_err(format!(
                    "the QFOT acquire barrier for texture {surface_id:?} failed \
                     ({acquire_failure}); an image whose layout tracking never started is \
                     not usable"
                ))
            })?;

        Ok(HelperCheckedOutTextureSurface {
            surface_id: surface_id.to_string(),
            width: texture_pool_slot_import.width,
            height: texture_pool_slot_import.height,
            format: texture_pool_slot_import.format,
            texture_pool_slot_import,
            current_image_layout,
            held_against_producer_reuse,
            exchange_client: Arc::clone(self),
        })
    }
}

/// The checkout parse's raw-handle-export-contract arms. CI-protected:
/// the wheel's device tests are `requires_gpu`, so the refusal texts and
/// the flavor scoping have to hold here or they are not protected
/// anywhere.
#[cfg(test)]
mod texture_check_out_registration_metadata_tests;

/// A frame read through its pool claim table waits on this process's device
/// for the GPU to finish the write its descriptor names.
#[cfg(test)]
mod a_frame_read_waits_for_its_write_tests;
