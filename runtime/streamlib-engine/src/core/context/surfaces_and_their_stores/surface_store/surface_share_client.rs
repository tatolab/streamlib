// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_surface_client::{
    MAX_SURFACE_SHARE_HANDLES, OwnedSurfaceShareHandle, connect_to_surface_share,
    lend_a_surface_share_handle, send_request_with_handles,
};

use crate::core::rhi::PixelBuffer;
#[cfg(test)]
use crate::core::rhi::PixelFormat;
use crate::core::{Error, Result};
use crate::host_rhi::HostTextureExt;

use super::registration_payloads::{
    AnnouncedTimelineEdges, PixelBufferShapeOnTheWire, exported_plane_wire_handles,
    exported_timeline_edge_opaque_handle, memory_type_index_stated_by_an_opaque_handle_export,
    opaque_handle_texture_registration_payload, pixel_buffer_check_in_payload,
    pixel_buffer_registration_payload, storage_buffer_registration_payload,
    surface_export_staging_registration_payload,
};
use super::surface_share_replies::{
    pixel_buffer_imported_from_surface_share_reply, pixel_format_extent_and_planes_of_lookup_reply,
};
use super::{
    PixelBufferWithItsPlaneLayout, SurfaceStoreInner, refusal_of_a_registration_answer,
    surface_id_of_check_in_answer,
};

impl SurfaceStoreInner {
    /// Connect to the surface-share service.
    pub(crate) fn connect(&self) -> Result<()> {
        let connection = connect_to_surface_share(std::path::Path::new(&self.service_name))
            .map_err(|e| {
                Error::Configuration(format!(
                    "Failed to connect to the surface-share service at '{}': {}",
                    self.service_name, e
                ))
            })?;

        *self.connection.lock() = Some(connection);

        tracing::info!(
            "SurfaceStore: Connected to surface-share service at '{}'",
            self.service_name
        );

        Ok(())
    }

    /// Check in a pixel buffer, returning a surface ID.
    pub(crate) fn check_in(&self, pixel_buffer: &PixelBuffer) -> Result<String> {
        let exported_planes = exported_plane_wire_handles(pixel_buffer)?;

        let request = pixel_buffer_check_in_payload(
            &self.runtime_id,
            PixelBufferShapeOnTheWire::of(pixel_buffer),
            &exported_planes,
        );

        let response = self.send_surface_share_request_owning_handles(
            "check_in",
            &request,
            exported_planes.plane_handles,
        )?;

        let surface_id = surface_id_of_check_in_answer(&response)?;

        self.cache
            .lock()
            .insert(surface_id.clone(), pixel_buffer.clone());

        tracing::debug!("SurfaceStore: Checked in as '{}'", surface_id);

        Ok(surface_id)
    }

    /// Check `pixel_buffer`'s memory in as a `width` × `height`
    /// `pixel_format` surface laid out as `planes` — the registration a
    /// helper's foreign-allocation adoption makes.
    #[cfg(test)]
    pub(crate) fn check_in_with_a_pixel_plane_layout(
        &self,
        pixel_buffer: &PixelBuffer,
        pixel_format: PixelFormat,
        width: u32,
        height: u32,
        planes: &crate::core::rhi::PixelPlanesWithinOneAllocation,
    ) -> Result<String> {
        let exported_planes = exported_plane_wire_handles(pixel_buffer)?;
        let mut request = pixel_buffer_check_in_payload(
            &self.runtime_id,
            PixelBufferShapeOnTheWire {
                width,
                height,
                format: pixel_format,
            },
            &exported_planes,
        );
        planes.write_surface_share_fields(&mut request);
        let response = self.send_surface_share_request_owning_handles(
            "check_in",
            &request,
            exported_planes.plane_handles,
        )?;
        if let Some(refusal) = response.get("error").and_then(serde_json::Value::as_str) {
            return Err(Error::Configuration(format!("check_in: {refusal}")));
        }
        surface_id_of_check_in_answer(&response)
    }

