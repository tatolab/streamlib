// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use streamlib::sdk::rhi::PixelFormat;
use streamlib_consumer_rhi::{ConsumerVulkanBuffer, VulkanLayout};
use streamlib_surface_client::{
    BorrowedSurfaceShareHandle, CheckedOutPixelBuffer, CheckedOutPixelBufferMemory,
    SURFACE_SHARE_HOLDS_POOL_SLOT_IMPORT_FIELD, SURFACE_SHARE_IMPORT_POOL_SLOT_OP,
    SurfaceShareCheckOutHandles, refusal_the_surface_share_service_answered,
    resource_type_of_a_check_out,
};

use super::parent_and_surface_share_round_trips::optional_decimal_string_field;
use super::{
    GpuPoolSlotFrameClaimOfThisImporter, HelperCheckedOutPixelSurface, HelperCheckedOutSurface,
    HelperProcessGpuExchangeClient, HelperSurfaceCheckOutLeaseDebt,
    HelperSurfaceHeldAgainstProducerReuse, refuse_check_out_the_service_declined, response_field,
};
use streamlib_gpu_frame_import_client::{
    SurfaceShareConnectionOfThisImporter, SurfaceShareTransferredHandle,
    pool_slot_of_a_published_frame_id, pool_slots_a_reply_lists_as_retired,
};

mod export_staging;
#[cfg(target_os = "linux")]
mod foreign_dma_buf;
#[cfg(target_os = "linux")]
mod linux_raw_handle_export;
mod storage_buffer;
mod texture;
#[cfg(target_os = "windows")]
mod windows_foreign_d3d11_texture;
#[cfg(target_os = "windows")]
mod windows_foreign_opaque_handle;

pub(crate) use export_staging::{
    CpuReadbackCopyDirection, DeviceExportCopy, HelperCpuReadbackExport, HelperDeviceExport,
};
#[cfg(target_os = "linux")]
pub(crate) use foreign_dma_buf::{
    DRM_FORMAT_MOD_LINEAR, ForeignDmaBufTextureWithATiledModifier,
    HelperForeignSurfaceUnregisterDebt, foreign_dma_buf_plane_layout,
};
#[cfg(target_os = "linux")]
use foreign_dma_buf::{close_single_plane_dup_vulkan_refused, duplicate_plane_fds_for_import};
#[cfg(target_os = "linux")]
pub(crate) use linux_raw_handle_export::OpaqueFdAllocationExportDescription;
#[cfg(target_os = "linux")]
use linux_raw_handle_export::{HelperPixelBufferMemoryFlavor, duplicate_memory_fd};
pub(crate) use storage_buffer::HelperCheckedOutStorageBuffer;
pub(crate) use texture::{HelperAcquiredTexture, HelperCheckedOutTextureSurface};
#[cfg(target_os = "windows")]
pub(crate) use windows_foreign_d3d11_texture::ForeignD3D11Texture;
#[cfg(target_os = "windows")]
pub(crate) use windows_foreign_opaque_handle::ForeignVulkanBufferBehindAnOpaqueHandle;

use crate::python_node_context::OpaqueFdExportContract;

/// A u64 the wire carries as a decimal string, because JSON has no 64-bit
/// integer. Host-side counterpart: `EscalateResponseOk::staging_byte_size`.
fn decimal_string_field(response: &Bound<'_, PyAny>, field: &str) -> PyResult<u64> {
    optional_decimal_string_field(response, field)?.ok_or_else(|| {
        crate::python_node_context::gpu_operation_error(format!(
            "the parent's response carried no {field}"
        ))
    })
}

