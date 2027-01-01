// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::python_attached_from_any_thread::{
    detached_from_any_thread, words_of_an_error_from_any_thread,
};
use crate::python_helper_process_pixel_exchange::AcquiredTextureShape;
use std::sync::Arc;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::types::PyDict;
use streamlib_consumer_rhi::{
    ConsumerVulkanBuffer, ConsumerVulkanDevice, ConsumerVulkanTexture,
    ConsumerVulkanTimelineSemaphore, TextureFormat, VulkanImageUsage, VulkanLayout,
};
use streamlib_gpu_frame_import_client::SurfaceShareTransferredHandle;

use super::super::{
    AcquireAnswered, HelperCheckedOutSurface, HelperProcessGpuExchangeClient,
    HelperSurfaceHeldAgainstProducerReuse, HelperSurfaceReleaseDebt, NodeOutputPoolRequest,
    escalate_round_trip_to_parent, pooled_frame_an_acquire_answered,
    required_positive_u32_check_out_metadata_field, vk_image_creation_recipe_of_check_out,
    write_copied_into_by_a_frame_program_onto_escalate_op,
    write_stays_in_the_node_onto_escalate_op,
};
use super::{
    HelperIOSurfaceCpuLock, HelperIOSurfaceUseCountClaim, HelperPoolSlotImport,
    IOSurfaceLockRefused, IOSurfaceMachPortExportDescription,
};
use crate::python_node_context::ExportedVkImageCreationRecipe;
use streamlib::sdk::engine::apple_surface_share::RetainedIOSurfaceSharedAcrossThreads;

/// A texture pool slot as this helper imported it, shared by every frame over
/// the slot: the engine's image rebuilt over its IOSurface on this process's
/// own device, and the timeline pair that keeps the crossing coordinated.
pub(crate) struct HelperIOSurfaceTexturePoolSlotImport {
    consumer_texture: ConsumerVulkanTexture,
    /// The surface the image is created over — the CPU door's memory.
    iosurface: RetainedIOSurfaceSharedAcrossThreads,
    /// The surface's pages imported as a buffer, on the first device-tensor
    /// reach: an image's own memory maps a private copy, so the no-copy
    /// `MTLBuffer` a Metal capsule points at comes from here.
    iosurface_pages_import: parking_lot::Mutex<Option<ConsumerVulkanBuffer>>,
    width: u32,
    height: u32,
    format: TextureFormat,
    /// The engine image's creation recipe, as the registration carried it —
    /// what a raw-handle importer rebuilds the image from.
    vk_image_creation_recipe: ExportedVkImageCreationRecipe,
    /// The producer's edge of the pair. Nothing signals it today — the
    /// escalate dispatch retires its GPU work before any consumer can learn
    /// the id — so there is no wire value to wait on; the import holds the
    /// edge so a producer that starts signaling finds its consumers on it.
    #[expect(
        dead_code,
        reason = "no wire value exists to wait on yet; held for the pair's producer side"
    )]
    produce_done_timeline: ConsumerVulkanTimelineSemaphore,
    /// This side's edge, signaled once at each frame's release.
    consume_done_timeline: ConsumerVulkanTimelineSemaphore,
}

impl HelperIOSurfaceTexturePoolSlotImport {
    /// The slot's IOSurface.
    pub(super) fn iosurface(&self) -> &objc2_io_surface::IOSurfaceRef {
        &self.iosurface
    }
}