    /// Check out a surface by ID.
    pub(crate) fn check_out(&self, surface_id: &str) -> Result<PixelBuffer> {
        if let Some(cached) = self.cache.lock().checked_out_clone(surface_id) {
            return Ok(cached);
        }

        // Cache miss - fetch from the surface-share service
        tracing::debug!(
            "SurfaceStore: Cache miss for '{}', fetching from the surface-share service",
            surface_id
        );

        // `lookup`, not `check_out`: this store is the service owner's own
        // process, and the cached `PixelBuffer` clone it takes below IS its
        // protection — the pool's in-process refcount. A `check_out` here
        // would mint a lease on the host's own long-lived connection that
        // nothing ever releases (the host's `release` op unregisters, it
        // does not unlease), pinning the slot for the runtime's life.
        let (response, reply_handles) = self.lookup_reply_and_its_handles(surface_id)?;
        let pixel_buffer =
            pixel_buffer_imported_from_surface_share_reply("check_out", &response, reply_handles)?;

        // Cache for future use
        self.cache
            .lock()
            .insert(surface_id.to_string(), pixel_buffer.clone());

        Ok(pixel_buffer)
    }

    /// Send one request under `operation`'s name, giving the service `handles`, and return its
    /// reply.
    ///
    /// By value, so this side's copies close here: the service holds its own from the send on.
    pub(super) fn send_surface_share_request_owning_handles(
        &self,
        operation: &str,
        request: &serde_json::Value,
        handles: Vec<OwnedSurfaceShareHandle>,
    ) -> Result<serde_json::Value> {
        let (response, _no_reply_handles) =
            self.surface_share_round_trip(operation, request, &handles, 0)?;
        Ok(response)
    }

    fn surface_share_round_trip(
        &self,
        operation: &str,
        request: &serde_json::Value,
        handles: &[OwnedSurfaceShareHandle],
        most_reply_handles: usize,
    ) -> Result<(serde_json::Value, Vec<OwnedSurfaceShareHandle>)> {
        let connection = self.connection.lock();
        let connection = connection.as_ref().ok_or_else(|| {
            Error::Configuration("SurfaceStore not connected to surface-share service".into())
        })?;
        send_request_with_handles(
            connection,
            request,
            &handles
                .iter()
                .map(lend_a_surface_share_handle)
                .collect::<Vec<_>>(),
            most_reply_handles,
        )
        .map_err(|failure| {
            Error::Configuration(format!("surface-share {operation} failed: {failure}"))
        })
    }

    /// Send one `register` request and hold the service to its answer.
    fn send_surface_share_registration(
        &self,
        operation: &str,
        request: &serde_json::Value,
        handles: Vec<OwnedSurfaceShareHandle>,
    ) -> Result<()> {
        let response =
            self.send_surface_share_request_owning_handles(operation, request, handles)?;
        refusal_of_a_registration_answer(operation, &response)
    }

    /// Register a DEVICE_LOCAL OPAQUE_FD tensor storage buffer under
    /// `surface_id` as a `storage_buffer` surface carrying `shape` and `dtype`,
    /// with the buffer's completion timeline as its `produce_done` where it
    /// carries one that exports, which a checkout hands the importer to wait
    /// on.
    ///
    /// Its one plane is the tensor's exact byte size — what a CUDA import
    /// maps — not the allocation's rounded size.
    pub(crate) fn register_storage_buffer(
        &self,
        surface_id: &str,
        buffer: &crate::core::rhi::Buffer,
        tensor_layout: &crate::core::rhi::TensorStorageBufferLayout,
    ) -> Result<()> {
        let host_buffer = buffer.host_inner();
        let memory_type_index = memory_type_index_stated_by_an_opaque_handle_export(
            host_buffer.vma_allocation_memory_type_index(),
            surface_id,
            "OPAQUE_FD tensor storage buffer registration",
        )?;
        let exporting_device_uuid = streamlib_consumer_rhi::lowercase_hex_of_vulkan_device_uuid(
            host_buffer.vulkan_device().physical_device_uuid(),
        );
        let memory_handle = host_buffer.export_opaque_handle_to_memory()?;
        let produce_done_handle = buffer
            .completion_timeline()
            .filter(|completion_timeline| completion_timeline.timeline().is_exportable())
            .map(|completion_timeline| {
                exported_timeline_edge_opaque_handle(
                    "register_storage_buffer",
                    "produce_done",
                    completion_timeline.timeline(),
                )
            })
            .transpose()?;
        let request = storage_buffer_registration_payload(
            surface_id,
            &self.runtime_id,
            tensor_layout,
            memory_type_index,
            &exporting_device_uuid,
            produce_done_handle.is_some(),
        );
        let mut wire_handles_in_published_order = vec![memory_handle];
        wire_handles_in_published_order.extend(produce_done_handle);
        self.send_surface_share_registration(
            "register_storage_buffer",
            &request,
            wire_handles_in_published_order,
        )
    }