/// Whether a check-out's registration states the timeline fd `flag` names
/// (`has_produce_done_fd`, `has_consume_done_fd`); such fds trail the
/// memory's.
fn registration_states_a_timeline_fd(registration: &serde_json::Value, flag: &str) -> bool {
    registration
        .get(flag)
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

/// The exporting device's UUID, as 32 hex characters.
fn parse_device_uuid(as_hex: &str) -> PyResult<[u8; 16]> {
    streamlib_consumer_rhi::vulkan_device_uuid_from_hex(as_hex).ok_or_else(|| {
        crate::python_node_context::gpu_operation_error(format!(
            "the parent reported the exporting device UUID as {as_hex:?}, which is not 32 hex \
             characters; importing onto the wrong GPU reads the wrong memory rather than failing"
        ))
    })
}

/// The memory type index an OPAQUE_FD registration states, or the refusal
/// naming `registered_subject`.
///
/// Mandatory, not defensive: a conforming OPAQUE_FD import binds the index
/// the *exporter* allocated from, and the handle type has no fd-properties
/// query to discover it with. A registration without one would leave the
/// import guessing, and a guess binds the wrong memory type rather than
/// failing — silently, until the pixels are wrong.
fn memory_type_index_stated_by_an_opaque_fd_registration(
    registered_subject: std::fmt::Arguments<'_>,
    registration: &serde_json::Value,
) -> PyResult<u32> {
    registration
        .get("vk_memory_type_index")
        .and_then(serde_json::Value::as_u64)
        .and_then(|index| u32::try_from(index).ok())
        .ok_or_else(|| {
            crate::python_node_context::gpu_operation_error(format!(
                "{registered_subject} was registered without a usable vk_memory_type_index; an \
                 OPAQUE_FD import must bind the memory type index the exporter allocated from, \
                 and guessing one binds the wrong memory instead of failing"
            ))
        })
}

/// The export contract an OPAQUE_FD registration states — the exporter's
/// memory type index and device UUID — or the refusal naming
/// `registered_subject` and the field it lacks.
fn opaque_fd_export_contract_stated_by_a_registration(
    registered_subject: std::fmt::Arguments<'_>,
    registration: &serde_json::Value,
) -> PyResult<OpaqueFdExportContract> {
    let vk_memory_type_index =
        memory_type_index_stated_by_an_opaque_fd_registration(registered_subject, registration)?;
    let exporting_device_uuid = registration
        .get("exporting_device_uuid")
        .and_then(|value| value.as_str())
        .map(parse_device_uuid)
        .transpose()?
        .ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "{registered_subject} was registered without its exporting device UUID; \
                 importing onto the wrong GPU of a multi-GPU rig reads the wrong memory \
                 instead of failing here"
            ))
        })?;
    Ok(OpaqueFdExportContract {
        vk_memory_type_index,
        exporting_device_uuid,
    })
}

/// A `u64` array field of a checkout's registration metadata; absent or
/// malformed entries collapse to an empty array the caller length-checks.
#[cfg(target_os = "linux")]
fn plane_u64_array_check_out_metadata_field(response: &serde_json::Value, field: &str) -> Vec<u64> {
    response
        .get(field)
        .and_then(|value| value.as_array())
        .map(|entries| entries.iter().filter_map(|entry| entry.as_u64()).collect())
        .unwrap_or_default()
}

/// One pool slot's memory as this helper imported it, shared by every frame
/// checked out over the slot.
#[derive(Clone)]
pub(crate) enum HelperPoolSlotImport {
    PixelBuffer(Arc<HelperPixelBufferPoolSlotImport>),
    Texture(Arc<texture::HelperTexturePoolSlotImport>),
    StorageBuffer(Arc<storage_buffer::HelperStorageBufferPoolSlotImport>),
}

/// One pixel-buffer pool slot as this helper imported it: the mapped memory
/// and the layout every frame over the slot shares.
pub(crate) struct HelperPixelBufferPoolSlotImport {
    pub(crate) consumer_buffer: ConsumerVulkanBuffer,
    /// Which handle type the memory crossed as, and the fds `export_dma_buf`
    /// and `export_opaque_fd` answer from.
    #[cfg(target_os = "linux")]
    memory_flavor: HelperPixelBufferMemoryFlavor,
    width: u32,
    height: u32,
    format: PixelFormat,
    bytes_per_row: u64,
}