/// A texture-backed frame this helper holds, over its pool slot's import.
///
/// The surface's storage is its own linear rows, so the CPU reaches the
/// pixels through the surface itself under its lock — the same memory the
/// engine's image and this side's image both address, with no staging.
pub(crate) struct HelperCheckedOutTextureSurface {
    pub(crate) surface_id: String,
    texture_pool_slot_import: Arc<HelperIOSurfaceTexturePoolSlotImport>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    iosurface_cpu_lock: HelperIOSurfaceCpuLock,
    /// The layout this side's image sits in — seeded from the layout the
    /// producer published, republished at release.
    current_image_layout: VulkanLayout,
    /// Present only on an acquired texture — a resolved one belongs to its
    /// acquirer.
    pub(crate) release_to_parent: Option<HelperSurfaceReleaseDebt>,
    #[expect(
        dead_code,
        reason = "settled by its own Drop; nothing reads it, and that is the point"
    )]
    iosurface_use_count_claim: HelperIOSurfaceUseCountClaim,
    #[expect(
        dead_code,
        reason = "settled by its own Drop; nothing reads it, and that is the point"
    )]
    held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    exchange_client: Arc<HelperProcessGpuExchangeClient>,
}

impl HelperCheckedOutTextureSurface {
    /// The host view of the texture's pixels: its IOSurface's own rows, at
    /// the surface's stride.
    pub(crate) fn host_visible_pixel_plane_view(
        &self,
    ) -> PyResult<crate::python_gpu_surface_pixel_exchange::HostVisiblePixelPlaneView> {
        let format = self.format.host_view_pixel_format().ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "texture {:?} is {:?}, which is planar; one host view cannot span it",
                self.surface_id, self.format
            ))
        })?;
        let iosurface = &self.texture_pool_slot_import.iosurface;
        Ok(
            crate::python_gpu_surface_pixel_exchange::HostVisiblePixelPlaneView {
                base_address: iosurface.base_address().as_ptr().cast(),
                bytes_per_row: iosurface.bytes_per_row() as u64,
                width: self.width,
                height: self.height,
                format,
            },
        )
    }

    /// Take the IOSurface lock for CPU access, read-only or read-write,
    /// unless this texture already holds it.
    pub(crate) fn lock_the_iosurface_for_cpu_access_once(&self, read_only: bool) -> PyResult<()> {
        self.iosurface_cpu_lock
            .lock_unless_held(&self.texture_pool_slot_import.iosurface, read_only)
            .map_err(|refused| self.iosurface_lock_error(refused))
    }

    /// Release the IOSurface lock this texture's CPU access holds, if any.
    pub(crate) fn unlock_the_iosurface_after_cpu_access(&self) -> PyResult<()> {
        self.iosurface_cpu_lock
            .release(&self.texture_pool_slot_import.iosurface)
            .map_err(|refused| self.iosurface_lock_error(refused))
    }

    fn iosurface_lock_error(&self, refused: IOSurfaceLockRefused) -> PyErr {
        PyRuntimeError::new_err(format!("{refused} on texture {:?}", self.surface_id))
    }

    /// A fresh send right to the texture's IOSurface plus the image recipe
    /// it backs.
    pub(crate) fn export_iosurface(&self) -> PyResult<IOSurfaceMachPortExportDescription> {
        IOSurfaceMachPortExportDescription::minted_from(
            &self.texture_pool_slot_import.iosurface,
            &self.surface_id,
            self.width,
            self.height,
            self.format.wire_name(),
            Some(self.texture_pool_slot_import.vk_image_creation_recipe),
        )
    }

    /// A no-copy `MTLBuffer` over the texture's IOSurface rows, importing the
    /// pages on first ask.
    pub(crate) fn metal_buffer_over_the_iosurface_pages(
        &self,
    ) -> PyResult<objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLBuffer>>>
    {
        let mut iosurface_pages_import =
            self.texture_pool_slot_import.iosurface_pages_import.lock();
        if iosurface_pages_import.is_none() {
            let vulkan_device = self.exchange_client.consumer_vulkan_device()?;
            let imported = ConsumerVulkanBuffer::from_iosurface_pages(
                &vulkan_device,
                &self.texture_pool_slot_import.iosurface,
            )
            .map_err(|import_failure| {
                PyRuntimeError::new_err(format!(
                    "texture {:?}'s IOSurface pages would not import as a buffer, so no \
                         Metal buffer can alias them: {import_failure}",
                    self.surface_id
                ))
            })?;
            *iosurface_pages_import = Some(imported);
        }
        iosurface_pages_import
            .as_ref()
            .expect("the import was stored above")
            .exported_metal_buffer()
            .map_err(|export_failure| {
                PyRuntimeError::new_err(format!(
                    "texture {:?} has no Metal buffer over its IOSurface: {export_failure}",
                    self.surface_id
                ))
            })
    }
}