    /// Register a buffer with the surface-share service.
    ///
    /// The plane sizes travel with the registration because a checkout's
    /// importer derives the row pitch from them; a registration without
    /// sizes checks out as an unusable zero-byte plane.
    pub(crate) fn register_buffer(&self, pool_id: &str, pixel_buffer: &PixelBuffer) -> Result<()> {
        let exported_planes = exported_plane_wire_handles(pixel_buffer)?;

        let request = pixel_buffer_registration_payload(
            pool_id,
            &self.runtime_id,
            PixelBufferShapeOnTheWire::of(pixel_buffer),
            &exported_planes,
            None,
        );

        self.send_surface_share_registration("register", &request, exported_planes.plane_handles)?;
        tracing::debug!("SurfaceStore: Registered buffer '{}'", pool_id);
        Ok(())
    }

    /// Register a surface-export staging buffer and, where the device
    /// exports one, the timeline its refills signal, so a helper process can
    /// check them out and reach the staging — importing it into an external device API, or
    /// mapping it, according to the residency it was minted at.
    ///
    /// The staging is one flat OPAQUE_FD allocation, never a pixel
    /// buffer: pool allocations are DMA-BUF-flavored wherever the device
    /// exports DMA-BUF, external device APIs import OPAQUE_FD, and on NVIDIA
    /// one allocation cannot export both. That is why this cannot go through
    /// [`Self::register_pixel_buffer_with_timeline`], which takes a
    /// [`PixelBuffer`] and its plane handles.
    ///
    /// The refill timeline travels in the `produce_done` slot, and
    /// `consume_done` stays empty. That is the shape, not a compromise:
    /// the host produces the staging's contents and the consumer waits
    /// before reading, which is exactly the `produce_done` edge — and
    /// there is no consumer-side drain for the host to wait on, because
    /// each refill overwrites the staging wholesale. `None` registers the
    /// staging alone, with `produce_done` empty too: on a device that
    /// exports no timeline every copy is retired on the host before the
    /// escalate reply, so the consumer has nothing to wait on.
    pub(crate) fn register_surface_export_staging(
        &self,
        surface_id: &str,
        staging_buffer: &crate::vulkan::rhi::HostVulkanBuffer,
        staging_byte_size: u64,
        pixel_extent: Option<crate::core::context::StagedPixelExtent>,
        exporting_device_uuid: [u8; 16],
        refill_done: Option<&crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
    ) -> Result<()> {
        // Read ahead of the export so a staging with no allocation to
        // state fails before an fd is minted. A conforming OPAQUE_FD
        // import binds the exporter's memory type index
        // (VUID-VkMemoryAllocateInfo-allocationSize-01742) and OPAQUE_FD
        // has no fd-properties query to derive it from, so the consumer
        // has nowhere else to get it.
        let memory_type_index = memory_type_index_stated_by_an_opaque_handle_export(
            staging_buffer.vma_allocation_memory_type_index(),
            surface_id,
            "surface-export staging",
        )?;
        let mut registered_handles = vec![staging_buffer.export_opaque_handle_to_memory()?];
        if let Some(refill_done) = refill_done {
            registered_handles.push(exported_timeline_edge_opaque_handle(
                "register_surface_export_staging",
                "refill_done",
                refill_done,
            )?);
        }

        let request = surface_export_staging_registration_payload(
            surface_id,
            &self.runtime_id,
            staging_byte_size,
            pixel_extent,
            memory_type_index,
            &streamlib_consumer_rhi::lowercase_hex_of_vulkan_device_uuid(exporting_device_uuid),
            refill_done.is_some(),
        );

        self.send_surface_share_registration(
            "register_surface_export_staging",
            &request,
            registered_handles,
        )?;
        tracing::debug!(
            "SurfaceStore: Registered surface-export staging '{}' ({} bytes)",
            surface_id,
            staging_byte_size,
        );
        Ok(())
    }