impl HelperCheckedOutSurface {
    pub(crate) fn exchange_client(&self) -> &Arc<HelperProcessGpuExchangeClient> {
        match self {
            Self::PixelBuffer(pixel_surface) => &pixel_surface.exchange_client,
            Self::Texture(texture_surface) => &texture_surface.exchange_client,
            Self::AcquiredDeviceTexture(acquired_texture) => &acquired_texture.exchange_client,
            Self::StorageBuffer(storage_buffer) => &storage_buffer.exchange_client,
        }
    }
}

impl HelperProcessGpuExchangeClient {
    /// One request/response over the cached surface-share connection,
    /// reconnecting lazily. The connection is taken out of the slot for the
    /// exchange and put back only on success, so a stream with half a frame
    /// in it is structurally dropped rather than remembered to be.
    pub(super) fn surface_share_request(
        &self,
        request: &serde_json::Value,
    ) -> PyResult<(serde_json::Value, Vec<SurfaceShareTransferredHandle>)> {
        self.surface_share_request_with_handles(request, &[])
    }

    /// The same exchange with handles the caller keeps, each duplicated into
    /// the service: how a foreign surface is adopted.
    fn surface_share_request_with_handles(
        &self,
        request: &serde_json::Value,
        outbound_handles: &[BorrowedSurfaceShareHandle<'_>],
    ) -> PyResult<(serde_json::Value, Vec<SurfaceShareTransferredHandle>)> {
        let (response, received_handles, ()) =
            self.surface_share_exchange(request, outbound_handles, |_| ())?;
        Ok((response, received_handles))
    }

    /// Register the memory behind `foreign_memory` as `check_in_request`
    /// describes it, and return the surface id the service minted for it.
    fn check_in_foreign_memory(
        &self,
        check_in_request: &serde_json::Value,
        foreign_memory: BorrowedSurfaceShareHandle<'_>,
        foreign_memory_named_in_a_refusal: &str,
    ) -> PyResult<String> {
        let (check_in_response, _no_handles_back) =
            self.surface_share_request_with_handles(check_in_request, &[foreign_memory])?;
        if let Some(check_in_error) = check_in_response
            .get("error")
            .and_then(|value| value.as_str())
        {
            return Err(PyRuntimeError::new_err(format!(
                "the surface-share service refused to adopt {foreign_memory_named_in_a_refusal}: \
                 {check_in_error}"
            )));
        }
        check_in_response
            .get("surface_id")
            .and_then(|value| value.as_str())
            .map(str::to_string)
            .ok_or_else(|| {
                PyRuntimeError::new_err(
                    "the surface-share service's check_in answered without a surface_id",
                )
            })
    }

    /// The one exchange every surface-share request makes, over this
    /// helper's connection; see
    /// [`SurfaceShareConnectionOfThisImporter::exchange`].
    fn surface_share_exchange<DecidedWhileTheConnectionIsHeld>(
        &self,
        request: &serde_json::Value,
        outbound_handles: &[BorrowedSurfaceShareHandle<'_>],
        while_the_connection_is_held: impl FnOnce(&serde_json::Value) -> DecidedWhileTheConnectionIsHeld,
    ) -> PyResult<(
        serde_json::Value,
        Vec<SurfaceShareTransferredHandle>,
        DecidedWhileTheConnectionIsHeld,
    )> {
        self.surface_share_connection
            .exchange(request, outbound_handles, while_the_connection_is_held)
            .map_err(PyRuntimeError::new_err)
    }

    /// `check_out` over the surface-share channel, then the import of
    /// whichever backing the registration names — or, for a published frame
    /// over a pool slot this helper already imported, that import.
    pub(crate) fn check_out_and_import(
        self: &Arc<Self>,
        surface_id: &str,
    ) -> PyResult<HelperCheckedOutSurface> {
        if let Some(claimed) = self.claim_in_its_pool_claim_table(surface_id)? {
            return self.import_a_frame_claimed_in_its_pool_claim_table(surface_id, claimed);
        }
        let published_pool_slot = pool_slot_of_a_published_frame_id(surface_id);
        let held_pool_slot_import = published_pool_slot.and_then(|published_pool_slot| {
            self.surface_share_connection
                .pool_slot_imports_by_pool_slot()
                .import_held_for(published_pool_slot)
        });
        let holds_pool_slot_import = held_pool_slot_import.is_some();
        let (response, received_handles, fresh_import_reservation) = self.surface_share_exchange(
            &serde_json::json!({
                "op": "check_out",
                "surface_id": surface_id,
                SURFACE_SHARE_HOLDS_POOL_SLOT_IMPORT_FIELD: holds_pool_slot_import,
            }),
            &[],
            |response| match published_pool_slot {
                Some(published_pool_slot)
                    if !holds_pool_slot_import
                        && refusal_the_surface_share_service_answered(response).is_none()
                        && !pool_slots_a_reply_lists_as_retired(response)
                            .any(|retired_pool_slot| retired_pool_slot == published_pool_slot) =>
                {
                    Some(
                        self.surface_share_connection
                            .pool_slot_imports_by_pool_slot()
                            .reserve_for_a_fresh_import(published_pool_slot),
                    )
                }
                _ => None,
            },
        )?;
        refuse_check_out_the_service_declined(format_args!("{surface_id:?}"), &response)?;
        let held_against_producer_reuse =
            HelperSurfaceHeldAgainstProducerReuse::CheckOutLease(HelperSurfaceCheckOutLeaseDebt {
                exchange_client: Arc::clone(self),
                surface_id: surface_id.to_string(),
            });
        let pool_slot_import = match held_pool_slot_import {
            Some(held_pool_slot_import) => held_pool_slot_import,
            None => {
                let imported =
                    self.import_checked_out_pool_slot(surface_id, &response, received_handles)?;
                if let Some(fresh_import_reservation) = fresh_import_reservation {
                    let _ = fresh_import_reservation.set(imported.clone());
                }
                imported
            }
        };
        self.frame_checked_out_over_a_pool_slot_import(
            surface_id,
            ProducerImageLayoutOfAFrame::StatedByTheCheckOut(&response),
            pool_slot_import,
            held_against_producer_reuse,
        )
    }

    /// One frame held by its pool claim table claim, read through the slot's
    /// import — made once per slot with `import_pool_slot`, which takes no
    /// lease.
    fn import_a_frame_claimed_in_its_pool_claim_table(
        self: &Arc<Self>,
        surface_id: &str,
        claimed: Arc<GpuPoolSlotFrameClaimOfThisImporter>,
    ) -> PyResult<HelperCheckedOutSurface> {
        let pool_slot_key = pool_slot_of_a_published_frame_id(surface_id).ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "{surface_id:?} was claimed in a pool claim table but names no pool slot"
            ))
        })?;
        let pool_slot_import = match self
            .surface_share_connection
            .pool_slot_imports_by_pool_slot()
            .import_held_for(pool_slot_key)
        {
            Some(held_pool_slot_import) => held_pool_slot_import,
            None => {
                let (reply, received_handles, fresh_import_reservation) = self
                    .surface_share_exchange(
                        &serde_json::json!({
                            "op": SURFACE_SHARE_IMPORT_POOL_SLOT_OP,
                            "surface_id": pool_slot_key,
                        }),
                        &[],
                        |reply| {
                            (refusal_the_surface_share_service_answered(reply).is_none()
                                && !pool_slots_a_reply_lists_as_retired(reply)
                                    .any(|retired_pool_slot| retired_pool_slot == pool_slot_key))
                            .then(|| {
                                self.surface_share_connection
                                    .pool_slot_imports_by_pool_slot()
                                    .reserve_for_a_fresh_import(pool_slot_key)
                            })
                        },
                    )?;
                if let Some(refusal) = refusal_the_surface_share_service_answered(&reply) {
                    return Err(PyRuntimeError::new_err(format!(
                        "the surface-share service refused to import pool slot \
                         {pool_slot_key:?}: {refusal}"
                    )));
                }
                let imported =
                    self.import_checked_out_pool_slot(pool_slot_key, &reply, received_handles)?;
                if let Some(fresh_import_reservation) = fresh_import_reservation {
                    let _ = fresh_import_reservation.set(imported.clone());
                }
                imported
            }
        };
        let descriptor = self
            .gpu_pool_claim_tables
            .descriptor_of_the_frame_named(surface_id)
            .unwrap_or(*claimed.claimed_frame());
        self.frame_checked_out_over_a_pool_slot_import(
            surface_id,
            ProducerImageLayoutOfAFrame::StatedByItsDescriptor {
                image_layout: VulkanLayout(descriptor.image_layout),
                produce_done_value: descriptor.timeline_value,
            },
            pool_slot_import,
            HelperSurfaceHeldAgainstProducerReuse::GpuPoolClaim(claimed),
        )
    }

    /// Validate the checkout metadata and turn the plane handles into this
    /// process's import of the surface — mapped memory for a pixel buffer, an
    /// imported `VkImage` for a texture, the memory handle CUDA imports for a
    /// tensor.
    fn import_checked_out_pool_slot(
        self: &Arc<Self>,
        surface_id: &str,
        response: &serde_json::Value,
        received_handles: Vec<SurfaceShareTransferredHandle>,
    ) -> PyResult<HelperPoolSlotImport> {
        // Trailing timeline-semaphore fds arrive after the plane fds when
        // the registration carried them — texture registrations do; a
        // pixel-buffer checkout carries none today. Peeled rather than
        // assumed absent, so a registration that gains them cannot corrupt
        // the plane list.
        let SurfaceShareCheckOutHandles {
            plane_handles: plane_fds,
            produce_done_handle: produce_done_fd,
            consume_done_handle: consume_done_fd,
        } = SurfaceShareCheckOutHandles::split_off_the_timeline_handles(response, received_handles)
            .map_err(|refusal| {
                PyRuntimeError::new_err(format!("check_out of {surface_id:?}: {refusal}"))
            })?;

        match resource_type_of_a_check_out(response) {
            "texture" => {
                return self
                    .import_checked_out_texture(
                        surface_id,
                        response,
                        plane_fds,
                        produce_done_fd,
                        consume_done_fd,
                    )
                    .map(|imported| HelperPoolSlotImport::Texture(Arc::new(imported)));
            }
            "storage_buffer" => {
                return self
                    .import_checked_out_storage_buffer(
                        surface_id,
                        response,
                        plane_fds,
                        produce_done_fd,
                    )
                    .map(|imported| HelperPoolSlotImport::StorageBuffer(Arc::new(imported)));
            }
            "pixel_buffer" => {}
            other => {
                return Err(PyRuntimeError::new_err(format!(
                    "surface {surface_id:?} is registered as resource type {other:?}, which \
                     this consumer does not know"
                )));
            }
        }

        let CheckedOutPixelBuffer {
            width,
            height,
            format_wire_name,
            plane_sizes,
            bytes_per_row,
            memory: checked_out_memory,
        } = CheckedOutPixelBuffer::from_check_out(surface_id, response, plane_fds)
            .map_err(PyRuntimeError::new_err)?;
        let format = crate::python_node_context::parse_pixel_format_name(&format_wire_name)?;
        let plane0_size = plane_sizes.first().copied().unwrap_or(0);

        let vulkan_device = self.consumer_vulkan_device()?;
        #[cfg(target_os = "linux")]
        let memory_flavor;
        let consumer_buffer = match checked_out_memory {
            #[cfg(target_os = "linux")]
            CheckedOutPixelBufferMemory::DmaBuf { plane_fds } => {
                // Refused before the dups exist: a multi-plane refusal from the
                // RHI leaves its dups unclosed (see `close_single_plane_dup_vulkan_refused`).
                if !vulkan_device.supports_dma_buf_memory_import() {
                    return Err(PyRuntimeError::new_err(format!(
                        "surface {surface_id:?} crosses as dma_buf, and this helper's device \
                         ({}) did not enable VK_EXT_external_memory_dma_buf, so it cannot \
                         import it",
                        vulkan_device.name()
                    )));
                }
                let dup_raw_fds = duplicate_plane_fds_for_import(&plane_fds)?;
                let consumer_buffer = ConsumerVulkanBuffer::from_dma_buf_fds(
                    &vulkan_device,
                    &dup_raw_fds,
                    &plane_sizes,
                )
                .map_err(|import_failure| {
                    close_single_plane_dup_vulkan_refused(&dup_raw_fds);
                    PyRuntimeError::new_err(format!(
                        "Vulkan could not import surface {surface_id:?}'s DMA-BUF planes: \
                         {import_failure}"
                    ))
                })?;
                memory_flavor = HelperPixelBufferMemoryFlavor::DmaBuf {
                    exportable_plane_fds: plane_fds,
                };
                consumer_buffer
            }
            CheckedOutPixelBufferMemory::OpaqueHandle {
                memory_handle,
                vk_memory_type_index: stated_memory_type_index,
                #[cfg(target_os = "linux")]
                exporting_device_uuid,
                #[cfg(target_os = "windows")]
                    exporting_device_uuid: _,
            } => {
                #[cfg(target_os = "linux")]
                {
                    memory_flavor = HelperPixelBufferMemoryFlavor::OpaqueFd {
                        exportable_memory_fd: duplicate_memory_fd(
                            &memory_handle,
                            format_args!("opaque_fd pixel buffer {surface_id:?}'s"),
                        )?,
                        export_contract: OpaqueFdExportContract {
                            vk_memory_type_index: stated_memory_type_index,
                            exporting_device_uuid,
                        },
                    };
                }
                let consumer_buffer =
                    ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index(
                        &vulkan_device,
                        memory_handle,
                        plane0_size,
                        stated_memory_type_index,
                    )
                    .map_err(|import_failure| {
                        PyRuntimeError::new_err(format!(
                            "Vulkan could not import opaque_fd pixel buffer {surface_id:?} at \
                             memory type index {stated_memory_type_index}: {import_failure}"
                        ))
                    })?;
                if consumer_buffer.mapped_ptr().is_null() {
                    return Err(PyRuntimeError::new_err(format!(
                        "opaque_fd pixel buffer {surface_id:?} imported without a host mapping; \
                         the CPU doors read the mapping, so there is nothing to hand out"
                    )));
                }
                consumer_buffer
            }
        };

        Ok(HelperPoolSlotImport::PixelBuffer(Arc::new(
            HelperPixelBufferPoolSlotImport {
                consumer_buffer,
                #[cfg(target_os = "linux")]
                memory_flavor,
                width,
                height,
                format,
                bytes_per_row,
            },
        )))
    }

    fn frame_checked_out_over_a_pool_slot_import(
        self: &Arc<Self>,
        surface_id: &str,
        producer_image_layout: ProducerImageLayoutOfAFrame<'_>,
        pool_slot_import: HelperPoolSlotImport,
        held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    ) -> PyResult<HelperCheckedOutSurface> {
        match pool_slot_import {
            HelperPoolSlotImport::PixelBuffer(pixel_buffer_pool_slot_import) => Ok(
                HelperCheckedOutSurface::PixelBuffer(HelperCheckedOutPixelSurface {
                    surface_id: surface_id.to_string(),
                    width: pixel_buffer_pool_slot_import.width,
                    height: pixel_buffer_pool_slot_import.height,
                    format: pixel_buffer_pool_slot_import.format,
                    bytes_per_row: pixel_buffer_pool_slot_import.bytes_per_row,
                    pixel_buffer_pool_slot_import,
                    release_to_parent: None,
                    writes_wait_for_the_gpu_reads: None,
                    #[cfg(target_os = "linux")]
                    unregister_foreign_from_surface_share: None,
                    held_against_producer_reuse,
                    exchange_client: Arc::clone(self),
                }),
            ),
            HelperPoolSlotImport::Texture(texture_pool_slot_import) => {
                let current_image_layout = match producer_image_layout {
                    ProducerImageLayoutOfAFrame::StatedByTheCheckOut(response) => {
                        texture::current_image_layout_of_a_texture_check_out(surface_id, response)?
                    }
                    ProducerImageLayoutOfAFrame::StatedByItsDescriptor { image_layout, .. } => {
                        image_layout
                    }
                };
                self.texture_checked_out_over_a_pool_slot_import(
                    surface_id,
                    current_image_layout,
                    producer_image_layout.produce_done_value(),
                    texture_pool_slot_import,
                    held_against_producer_reuse,
                )
                .map(HelperCheckedOutSurface::Texture)
            }
            HelperPoolSlotImport::StorageBuffer(storage_buffer_pool_slot_import) => self
                .storage_buffer_checked_out_over_a_pool_slot_import(
                    surface_id,
                    producer_image_layout.produce_done_value(),
                    storage_buffer_pool_slot_import,
                    held_against_producer_reuse,
                )
                .map(HelperCheckedOutSurface::StorageBuffer),
        }
    }
}