impl Drop for HelperCheckedOutTextureSurface {
    /// The release half of the crossing: let the CPU lock go, signal this
    /// side's consume edge, republish the layout. Best-effort throughout — a
    /// parent that is gone reclaims everything with the connection — and the
    /// debt fields settle after this body.
    ///
    /// The publish is a Mach round trip, so it runs detached — this can be a
    /// capsule deleter running under the child's GIL, or one running once the
    /// interpreter is gone, when it still runs.
    fn drop(&mut self) {
        let release_failures = detached_from_any_thread(|| {
            let mut release_failures: Vec<String> = Vec::new();
            let texture_pool_slot_import = &self.texture_pool_slot_import;
            if let Err(refused) = self
                .iosurface_cpu_lock
                .release(&texture_pool_slot_import.iosurface)
            {
                release_failures.push(refused.to_string());
            }
            let consume_done_timeline = &texture_pool_slot_import.consume_done_timeline;
            let signaled = consume_done_timeline
                .current_value()
                .and_then(|value| consume_done_timeline.signal_host(value + 1));
            if let Err(signal_failure) = signaled {
                release_failures.push(format!("consume_done signal failed: {signal_failure}"));
            }
            if self.current_image_layout != VulkanLayout::UNDEFINED {
                if let Err(barrier_failure) = texture_pool_slot_import
                    .consumer_texture
                    .release_to_foreign_layout(self.current_image_layout, self.current_image_layout)
                {
                    release_failures.push(format!("QFOT release failed: {barrier_failure}"));
                }
                if let Err(publish_failure) =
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

/// Import one timeline edge of a texture checkout from its shared event's
/// port, or refuse the checkout naming the edge — a consumer outside the
/// pair is an unsynchronized reader.
fn import_timeline_edge_for_texture_check_out(
    vulkan_device: &Arc<ConsumerVulkanDevice>,
    surface_id: &str,
    edge_name: &str,
    edge_port: &SurfaceShareTransferredHandle,
) -> PyResult<ConsumerVulkanTimelineSemaphore> {
    ConsumerVulkanTimelineSemaphore::from_imported_metal_shared_event_mach_send_right(
        vulkan_device,
        edge_port,
    )
    .map_err(|import_failure| {
        PyRuntimeError::new_err(format!(
            "texture {surface_id:?}'s {edge_name} timeline would not import \
             ({import_failure}); a consumer outside the timeline pair is an unsynchronized \
             reader"
        ))
    })
}

/// A texture the parent allocated that never crosses to this helper: a depth
/// texture, which only the parent's draw attaches. The helper holds its id
/// and the release it owes, and has no pixels to read or image to import.
pub(crate) struct HelperParentOnlyTexture {
    pub(crate) surface_id: String,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    #[expect(
        dead_code,
        reason = "the field is the release; its Drop pays the parent"
    )]
    pub(crate) release_to_parent: Option<HelperSurfaceReleaseDebt>,
}

/// The refusal every pixel door gives a texture that never crossed.
pub(crate) fn a_texture_that_never_crosses_has_no_pixels(surface_id: &str) -> PyErr {
    PyRuntimeError::new_err(format!(
        "texture {surface_id:?} stays in the engine: a depth texture stays with the draw that \
         attaches it as its depth_target, and a texture with a mip chain with the kernels that \
         draw into it and sample it, so it has no pixels this node can read"
    ))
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
    ) -> PyResult<HelperCheckedOutSurface> {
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
            handle_id: response
                .get_item("handle_id")
                .map_err(|_| {
                    PyRuntimeError::new_err(
                        "the parent's acquire_texture response carried no handle_id",
                    )
                })?
                .extract()?,
            gpu_pool_slot_frame: pooled_frame_an_acquire_answered(&response),
            width,
            height,
            format: wire_format_name,
            mip_level_count,
            shape,
        };
        self.texture_an_acquire_answered(python, answered, node_output_pool)
    }

    /// The texture a parent's answer to an acquire names, checked out and
    /// imported where it crosses: an `acquire_texture`'s, or a pass list's
    /// for a frame it exported, which is pooled. A texture acquired from no
    /// pool owes its release once dropped.
    pub(crate) fn texture_an_acquire_answered(
        self: &Arc<Self>,
        python: Python<'_>,
        answered: AcquireAnswered<'_, '_>,
        node_output_pool: Option<NodeOutputPoolRequest<'_>>,
    ) -> PyResult<HelperCheckedOutSurface> {
        let AcquireAnswered {
            handle_id,
            gpu_pool_slot_frame,
            width,
            height,
            format: wire_format_name,
            mip_level_count,
            shape,
        } = answered;
        self.note_the_pooled_frame_an_acquire_answered(&handle_id, gpu_pool_slot_frame.as_ref())?;
        let release_to_parent = self.release_debt_unless_pooled(node_output_pool, &handle_id);
        // A depth or block-compressed texture, a mip chain, a cube and a volume
        // never cross: the engine allocates none of them over an IOSurface, so
        // there is nothing to check out.
        if let Some(format) = TextureFormat::from_wire_name(wire_format_name).filter(|format| {
            format.is_depth()
                || format.is_block_compressed()
                || mip_level_count > 1
                || shape != AcquiredTextureShape::Flat
        }) {
            return Ok(HelperCheckedOutSurface::ParentOnlyTexture(
                HelperParentOnlyTexture {
                    surface_id: handle_id,
                    width,
                    height,
                    format,
                    release_to_parent,
                },
            ));
        }
        let checked_out = python
            .detach(|| self.check_out_and_import(&handle_id))
            .map_err(|check_out_failure| {
                PyRuntimeError::new_err(format!(
                    "texture {handle_id:?} did not cross to this helper: {check_out_failure}. A \
                     texture crosses on macOS only when the engine allocated it over an \
                     IOSurface, which it does for any single-plane format on a device with \
                     VK_EXT_metal_objects"
                ))
            })?;
        let HelperCheckedOutSurface::Texture(mut checked_out_texture) = checked_out else {
            return Err(PyRuntimeError::new_err(format!(
                "acquire_texture's allocation {handle_id:?} resolved to a pixel buffer \
                 registration; a pool cannot answer a texture acquire with a buffer"
            )));
        };
        checked_out_texture.release_to_parent = release_to_parent;
        Ok(HelperCheckedOutSurface::Texture(checked_out_texture))
    }

    /// A texture pool slot's import, from the registration a checkout or a
    /// pool slot import answered and the ports it carried: the engine's image
    /// rebuilt over the IOSurface on this process's device, and the timeline
    /// pair joined.
    pub(super) fn import_texture_pool_slot(
        &self,
        surface_id: &str,
        response: &serde_json::Value,
        received_ports: Vec<SurfaceShareTransferredHandle>,
    ) -> PyResult<HelperPoolSlotImport> {
        let width = required_positive_u32_check_out_metadata_field(response, surface_id, "width")?;
        let height =
            required_positive_u32_check_out_metadata_field(response, surface_id, "height")?;
        let format_name = response
            .get("format")
            .and_then(|value| value.as_str())
            .unwrap_or("unknown");
        let format = TextureFormat::from_wire_name(format_name).ok_or_else(|| {
            PyRuntimeError::new_err(format!(
                "check_out of texture {surface_id:?} named an unknown format {format_name:?}"
            ))
        })?;
        let usage = response
            .get("vk_image_usage")
            .and_then(|value| value.as_u64())
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| {
                PyRuntimeError::new_err(format!(
                    "check_out of texture {surface_id:?} carried no vk_image_usage"
                ))
            })
            .map(VulkanImageUsage)?;

        let [iosurface_port, produce_done_port, consume_done_port] =
            <[_; 3]>::try_from(received_ports).map_err(|received_ports: Vec<_>| {
                PyRuntimeError::new_err(format!(
                    "check_out of texture {surface_id:?} carried {} port(s), not its IOSurface \
                     and both timeline edges",
                    received_ports.len()
                ))
            })?;
        let iosurface = super::iosurface_named_by_the_check_out_port(
            &format!("texture {surface_id:?}"),
            iosurface_port,
        )?;
        let vulkan_device = self.consumer_vulkan_device()?;
        let consumer_texture = ConsumerVulkanTexture::from_iosurface(
            &vulkan_device,
            &iosurface,
            width,
            height,
            format,
            usage,
        )
        .map_err(|import_failure| {
            PyRuntimeError::new_err(format!(
                "Vulkan could not import texture {surface_id:?}'s IOSurface: {import_failure}"
            ))
        })?;
        let produce_done_timeline = import_timeline_edge_for_texture_check_out(
            &vulkan_device,
            surface_id,
            "produce_done",
            &produce_done_port,
        )?;
        let consume_done_timeline = import_timeline_edge_for_texture_check_out(
            &vulkan_device,
            surface_id,
            "consume_done",
            &consume_done_port,
        )?;
        Ok(HelperPoolSlotImport::Texture(Arc::new(
            HelperIOSurfaceTexturePoolSlotImport {
                consumer_texture,
                iosurface: RetainedIOSurfaceSharedAcrossThreads::new(iosurface),
                iosurface_pages_import: parking_lot::Mutex::new(None),
                width,
                height,
                format,
                vk_image_creation_recipe: vk_image_creation_recipe_of_check_out(response),
                produce_done_timeline,
                consume_done_timeline,
            },
        )))
    }