    /// `texture`'s memory as the one handle type it exports, and the `register`
    /// request that states what an importer of that type needs.
    fn memory_and_registration_payload_of_a_texture(
        &self,
        surface_id: &str,
        texture: &crate::core::rhi::Texture,
        has_produce_done: bool,
        has_consume_done: bool,
        current_image_layout: streamlib_consumer_rhi::VulkanLayout,
    ) -> Result<(OwnedSurfaceShareHandle, serde_json::Value)> {
        let texture = texture.vulkan_inner();
        #[cfg(target_os = "linux")]
        if !texture.is_exported_as_an_opaque_handle() {
            let request = super::registration_payloads::dma_buf_texture_registration_payload(
                texture,
                surface_id,
                &self.runtime_id,
                has_produce_done,
                has_consume_done,
                current_image_layout,
            );
            return Ok((
                super::dma_buf_textures_on_linux::dma_buf_exported_from(texture)?,
                request,
            ));
        }
        #[cfg(target_os = "windows")]
        if let Some(d3d11_texture_handle) = texture.d3d11_texture_handle() {
            if has_produce_done || has_consume_done {
                return Err(Error::GpuError(format!(
                    "surface {surface_id:?} is a Direct3D 11 texture, whose reader is a window, \
                     which waits on no timeline, so it cannot cross with one"
                )));
            }
            let request = super::registration_payloads::d3d11_texture_registration_payload(
                texture,
                surface_id,
                &self.runtime_id,
                current_image_layout,
            )?;
            let another_programs_handle =
                d3d11_texture_handle.try_clone().map_err(|not_duplicated| {
                    Error::GpuError(format!(
                        "the handle of surface {surface_id:?}'s Direct3D 11 texture did not \
                             duplicate: {not_duplicated}"
                    ))
                })?;
            return Ok((another_programs_handle, request));
        }
        let request = opaque_handle_texture_registration_payload(
            texture,
            surface_id,
            &self.runtime_id,
            has_produce_done,
            has_consume_done,
            current_image_layout,
        )?;
        Ok((texture.export_opaque_handle_to_memory()?, request))
    }

    /// Register a texture with the surface-share service: its memory as an
    /// opaque handle where it was created to export one, on Linux as a DMA-BUF,
    /// or on Windows as the Direct3D 11 texture it lies in.
    ///
    /// `produce_done` and `consume_done` are the producer's and the consumer's
    /// timelines, each signaled by that side alone and shared beside the
    /// memory. A consumer that waits on no Vulkan timeline, such as OpenGL,
    /// takes neither.
    pub(crate) fn register_texture(
        &self,
        surface_id: &str,
        texture: &crate::core::rhi::Texture,
        produce_done: Option<&crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        consume_done: Option<&crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        current_image_layout: streamlib_consumer_rhi::VulkanLayout,
    ) -> Result<()> {
        let produce_done_handle = produce_done
            .map(|edge| {
                exported_timeline_edge_opaque_handle("register_texture", "produce_done", edge)
            })
            .transpose()?;
        let consume_done_handle = consume_done
            .map(|edge| {
                exported_timeline_edge_opaque_handle("register_texture", "consume_done", edge)
            })
            .transpose()?;
        let (memory_handle, request) = self.memory_and_registration_payload_of_a_texture(
            surface_id,
            texture,
            produce_done_handle.is_some(),
            consume_done_handle.is_some(),
            current_image_layout,
        )?;

        let mut wire_handles_in_published_order: Vec<OwnedSurfaceShareHandle> = vec![memory_handle];
        wire_handles_in_published_order.extend(produce_done_handle);
        wire_handles_in_published_order.extend(consume_done_handle);
        self.send_surface_share_registration(
            "register_texture",
            &request,
            wire_handles_in_published_order,
        )?;

        tracing::debug!(
            "SurfaceStore: Registered texture '{}' (produce_done={}, consume_done={})",
            surface_id,
            produce_done.is_some(),
            consume_done.is_some(),
        );
        Ok(())
    }