/// Where a frame's producer states the layout it left a texture in, and, on
/// its descriptor, the value its `produce_done` timeline reaches once the
/// write is done; 0 where no write signals one.
#[derive(Clone, Copy)]
enum ProducerImageLayoutOfAFrame<'reply> {
    StatedByTheCheckOut(&'reply serde_json::Value),
    StatedByItsDescriptor {
        image_layout: VulkanLayout,
        produce_done_value: u64,
    },
}

impl ProducerImageLayoutOfAFrame<'_> {
    /// The value the frame's `produce_done` timeline reaches once its write
    /// is done, as its descriptor names it; 0 for a frame reached through a
    /// checkout, whose answer the engine gave once the writes submitted to the
    /// surface had completed.
    fn produce_done_value(&self) -> u64 {
        match self {
            Self::StatedByTheCheckOut(_) => 0,
            Self::StatedByItsDescriptor {
                produce_done_value, ..
            } => *produce_done_value,
        }
    }
}

/// The connection to the surface-share service over the channel the
/// parent named.
pub(super) fn surface_share_connection_over_the_channel_named(
    surface_share_channel_name: std::ffi::OsString,
) -> SurfaceShareConnectionOfThisImporter<HelperPoolSlotImport> {
    SurfaceShareConnectionOfThisImporter::new(std::path::PathBuf::from(surface_share_channel_name))
}