    /// One texture frame over its pool slot's import: acquire the image from
    /// the layout the producer left it in, and take the frame's use-count
    /// claim.
    pub(super) fn texture_frame_over_a_pool_slot_import(
        self: &Arc<Self>,
        surface_id: &str,
        producer_image_layout: VulkanLayout,
        texture_pool_slot_import: Arc<HelperIOSurfaceTexturePoolSlotImport>,
        held_against_producer_reuse: HelperSurfaceHeldAgainstProducerReuse,
    ) -> PyResult<HelperCheckedOutTextureSurface> {
        texture_pool_slot_import
            .consumer_texture
            .acquire_from_foreign_layout(producer_image_layout)
            .map_err(|barrier_failure| {
                PyRuntimeError::new_err(format!(
                    "texture {surface_id:?}'s acquire barrier failed: {barrier_failure}"
                ))
            })?;
        Ok(HelperCheckedOutTextureSurface {
            surface_id: surface_id.to_string(),
            width: texture_pool_slot_import.width,
            height: texture_pool_slot_import.height,
            format: texture_pool_slot_import.format,
            iosurface_use_count_claim: HelperIOSurfaceUseCountClaim::claiming(
                HelperPoolSlotImport::Texture(Arc::clone(&texture_pool_slot_import)),
            ),
            texture_pool_slot_import,
            iosurface_cpu_lock: HelperIOSurfaceCpuLock::default(),
            current_image_layout: producer_image_layout,
            release_to_parent: None,
            held_against_producer_reuse,
            exchange_client: Arc::clone(self),
        })
    }
}

/// The layout a texture checkout says its producer left the image in.
pub(super) fn current_image_layout_of_a_texture_check_out(
    response: &serde_json::Value,
) -> VulkanLayout {
    VulkanLayout(
        response
            .get("current_image_layout")
            .and_then(|value| value.as_i64())
            .and_then(|value| i32::try_from(value).ok())
            .unwrap_or(VulkanLayout::UNDEFINED.0),
    )
}

/// The macOS texture arm against a real Mach service: the registration's
/// IOSurface and timeline pair imported, the CPU door on the surface's own
/// rows, and the release. Needs a Vulkan device and a Metal device, and says
/// so rather than failing where there is neither.
#[cfg(test)]
mod texture_check_out_tests;