    /// Register a host-allocated multi-plane pixel buffer with the
    /// surface-share service under an explicit `surface_id`, optionally
    /// shipping the host's exportable timeline semaphore alongside as an
    /// OPAQUE_FD.
    ///
    /// Distinct from [`Self::register_buffer`] (single-plane, no
    /// timeline) and [`Self::register_texture`] (image, with optional
    /// timeline). This is the cpu-readback adapter's registration path:
    /// the host pre-allocates one HOST_VISIBLE / HOST_COHERENT linear
    /// staging `VkBuffer` per plane and an exportable timeline; the
    /// subprocess `check_out`s the bundle once at registration time and
    /// imports each plane via [`streamlib_consumer_rhi::ConsumerVulkanBuffer::from_dma_buf_fds`]
    /// (or its one OPAQUE_FD plane via
    /// [`streamlib_consumer_rhi::ConsumerVulkanBuffer::from_opaque_handle_at_stated_memory_type_index`])
    /// + the timeline via [`streamlib_consumer_rhi::ConsumerVulkanTimelineSemaphore::from_imported_opaque_handle`].
    ///
    /// Per-acquire IPC after registration is a thin trigger that
    /// signals a new timeline value on the same shared timeline; no
    /// further FD passing is needed.
    pub(crate) fn register_pixel_buffer_with_timeline(
        &self,
        surface_id: &str,
        pixel_buffer: &PixelBuffer,
        produce_done: Option<&crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        consume_done: Option<&crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
    ) -> Result<()> {
        let exported_planes = exported_plane_wire_handles(pixel_buffer)?;

        // Export `produce_done` + `consume_done` as OPAQUE_FDs (the
        // single-writer-per-edge pair documented in
        // the single-writer-per-edge timeline rule). The
        // surface-share daemon's wire format peels both trailing FDs
        // in the published order.
        let produce_done_handle = produce_done
            .map(|edge| {
                exported_timeline_edge_opaque_handle(
                    "register_pixel_buffer_with_timeline",
                    "produce_done",
                    edge,
                )
            })
            .transpose()?;
        let consume_done_handle = consume_done
            .map(|edge| {
                exported_timeline_edge_opaque_handle(
                    "register_pixel_buffer_with_timeline",
                    "consume_done",
                    edge,
                )
            })
            .transpose()?;

        let request = pixel_buffer_registration_payload(
            surface_id,
            &self.runtime_id,
            PixelBufferShapeOnTheWire::of(pixel_buffer),
            &exported_planes,
            Some(AnnouncedTimelineEdges {
                has_produce_done: produce_done_handle.is_some(),
                has_consume_done: consume_done_handle.is_some(),
            }),
        );

        let mut wire_handles_in_published_order = exported_planes.plane_handles;
        wire_handles_in_published_order.extend(produce_done_handle);
        wire_handles_in_published_order.extend(consume_done_handle);
        self.send_surface_share_registration(
            "register_pixel_buffer_with_timeline",
            &request,
            wire_handles_in_published_order,
        )?;

        tracing::debug!(
            "SurfaceStore: Registered pixel buffer '{}' ({} plane(s), produce_done={}, consume_done={})",
            surface_id,
            exported_planes.plane_sizes.len(),
            produce_done.is_some(),
            consume_done.is_some(),
        );
        Ok(())
    }