impl HelperCheckedOutPixelSurface {
    /// Where the CPU addresses this surface's pixels in this process, or
    /// null when its import has no host mapping.
    pub(crate) fn host_mapped_base_address(&self) -> *mut u8 {
        self.pixel_buffer_pool_slot_import
            .consumer_buffer
            .mapped_ptr()
    }
}

/// The OPAQUE_FD pixel-buffer arm against an engine-exported allocation. Needs
/// a Vulkan device and skips where none comes up — the rig runs it on NVIDIA
/// and on lavapipe.
#[cfg(test)]
mod opaque_fd_pixel_buffer_import_tests;

/// The per-slot import cache against engine-exported pool slots. Needs a
/// Vulkan device and skips where none comes up — the rig runs it on NVIDIA
/// and on lavapipe.
#[cfg(test)]
mod pool_slot_import_once_tests;

/// Frames claimed in their pool's claim table against engine-exported pool
/// slots. Needs a Vulkan device and skips where none comes up — the rig runs
/// it on NVIDIA and on lavapipe.
#[cfg(test)]
mod gpu_pool_claim_table_read_tests;

#[cfg(all(test, target_os = "windows"))]
mod windows_foreign_d3d11_texture_tests;
#[cfg(all(test, target_os = "windows"))]
mod windows_foreign_opaque_handle_tests;
