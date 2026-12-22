// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::SurfaceCompletionTimeline;
use crate::core::rhi::split_pool_slot_and_frame_generation;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::vulkan::rhi::OneShotSubmissionInFlight;

impl GpuContext {
    /// Register a texture in the same-process texture cache.
    ///
    /// On Linux the texture is registered with `VulkanLayout::UNDEFINED`
    /// as its initial layout — callers that know the texture's actual
    /// post-allocation layout (e.g. camera ring textures left in
    /// `SHADER_READ_ONLY_OPTIMAL` after compute) should use
    /// [`Self::register_texture_left_as`] instead so consumers
    /// reaching the texture via [`Self::resolve_texture_registration_by_surface_id`]
    /// can issue correct layout transitions.
    pub fn register_texture(&self, id: &str, texture: Texture) {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let registration = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let registration = TextureRegistration::new(texture);
        self.cache_the_registration(id, registration);
    }

    /// Register a texture with the layout and the access its last writer left
    /// it in, which the first pass reading it waits on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn register_texture_left_as(
        &self,
        id: &str,
        texture: Texture,
        access_left: TextureAccessLeft,
    ) {
        let registration = TextureRegistration::new(texture, access_left);
        self.cache_the_registration(id, registration);
    }

    /// Register a texture another process imports together with its
    /// `produce_done` timeline, where it crosses with one, which every batch
    /// writing the texture then signals as part of its submission, so a reader
    /// there waits on the GPU rather than on this process. Its layout starts
    /// `UNDEFINED`.
    #[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
    pub(crate) fn register_texture_with_completion_timeline(
        &self,
        id: &str,
        texture: Texture,
        produce_done: Option<Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>>,
    ) {
        self.register_texture_whose_writes_signal(
            id,
            texture,
            produce_done
                .map(|produce_done| Arc::new(SurfaceCompletionTimeline::over(produce_done))),
        );
    }

    /// Register a texture another process imports, its layout `UNDEFINED`,
    /// together with the completion timeline every batch writing it signals,
    /// which the caller reads too.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn register_texture_whose_writes_signal(
        &self,
        id: &str,
        texture: Texture,
        completion_timeline: Option<Arc<SurfaceCompletionTimeline>>,
    ) {
        let registration = TextureRegistration::with_completion_timeline(
            texture,
            TextureAccessLeft::never_written(),
            completion_timeline,
        );
        self.cache_the_registration(id, registration);
    }

    /// Register a texture allocated to stay in this process, which no other
    /// process imports, so a batch writing it waits on nothing for a reader
    /// elsewhere. Its layout starts `UNDEFINED`.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn register_texture_staying_in_the_allocating_process(
        &self,
        id: &str,
        texture: Texture,
    ) {
        let registration = TextureRegistration::of_a_texture_staying_in_the_allocating_process(
            texture,
            TextureAccessLeft::never_written(),
        );
        self.cache_the_registration(id, registration);
    }

    /// Hold `registration` in the same-process texture cache, keyed by the
    /// pool slot `id` names, so a producer re-registering per published frame
    /// replaces one entry instead of growing one per frame; the published
    /// id's generation is checked at resolve time instead.
    fn cache_the_registration(&self, id: &str, registration: TextureRegistration) {
        self.texture_cache
            .lock()
            .insert(pool_slot_key_of_surface_id(id).to_string(), registration);
    }

    /// Remove a `surface_id` from the same-process texture cache.
    ///
    /// Idempotent — missing entries are a no-op. Producers that
    /// pre-register textures with a known lifetime (e.g.
    /// [`TextureRing`](crate::core::context::TextureRing)) call this on
    /// teardown so the cache doesn't outlive the underlying texture.
    pub fn unregister_texture(&self, id: &str) {
        // The guard is scoped, not held across the eviction below: that call
        // takes the staging map and then the surface-share socket, so holding
        // this one through it would couple three locks into an order nothing
        // else needs. The two removals were never atomic together anyway.
        self.texture_cache
            .lock()
            .remove(pool_slot_key_of_surface_id(id));
        #[cfg(target_os = "linux")]
        self.evict_surface_export_stagings(id);
    }

    /// Register a buffer a helper names by surface id — a tensor storage
    /// buffer or a geometry buffer — under `id` in the parent-wide map, as
    /// one holding no tensor layout.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn register_buffer_in_the_parent_wide_map(
        &self,
        id: &str,
        buffer: crate::core::rhi::Buffer,
    ) {
        self.insert_into_the_parent_wide_map(id, buffer, None);
    }

    /// Register a tensor storage buffer of `tensor_layout` a helper names by
    /// surface id under `id` in the parent-wide map.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn register_tensor_buffer_in_the_parent_wide_map(
        &self,
        id: &str,
        buffer: crate::core::rhi::Buffer,
        tensor_layout: crate::core::rhi::TensorStorageBufferLayout,
    ) {
        self.insert_into_the_parent_wide_map(id, buffer, Some(tensor_layout));
    }

    /// Insert `buffer` under `id` in the parent-wide map, with the tensor
    /// layout of a tensor storage buffer.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn insert_into_the_parent_wide_map(
        &self,
        id: &str,
        buffer: crate::core::rhi::Buffer,
        tensor_layout: Option<crate::core::rhi::TensorStorageBufferLayout>,
    ) {
        self.buffer_registrations.lock().insert(
            pool_slot_key_of_surface_id(id).to_string(),
            BufferInTheParentWideMap {
                buffer,
                tensor_layout,
            },
        );
    }

    /// Whether the parent-wide map holds under `surface_id` a tensor storage
    /// buffer of `tensor_layout`, compared where the map holds it.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn the_buffer_in_the_parent_wide_map_has_the_layout(
        &self,
        surface_id: &str,
        tensor_layout: &crate::core::rhi::TensorStorageBufferLayout,
    ) -> bool {
        self.buffer_registrations
            .lock()
            .get(pool_slot_key_of_surface_id(surface_id))
            .is_some_and(|registered| registered.tensor_layout.as_ref() == Some(tensor_layout))
    }

    /// Remove `id` from the parent-wide buffer map, and tear down the export
    /// stagings a CPU read of it made, which nothing can refill once the
    /// buffer no longer resolves. Idempotent.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn unregister_buffer_from_the_parent_wide_map(&self, id: &str) {
        // Scoped, as in `unregister_texture`, so the eviction below does not
        // take the staging map and the surface-share socket under this lock.
        self.buffer_registrations
            .lock()
            .remove(pool_slot_key_of_surface_id(id));
        #[cfg(target_os = "linux")]
        self.evict_surface_export_stagings(id);
    }

    /// The buffer the parent-wide map holds under
    /// `surface_id`, refusing a published frame id whose slot has been
    /// recycled since.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn resolve_buffer_from_the_parent_wide_map_by_surface_id(
        &self,
        surface_id: &str,
    ) -> Result<crate::core::rhi::Buffer> {
        self.refuse_a_retired_frame_id(surface_id)?;
        self.buffer_of_the_slot_in_the_parent_wide_map(surface_id)
            .ok_or_else(|| {
                Error::NotFound(format!(
                    "no buffer is registered under surface id {surface_id:?}"
                ))
            })
    }

    /// The buffer the parent-wide map holds under the pool slot `surface_id`
    /// names, whatever generation it names; a claim shares it before the
    /// generation is checked.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn buffer_of_the_slot_in_the_parent_wide_map(
        &self,
        surface_id: &str,
    ) -> Option<crate::core::rhi::Buffer> {
        self.buffer_registrations
            .lock()
            .get(pool_slot_key_of_surface_id(surface_id))
            .map(|registered| registered.buffer.clone())
    }

    /// Whether another process still holds `surface_id`: a check-out of its
    /// slot, or, for a frame of a pool sharing a claim table, a claim on the
    /// frame's row while the row still publishes that frame, as a helper holds
    /// a frame of its own node output pool. `None` where this process keeps
    /// no record of either, and `Some(true)` where its check-outs cannot be
    /// read.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn whether_another_process_holds_the_surface(
        &self,
        surface_id: &str,
    ) -> Option<bool> {
        let check_out_leases = SurfaceStore::check_out_lease_registry_of_the_engines_own(
            &self.engines_own_surface_store,
        )?;
        let checked_out = check_out_leases
            .outstanding_check_out_count(surface_id)
            .map_or(true, |outstanding| outstanding > 0);
        let claimed = || {
            let Some((pool_slot_key, generation)) =
                split_pool_slot_and_frame_generation(surface_id)
            else {
                return false;
            };
            check_out_leases
                .gpu_pool_claim_tables()
                .table_and_row_index_of_the_slot(pool_slot_key)
                .is_some_and(|(table, row_index)| {
                    table.whether_a_claim_holds_the_frame(row_index, generation)
                })
        };
        Some(checked_out || claimed())
    }

    /// Acquire this process's registered texture for `surface_id` back from
    /// the external queue family when a helper that held its slot checked out
    /// released it there — a module drawing on its own device into this
    /// process's output pool — so every same-process reader sees the layout
    /// the helper left it in. A no-op when no such release is outstanding.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn acquire_the_registered_texture_a_check_out_holder_released(
        &self,
        surface_id: &str,
    ) -> Result<()> {
        let Some(check_out_leases) = SurfaceStore::check_out_lease_registry_of_the_engines_own(
            &self.engines_own_surface_store,
        ) else {
            return Ok(());
        };
        let registration = {
            let texture_cache = self.texture_cache.lock();
            let Some(registration) = texture_cache.get(pool_slot_key_of_surface_id(surface_id))
            else {
                return Ok(());
            };
            registration.clone()
        };
        // A resolver finding no release waits for any acquire back of the slot
        // that took it, so it never reads the layout from before the release
        // while that acquire has yet to publish the one the helper left.
        let Some((layout_the_helper_released_in, _acquire_back_running)) = self
            .textures_acquired_back_in_flight
            .take_a_release_once_no_acquire_back_of_the_slot_runs(
                pool_slot_key_of_surface_id(surface_id),
                || check_out_leases.take_image_layout_a_check_out_holder_released_in(surface_id),
            )?
        else {
            return Ok(());
        };
        let layout_the_helper_released_in = VulkanLayout(layout_the_helper_released_in);
        if layout_the_helper_released_in == VulkanLayout::UNDEFINED {
            return Ok(());
        }
        // The acquire rewrites the image's layout, so it signals the texture's
        // completion timeline in its own submission, as any write of it does,
        // and publishes the layout before its value; answered once it has
        // completed.
        let Some(image) = registration.texture().vulkan_inner().image() else {
            registration.note_the_access_left(TextureAccessLeft::visible_to_every_later_command(
                layout_the_helper_released_in,
            ));
            return Ok(());
        };
        let submitted = self.submit_a_write_of_registered_textures(
            &[&registration],
            &[],
            |wait_and_signals| {
                self.device.inner.submit_an_acquire_from_foreign(
                    image,
                    layout_the_helper_released_in.as_vk(),
                    wait_and_signals.wait,
                    wait_and_signals.signals,
                )
            },
            |_| {
                registration.note_the_access_left(
                    TextureAccessLeft::visible_to_every_later_command(
                        layout_the_helper_released_in,
                    ),
                )
            },
        );
        // An acquire back refused before it was submitted published no layout,
        // so the release goes back before the slot stops being marked as
        // acquired back: a resolver waiting on it, or any after it, takes the
        // release again rather than reading the layout from before it.
        let (acquire_in_flight, _completions) = match submitted {
            Ok(submitted) => submitted,
            Err(refused) => {
                if let Err(put_back_refused) = check_out_leases
                    .put_back_an_image_layout_a_check_out_holder_released_in(
                        surface_id,
                        layout_the_helper_released_in.0,
                    )
                {
                    tracing::warn!(
                        surface_id,
                        %put_back_refused,
                        "the release of a texture whose acquire back was refused could not be \
                         put back, so the texture keeps the layout from before the release"
                    );
                }
                return Err(refused);
            }
        };
        acquire_in_flight.map_or(Ok(()), OneShotSubmissionInFlight::wait_for_completion)
    }

    /// The texture a producer registered of its own under `surface_id`
    /// in this process, if any.
    ///
    /// Deliberately not [`Self::resolve_texture_registration_by_surface_id`]:
    /// that call's Path 3 synthesizes a texture *from* the pooled
    /// backing, so a surface with no producer texture at all would still
    /// answer yes. Only a real registration distinguishes a frame its
    /// producer still owns from one whose only backing is its pool
    /// member. Same-process only — a producer that registered a texture
    /// with the surface-share service alone is invisible here, which no
    /// producer in this tree is: cross-process registrations mint their
    /// own handle id rather than a pool id.
    pub(crate) fn producer_registered_texture_for_surface_id(
        &self,
        surface_id: &str,
    ) -> Option<TextureRegistration> {
        self.texture_cache
            .lock()
            .get(pool_slot_key_of_surface_id(surface_id))
            .cloned()
    }

    /// Order a raw-handle export of the texture registered under
    /// `surface_id` after its writes: every batch writing it from now on is
    /// waited on before it is answered, and this answers once every write
    /// submitted to it so far has completed, as
    /// [`Self::wait_for_every_write_submitted_to_the_surface`] waits. A
    /// texture with no completion timeline is already waited on at each write.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn order_a_raw_handle_export_after_every_write(
        &self,
        surface_id: &str,
    ) -> Result<()> {
        if let Some(completion_timeline) = self
            .producer_registered_texture_for_surface_id(surface_id)
            .and_then(|registration| registration.completion_timeline().cloned())
        {
            completion_timeline.note_it_was_exported_as_a_raw_handle();
        }
        self.wait_for_every_write_submitted_to_the_surface(surface_id)
            .map(drop)
    }

    /// Block, at most
    /// [`LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION`](super::batch_descriptor_sets::LONGEST_A_WAIT_ON_A_BATCHS_SUBMISSION),
    /// until every write of the texture registered under `surface_id`
    /// submitted so far has completed, for a reader handed the texture with
    /// no value of its own to wait for; refused by name past it. A write of it
    /// reserved is submitted now and waited for too. Answers the
    /// layout the texture was left in by the latest write waited for, read in
    /// the same moment as its value, or `None` where no write was waited for:
    /// a surface with no completion timeline, none registered here, or none
    /// written yet. A tensor storage buffer registered in the parent-wide map
    /// with a completion timeline is waited for the same way, for every batch
    /// binding it submitted so far, and answers no layout.
    ///
    /// Refused when the texture or tensor registered under `surface_id` is
    /// removed or replaced while the wait runs: what was waited for is not
    /// what a reader would be handed.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn wait_for_every_write_submitted_to_the_surface(
        &self,
        surface_id: &str,
    ) -> Result<Option<VulkanLayout>> {
        let Some(registration) = self.producer_registered_texture_for_surface_id(surface_id) else {
            self.wait_for_every_batch_submitted_binding_the_tensor(surface_id)?;
            return Ok(None);
        };
        let Some(completion_timeline) = registration.completion_timeline() else {
            return Ok(None);
        };
        let waiting_since = std::time::Instant::now();
        let longest_wait = self.longest_a_wait_on_a_batchs_submission();
        completion_timeline.have_the_reserved_writes_submitted_within(longest_wait)?;
        let (Some(value), layout_the_write_left) =
            completion_timeline.latest_submitted_write_and(|| registration.current_layout())
        else {
            return Ok(None);
        };
        completion_timeline.wait_for_the_write_signaling_at_most(
            value,
            longest_wait.saturating_sub(waiting_since.elapsed()),
        )?;
        let registered_now = self.producer_registered_texture_for_surface_id(surface_id);
        refuse_unless_the_surface_still_carries(
            completion_timeline,
            registered_now
                .as_ref()
                .and_then(|registered_now| registered_now.completion_timeline()),
            || {
                format!(
                    "the texture registered under surface id {surface_id:?} was removed or \
                     replaced while a reader waited for its writes"
                )
            },
        )?;
        Ok(Some(layout_the_write_left))
    }

    /// Block, as [`Self::wait_for_every_write_submitted_to_the_surface`]
    /// blocks, until every batch binding the tensor storage buffer the
    /// parent-wide map holds under `surface_id` submitted so far has
    /// completed; at once for a buffer carrying no completion timeline, none
    /// registered, or one no batch bound yet.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn wait_for_every_batch_submitted_binding_the_tensor(&self, surface_id: &str) -> Result<()> {
        let Some(tensor) = self.buffer_of_the_slot_in_the_parent_wide_map(surface_id) else {
            return Ok(());
        };
        let Some(completion_timeline) = tensor.completion_timeline() else {
            return Ok(());
        };
        let waiting_since = std::time::Instant::now();
        let longest_wait = self.longest_a_wait_on_a_batchs_submission();
        completion_timeline.have_the_reserved_writes_submitted_within(longest_wait)?;
        completion_timeline.wait_for_every_submitted_write_at_most(
            longest_wait.saturating_sub(waiting_since.elapsed()),
        )?;
        let registered_now = self.buffer_of_the_slot_in_the_parent_wide_map(surface_id);
        refuse_unless_the_surface_still_carries(
            completion_timeline,
            registered_now
                .as_ref()
                .and_then(|registered_now| registered_now.completion_timeline()),
            || {
                format!(
                    "the tensor registered under surface id {surface_id:?} was removed or \
                     replaced while a reader waited for the batches binding it"
                )
            },
        )
    }

    /// The pooled allocation this process holds for `surface_id`, if any
    /// — the pool's own cache, with no surface-share round trip.
    ///
    /// For a published frame id this answers only while the frame is
    /// current: the pool owns the entry and evicts it on recycle. Ids with
    /// no generation ([`Self::get_pixel_buffer`] caches their successful
    /// cross-process lookups here) answer from the second resolution on.
    pub(crate) fn pooled_backing_held_in_this_process(
        &self,
        surface_id: &str,
    ) -> Option<PixelBuffer> {
        self.pixel_buffer_pool_manager.get_from_cache(surface_id)
    }

    /// Note what a submission left the texture registered for `surface_id`
    /// in. No-op if the surface_id isn't in the cache.
    /// Used by producers after a layout transition (e.g.
    /// [`TextureRing`](crate::core::context::TextureRing)'s per-frame
    /// copy ends in `SHADER_READ_ONLY_OPTIMAL`).
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn note_the_access_left_on_a_registered_texture(
        &self,
        id: &str,
        access_left: TextureAccessLeft,
    ) {
        if let Some(reg) = self
            .texture_cache
            .lock()
            .get(pool_slot_key_of_surface_id(id))
        {
            reg.note_the_access_left(access_left);
        }
    }

    /// Resolve a VideoFrame's full registration record (texture + layout).
    ///
    /// Same lookup path as [`Self::resolve_texture_by_surface_id`] but
    /// returns the registration so consumers can read `current_layout`
    /// for barrier-source correctness.
    ///
    /// Path 2 (cross-process DMA-BUF VkImage import) reads the
    /// producer's last-published `VkImageLayout` from the surface-share
    /// IPC (#633). The consumer feeds this into the source layout of
    /// its first QFOT acquire barrier. Surfaces registered without a
    /// declared layout default to `UNDEFINED` (back-compat —
    /// content-discard permitted on the consumer's first transition).
    ///
    /// Path 3 (pixel buffer fallback) declares whatever
    /// terminal layout the upload reports leaving the host-owned
    /// texture in — `SHADER_READ_ONLY_OPTIMAL` for the sampled-capable
    /// texture that path allocates.
    pub fn resolve_texture_registration_by_surface_id(
        &self,
        surface_id: &str,
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            allow(unused_variables, reason = "only the Linux and macOS builds read it")
        )]
        texture_layout: Option<i32>,
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            allow(unused_variables, reason = "only the Linux and macOS builds read it")
        )]
        width: u32,
        #[cfg_attr(
            not(any(target_os = "linux", target_os = "macos")),
            allow(unused_variables, reason = "only the Linux and macOS builds read it")
        )]
        height: u32,
    ) -> Result<TextureRegistration> {
        // A retired published frame id resolves to an error, not to the
        // slot's current pixels — every path below serves per-slot backings,
        // so the frame-vs-slot distinction lives here.
        self.refuse_a_retired_frame_id(surface_id)?;

        // Path 1: same-process texture cache (fastest).
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        self.acquire_the_registered_texture_a_check_out_holder_released(surface_id)?;
        if let Some(reg) = self
            .texture_cache
            .lock()
            .get(pool_slot_key_of_surface_id(surface_id))
        {
            return Ok(reg.clone());
        }

        // Path 2: cross-process VkImage import via the surface-share service —
        // a DMA-BUF on Linux, an IOSurface on macOS.
        // Synthesized registration is not cached — Path 2 reimports per-call by
        // design, and caching would defeat that.
        //
        // QFOT acquire step (#633): the consumer-side VkImage was just
        // created with `initialLayout = UNDEFINED`. The producer's
        // post-release `VkImageLayout` is sourced from (priority order):
        //   1. `VideoFrame.texture_layout` — per-frame override for
        //      producers that vary layout per frame.
        //   2. The surface-share IPC's per-surface `current_image_layout`
        //      — published at registration via `register_texture` and
        //      refreshed via `update_image_layout` after each producer
        //      release.
        // When the resolved layout is non-UNDEFINED, run a one-shot
        // QFOT acquire on the host queue. `acquire_from_foreign` uses
        // `VK_QUEUE_FAMILY_EXTERNAL` (core Vulkan 1.1, always
        // available) for the src family, and chains
        // `VkExternalMemoryAcquireUnmodifiedEXT` so producer-side
        // content survives the transfer when the optional
        // `VK_EXT_external_memory_acquire_unmodified` extension is
        // enabled. When that extension is missing (NVIDIA Linux
        // today and per the current driver roadmap), the helper falls
        // back to a bridging UNDEFINED → resolved_layout transition
        // (content-discard permitted by spec but preserved in
        // practice on every modern Linux Vulkan driver). Either way
        // the consumer-side tracker ends up at the resolved layout so
        // subsequent consumer barriers (`oldLayout = resolved →
        // target`) are validation-clean per
        // VUID-VkImageMemoryBarrier-oldLayout-01197.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let surface_store = self.surface_store.lock();
            if let Some(store) = surface_store.as_ref()
                && let Ok((texture, ipc_layout)) = store.lookup_texture(surface_id)
            {
                let resolved_layout = texture_layout.map(VulkanLayout).unwrap_or(ipc_layout);
                if resolved_layout != VulkanLayout::UNDEFINED
                    && let Some(image) = texture.vulkan_inner().image()
                {
                    self.device
                        .inner
                        .acquire_from_foreign(image, resolved_layout.as_vk())?;
                }
                return Ok(TextureRegistration::new(
                    texture,
                    TextureAccessLeft::visible_to_every_later_command(resolved_layout),
                ));
            }
        }

        // Path 3: pixel buffer fallback — refresh a private host-owned
        // texture from the latest buffer contents. The cache is separate
        // from `texture_cache` because a pool slot serves a new frame every
        // cycle and a cache hit on stale contents would silently render the
        // previous one.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            // Same-process pool first: a producer that published only a
            // pixel buffer (no texture registration) resolves through the
            // pool's local cache without any socket round-trip — the
            // cross-process store can't serve OPAQUE_FD-backed buffers to a
            // host-side consumer at all.
            let buffer = self.pixel_buffer_pool_manager.get_from_cache(surface_id);
            #[cfg(target_os = "linux")]
            let buffer = buffer.or_else(|| {
                let surface_store = self.surface_store.lock();
                surface_store
                    .as_ref()
                    .and_then(|store| store.lookup_buffer(surface_id).ok())
            });
            if let Some(buffer) = buffer {
                return self.refresh_pixel_buffer_texture(surface_id, &buffer, width, height);
            }
        }

        Err(Error::GpuError(format!(
            "No texture or pixel buffer found for surface_id '{}'",
            surface_id
        )))
    }

    /// Resolve a VideoFrame's texture — unified entry point for consumers
    /// that don't need layout metadata.
    ///
    /// Thin projection over [`Self::resolve_texture_registration_by_surface_id`].
    /// Layout-aware consumers (display, future encoders) should call
    /// `resolve_texture_registration_by_surface_id` directly so they can issue
    /// correct barriers.
    pub fn resolve_texture_by_surface_id(
        &self,
        surface_id: &str,
        texture_layout: Option<i32>,
        width: u32,
        height: u32,
    ) -> Result<Texture> {
        Ok(self
            .resolve_texture_registration_by_surface_id(surface_id, texture_layout, width, height)?
            .texture()
            .clone())
    }
}

/// Refuse, naming what `what_changed` says, unless `registered_now`, the
/// completion timeline the surface carries once a wait on `waited_on` ended,
/// is the one waited on: what was waited for is otherwise not what a reader
/// would be handed.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn refuse_unless_the_surface_still_carries(
    waited_on: &Arc<SurfaceCompletionTimeline>,
    registered_now: Option<&Arc<SurfaceCompletionTimeline>>,
    what_changed: impl FnOnce() -> String,
) -> Result<()> {
    if registered_now.is_some_and(|registered_now| Arc::ptr_eq(registered_now, waited_on)) {
        Ok(())
    } else {
        Err(Error::NotFound(what_changed()))
    }
}