    /// Look up a pixel buffer together with the format, extent and plane
    /// layout its registration states — a tight layout when it states none.
    ///
    /// Bypasses the lookup cache: that cache keeps no geometry, and a caller
    /// of this keeps what it resolves for as long as it reads the surface.
    pub(crate) fn lookup_pixel_buffer_with_its_plane_layout(
        &self,
        surface_id: &str,
    ) -> Result<PixelBufferWithItsPlaneLayout> {
        let (response, reply_handles) = self.lookup_reply_and_its_handles(surface_id)?;
        let pixel_buffer =
            pixel_buffer_imported_from_surface_share_reply("lookup", &response, reply_handles)?;
        let (pixel_format, width, height, planes) = pixel_format_extent_and_planes_of_lookup_reply(
            surface_id,
            &response,
            pixel_buffer.plane_size(0),
        )?;
        Ok(PixelBufferWithItsPlaneLayout {
            pixel_buffer,
            pixel_format,
            width,
            height,
            planes,
        })
    }

    /// One `lookup` round trip, and the handles the reply carried.
    pub(super) fn lookup_reply_and_its_handles(
        &self,
        surface_id: &str,
    ) -> Result<(serde_json::Value, Vec<OwnedSurfaceShareHandle>)> {
        self.surface_share_round_trip(
            "lookup",
            &serde_json::json!({
                "op": "lookup",
                "surface_id": surface_id,
            }),
            &[],
            MAX_SURFACE_SHARE_HANDLES,
        )
    }

    /// Lookup a buffer from the surface-share service.
    ///
    /// Checks the host-local cache first so producers that `check_in`'d the
    /// buffer in the same process (e.g. the escalate-on-behalf flow) skip the
    /// per-frame round trip and re-import.
    pub(crate) fn lookup_buffer(&self, pool_id: &str) -> Result<PixelBuffer> {
        if let Some(cached) = self.cache.lock().cached_clone(pool_id) {
            return Ok(cached);
        }

        let (response, reply_handles) = self.lookup_reply_and_its_handles(pool_id)?;
        pixel_buffer_imported_from_surface_share_reply("lookup", &response, reply_handles)
    }

    /// Publish a producer's post-release `VkImageLayout` for the given
    /// `surface_id`. Issued through the surface-share `update_layout`
    /// op: producers call this immediately after their QFOT
    /// release barrier records, so the next consumer's `lookup_texture`
    /// sees the post-release layout instead of the previous one.
    /// Returns `Ok(())` on success; `Err` on a connection failure or wire
    /// rejection (e.g., unknown surface_id).
    pub(crate) fn update_image_layout(
        &self,
        surface_id: &str,
        layout: streamlib_consumer_rhi::VulkanLayout,
    ) -> Result<()> {
        let request = serde_json::json!({
            "op": "update_layout",
            "surface_id": surface_id,
            "current_image_layout": layout.as_vk().as_raw(),
        });

        let (response, _no_reply_handles) =
            self.surface_share_round_trip("update_layout", &request, &[], 0)?;

        if let Some(error) = response.get("error").and_then(|v| v.as_str()) {
            return Err(Error::Configuration(format!("update_layout: {}", error)));
        }

        match response.get("success").and_then(|v| v.as_bool()) {
            Some(true) => Ok(()),
            Some(false) => Err(Error::Configuration(format!(
                "update_layout: surface_id '{}' not registered",
                surface_id
            ))),
            None => Err(Error::Configuration(
                "update_layout: malformed response (missing `success`)".into(),
            )),
        }
    }

    /// Ask the service to release `surface_id`, once connected.
    pub(super) fn release_from_the_surface_share_service(&self, surface_id: &str) {
        let request = serde_json::json!({
            "op": "release",
            "surface_id": surface_id,
            "runtime_id": self.runtime_id,
        });
        let _best_effort = self.surface_share_round_trip("release", &request, &[], 0);
    }
}
