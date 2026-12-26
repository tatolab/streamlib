// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The public multi-step command recorder handle over `RhiCommandRecorderInner`.

use super::*;

/// Multi-step command-buffer recorder.
///
/// The opaque handle points at a `Box<RhiCommandRecorderInner>`; `Drop`
/// does `Box::from_raw` + drop.
///
/// **Single-owner; deliberately NOT `Clone`.** Recording carries
/// mutable state (`begin()` → `record_*(&mut self)` → `submit_*(&mut
/// self)`) that doesn't survive duplication. Calling `.clone()` on the
/// public handle is a compile error, locked by the `compile_fail`
/// doctest below:
///
/// ```compile_fail
/// fn assert_clone<T: Clone>() {}
/// assert_clone::<streamlib_engine::vulkan::rhi::RhiCommandRecorder>();
/// ```
pub struct RhiCommandRecorder {
    /// Opaque handle to the host's `Box<RhiCommandRecorderInner>`.
    pub(crate) handle: *const c_void,
}

// SAFETY: handle points at a `Box<RhiCommandRecorderInner>`; Inner
// is Send+Sync (Mutex-guarded state, &mut self method dispatch
// further restricts mutation to one thread at a time).
unsafe impl Send for RhiCommandRecorder {}
unsafe impl Sync for RhiCommandRecorder {}

impl RhiCommandRecorder {
    /// Build a recorder against the device's default queue.
    pub fn new(vulkan_device: &Arc<HostVulkanDevice>, label: &str) -> Result<Self> {
        let inner = RhiCommandRecorderInner::new(vulkan_device, label)?;
        Ok(Self::from_inner(inner))
    }

    /// A recorder that submits to the compute queue; `None` on a device with
    /// no compute queue beside the graphics one.
    pub(crate) fn on_the_compute_queue(
        vulkan_device: &Arc<HostVulkanDevice>,
        label: &str,
    ) -> Option<Result<Self>> {
        RhiCommandRecorderInner::on_the_compute_queue(vulkan_device, label)
            .map(|recorder| recorder.map(Self::from_inner))
    }

    /// Internal helper: leak a `Box<RhiCommandRecorderInner>` as the
    /// opaque handle.
    pub(crate) fn from_inner(inner: RhiCommandRecorderInner) -> Self {
        let handle = Box::into_raw(Box::new(inner)) as *const c_void;
        Self { handle }
    }

    /// Engine-internal borrow of the host-owned `RhiCommandRecorderInner`.
    pub(crate) fn host_inner(&self) -> &RhiCommandRecorderInner {
        // SAFETY: `self.handle` is `Box::into_raw(Box<RhiCommandRecorderInner>)`
        // and lives as long as `self`.
        unsafe { &*(self.handle as *const RhiCommandRecorderInner) }
    }

    /// Engine-internal mutable borrow of the host-owned
    /// `RhiCommandRecorderInner`.
    pub(crate) fn host_inner_mut(&mut self) -> &mut RhiCommandRecorderInner {
        // SAFETY: `self.handle` is `Box::into_raw(Box<RhiCommandRecorderInner>)`
        // and `&mut self` guarantees no other reference exists.
        unsafe { &mut *(self.handle as *mut RhiCommandRecorderInner) }
    }

    /// Abandon an in-progress recording after a failed record. See
    /// [`RhiCommandRecorderInner::abort_recording`].
    pub fn abort_recording(&mut self) {
        self.host_inner_mut().abort_recording();
    }

    /// Begin a new recording. See [`RhiCommandRecorderInner::begin`].
    pub fn begin(&mut self) -> Result<()> {
        self.host_inner_mut().begin()
    }

    /// End the open recording to be submitted with others. See
    /// [`RhiCommandRecorderInner::end_to_submit_with_others`].
    pub(crate) fn end_to_submit_with_others(&mut self) -> Result<()> {
        self.host_inner_mut().end_to_submit_with_others()
    }

    /// Record an image layout transition. See
    /// [`RhiCommandRecorderInner::record_image_barrier`].
    pub fn record_image_barrier(
        &mut self,
        texture: &Texture,
        from_layout: VulkanLayout,
        to_layout: VulkanLayout,
        from_stage: VulkanStage,
        to_stage: VulkanStage,
        from_access: VulkanAccess,
        to_access: VulkanAccess,
    ) -> Result<()> {
        self.host_inner_mut().record_image_barrier(
            texture,
            from_layout,
            to_layout,
            from_stage,
            to_stage,
            from_access,
            to_access,
        )
    }

    /// See [`RhiCommandRecorderInner::record_image_release_to_the_external_queue_family`].
    pub fn record_image_release_to_the_external_queue_family(
        &mut self,
        texture: &Texture,
        layout: VulkanLayout,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_image_release_to_the_external_queue_family(texture, layout)
    }

    /// Buffer memory barrier covering the whole buffer.
    pub fn record_buffer_barrier(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
        from_stage: VulkanStage,
        to_stage: VulkanStage,
        from_access: VulkanAccess,
        to_access: VulkanAccess,
    ) -> Result<()> {
        self.host_inner_mut().record_buffer_barrier(
            buffer,
            from_stage,
            to_stage,
            from_access,
            to_access,
        )
    }

    /// Copy image → buffer. See [`RhiCommandRecorderInner::record_copy_image_to_buffer`].
    pub fn record_copy_image_to_buffer(
        &mut self,
        src: &Texture,
        src_layout: VulkanLayout,
        dst: &(impl VulkanBufferLike + ?Sized),
        region: ImageCopyRegion,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_copy_image_to_buffer(src, src_layout, dst, region)
    }

    /// Copy buffer → image.
    pub fn record_copy_buffer_to_image(
        &mut self,
        src: &(impl VulkanBufferLike + ?Sized),
        dst: &Texture,
        dst_layout: VulkanLayout,
        region: ImageCopyRegion,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_copy_buffer_to_image(src, dst, dst_layout, region)
    }

    /// Copy buffer → buffer.
    pub fn record_copy_buffer_to_buffer(
        &mut self,
        src: &(impl VulkanBufferLike + ?Sized),
        dst: &(impl VulkanBufferLike + ?Sized),
        byte_size: u64,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_copy_buffer_to_buffer(src, dst, byte_size)
    }

    /// Copy `byte_count` bytes from `src` at `src_offset` into `dst` at
    /// `dst_offset`.
    pub fn record_copy_buffer_range_to_buffer(
        &mut self,
        src: &(impl VulkanBufferLike + ?Sized),
        src_offset: u64,
        dst: &(impl VulkanBufferLike + ?Sized),
        dst_offset: u64,
        byte_count: u64,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_copy_buffer_range_to_buffer(src, src_offset, dst, dst_offset, byte_count)
    }

    /// Set `byte_count` bytes of `dst` from `byte_offset` to zero; both must
    /// be multiples of 4.
    pub fn record_zero_fill_of_buffer_words(
        &mut self,
        dst: &(impl VulkanBufferLike + ?Sized),
        byte_offset: u64,
        byte_count: u64,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_zero_fill_of_buffer_words(dst, byte_offset, byte_count)
    }

    /// Copy one whole image into another, same format and extent, with the
    /// layout transitions around it, answering the layout `destination`
    /// comes to rest in.
    ///
    /// Each image is barriered from the layout the caller knows it to be in;
    /// a source known to be UNDEFINED holds nothing and is refused.
    pub fn record_copy_image_to_image(
        &mut self,
        source: &Texture,
        source_known_layout: VulkanLayout,
        destination: &Texture,
        destination_known_layout: VulkanLayout,
    ) -> Result<VulkanLayout> {
        self.host_inner_mut()
            .refuse_an_image_to_image_copy_it_cannot_record(
                source,
                source_known_layout,
                destination,
            )?;
        self.record_copy_image_to_image_it_can_record(
            source,
            source_known_layout,
            destination,
            destination_known_layout,
        )
    }

    /// [`Self::record_copy_image_to_image`] of the texels as stored, between an
    /// sRGB-encoded format and its twin without the encoding too.
    #[cfg(target_os = "windows")]
    pub(crate) fn record_copy_of_an_images_stored_texels(
        &mut self,
        source: &Texture,
        source_known_layout: VulkanLayout,
        destination: &Texture,
        destination_known_layout: VulkanLayout,
    ) -> Result<VulkanLayout> {
        self.host_inner_mut()
            .refuse_a_copy_of_stored_texels_it_cannot_record(
                source,
                source_known_layout,
                destination,
            )?;
        self.record_copy_image_to_image_it_can_record(
            source,
            source_known_layout,
            destination,
            destination_known_layout,
        )
    }

    fn record_copy_image_to_image_it_can_record(
        &mut self,
        source: &Texture,
        source_known_layout: VulkanLayout,
        destination: &Texture,
        destination_known_layout: VulkanLayout,
    ) -> Result<VulkanLayout> {
        self.record_image_write_as_transfer_destination(
            destination,
            destination_known_layout,
            |recorder| {
                recorder.record_image_read_as_transfer_source(
                    source,
                    source_known_layout,
                    |recorder| {
                        recorder
                            .host_inner_mut()
                            .record_copy_image_to_image_in_transfer_layouts(source, destination)
                    },
                )?;
                Ok(())
            },
        )
    }

    /// Move `texture` from `known_layout` into `TRANSFER_SRC_OPTIMAL`, record
    /// `record_copy` reading it, and bring it back, answering the layout it
    /// comes to rest in (see [`layout_an_image_rests_in_after_a_transfer`]).
    pub fn record_image_read_as_transfer_source(
        &mut self,
        texture: &Texture,
        known_layout: VulkanLayout,
        record_copy: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<VulkanLayout> {
        let resting_layout = layout_an_image_rests_in_after_a_transfer(known_layout);
        self.record_image_barrier(
            texture,
            known_layout,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_READ,
        )?;
        record_copy(self)?;
        self.record_image_barrier(
            texture,
            VulkanLayout::TRANSFER_SRC_OPTIMAL,
            resting_layout,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::ALL_COMMANDS,
            VulkanAccess::TRANSFER_READ,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
        )?;
        Ok(resting_layout)
    }

    /// Move `texture` from `known_layout` into `TRANSFER_DST_OPTIMAL`, record
    /// `record_copy` writing it, and bring it back, answering the layout it
    /// comes to rest in (see [`layout_an_image_rests_in_after_a_transfer`]).
    pub fn record_image_write_as_transfer_destination(
        &mut self,
        texture: &Texture,
        known_layout: VulkanLayout,
        record_copy: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<VulkanLayout> {
        let resting_layout = layout_an_image_rests_in_after_a_transfer(known_layout);
        self.record_image_barrier(
            texture,
            known_layout,
            VulkanLayout::TRANSFER_DST_OPTIMAL,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_WRITE,
        )?;
        record_copy(self)?;
        self.record_image_barrier(
            texture,
            VulkanLayout::TRANSFER_DST_OPTIMAL,
            resting_layout,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::ALL_COMMANDS,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE,
        )?;
        Ok(resting_layout)
    }

    /// Fill every mip level of `texture` below level 0 from level 0 on the
    /// GPU, each a linear-filtered blit of the one before. Every level is in
    /// `layout_now` when this is recorded and leaves in `layout_at_rest`. See
    /// [`RhiCommandRecorderInner::record_mip_chain_from_its_first_level`].
    pub fn record_mip_chain_from_its_first_level(
        &mut self,
        texture: &Texture,
        layout_now: VulkanLayout,
        layout_at_rest: VulkanLayout,
    ) -> Result<()> {
        self.host_inner_mut().record_mip_chain_from_its_first_level(
            texture,
            layout_now,
            layout_at_rest,
        )
    }

    /// Make every earlier submission's writes to `buffer` visible to a
    /// transfer read of it — submission order alone does not.
    pub fn record_buffer_barrier_before_a_transfer_read(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.record_buffer_barrier(
            buffer,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_READ,
        )
    }

    /// Make a transfer write into `buffer` visible to the host, which reads
    /// it through its mapping after waiting for the submission.
    pub fn record_buffer_barrier_before_a_host_read(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.record_buffer_barrier(
            buffer,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::HOST,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::HOST_READ,
        )
    }

    /// Order a transfer write into `buffer` after every command submitted
    /// before it on the queue, a submission still held back behind a wait
    /// included: an earlier read of `buffer` reads what it held before the
    /// write, and an earlier write lands under it.
    pub fn record_buffer_barrier_before_a_transfer_write_over_earlier_commands(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.record_buffer_barrier(
            buffer,
            VulkanStage::ALL_COMMANDS,
            VulkanStage::ALL_TRANSFER,
            VulkanAccess::MEMORY_WRITE,
            VulkanAccess::TRANSFER_WRITE,
        )
    }

    /// Make a transfer write into `buffer` visible to whoever reads next,
    /// on the GPU or, through a coherent mapping after the host wait, the CPU.
    pub fn record_buffer_barrier_publishing_a_transfer_write(
        &mut self,
        buffer: &(impl VulkanBufferLike + ?Sized),
    ) -> Result<()> {
        self.record_buffer_barrier(
            buffer,
            VulkanStage::ALL_TRANSFER,
            VulkanStage::ALL_COMMANDS | VulkanStage::HOST,
            VulkanAccess::TRANSFER_WRITE,
            VulkanAccess::MEMORY_READ | VulkanAccess::MEMORY_WRITE | VulkanAccess::HOST_READ,
        )
    }

    /// Compute dispatch.
    pub fn record_dispatch(
        &mut self,
        kernel: &VulkanComputeKernel,
        group_x: u32,
        group_y: u32,
        group_z: u32,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_dispatch(kernel, group_x, group_y, group_z)
    }

    /// Record one staged dispatch through the kernel's batch descriptor set
    /// `batch_descriptor_set`. See [`VulkanComputeKernel::begin_dispatch`].
    pub(crate) fn record_staged_dispatch(
        &mut self,
        dispatch: crate::vulkan::rhi::ComputeKernelDispatch<'_>,
        batch_descriptor_set: usize,
        group_x: u32,
        group_y: u32,
        group_z: u32,
    ) -> Result<()> {
        self.host_inner_mut().record_staged_dispatch(
            dispatch,
            batch_descriptor_set,
            group_x,
            group_y,
            group_z,
        )
    }

    /// Check one offscreen pass of the draw `draw_bindings` stages, through
    /// slot `slot` of its kernel's descriptor ring, its uniform buffers filled
    /// for that slot, for [`Self::record_a_rendering_scope`] to record. A
    /// refused pass records nothing.
    pub(crate) fn check_an_offscreen_graphics_pass<'draw>(
        &mut self,
        draw_bindings: &'draw crate::vulkan::rhi::StagedGraphicsDrawBindings,
        slot: u32,
        color_targets: &[crate::vulkan::rhi::OffscreenColorTarget<'_>],
        depth_target: Option<crate::vulkan::rhi::OffscreenDepthTarget<'_>>,
        extent: (u32, u32),
        draw: crate::vulkan::rhi::OffscreenDraw,
    ) -> Result<OffscreenPassOfARecording<'draw>> {
        self.host_inner_mut().check_an_offscreen_graphics_pass(
            draw_bindings,
            slot,
            color_targets,
            depth_target,
            extent,
            draw,
        )
    }

    /// Record `passes` in one rendering scope behind `barriers`. See
    /// [`RhiCommandRecorderInner::record_a_rendering_scope`].
    pub(crate) fn record_a_rendering_scope(
        &mut self,
        passes: &[OffscreenPassOfARecording<'_>],
        stores: &[crate::vulkan::rhi::AttachmentStore],
        barriers: &crate::vulkan::rhi::BarrierBatch,
    ) -> Result<()> {
        self.host_inner_mut()
            .record_a_rendering_scope(passes, stores, barriers)
    }

    /// Submit signaling a timeline semaphore.
    pub fn submit_signaling_timeline(
        &mut self,
        timeline: &HostVulkanTimelineSemaphore,
        signal_value: u64,
    ) -> Result<()> {
        self.host_inner_mut()
            .submit_signaling_timeline(timeline, signal_value)
    }

    /// Submit without semaphore signaling.
    pub fn submit(&mut self) -> Result<()> {
        self.host_inner_mut().submit()
    }

    /// Submit and block until the GPU completes.
    pub fn submit_and_wait(&mut self) -> Result<()> {
        self.host_inner_mut().submit_and_wait()
    }

    /// Block until the most recent submission drains. No-op when nothing is in
    /// flight. Pairs with [`Self::submit`] for a caller that must do something
    /// between handing the queue its work and waiting on it.
    pub fn wait_for_completion(&mut self) -> Result<()> {
        self.host_inner_mut().wait_for_completion()
    }

    /// Write a timestamp at the start and end of every later recording, with
    /// room for `marks` marks between them at least. See
    /// [`RhiCommandRecorderInner::time_each_recording_on_the_gpu`].
    pub fn time_each_recording_on_the_gpu(&mut self, marks: u32) -> Result<bool> {
        self.host_inner_mut().time_each_recording_on_the_gpu(marks)
    }

    /// How long the GPU spent on the latest submission, once it has completed.
    /// See [`RhiCommandRecorderInner::gpu_time_of_the_latest_submission`].
    pub fn gpu_time_of_the_latest_submission(&mut self) -> Option<std::time::Duration> {
        self.host_inner_mut().gpu_time_of_the_latest_submission()
    }

    /// Write a timestamp once every command recorded so far has finished. See
    /// [`RhiCommandRecorderInner::record_a_gpu_timestamp_mark`].
    pub fn record_a_gpu_timestamp_mark(&mut self) {
        self.host_inner_mut().record_a_gpu_timestamp_mark();
    }

    /// How long the GPU spent between the latest submission's marks, once it
    /// has completed. See
    /// [`RhiCommandRecorderInner::gpu_times_between_the_latest_submissions_marks`].
    pub fn gpu_times_between_the_latest_submissions_marks(
        &mut self,
    ) -> Option<Vec<std::time::Duration>> {
        self.host_inner_mut()
            .gpu_times_between_the_latest_submissions_marks()
    }

    /// The queue submission the latest accepted submit made.
    pub(crate) fn latest_submission(&mut self) -> HostVulkanQueueSubmissionsSnapshot {
        self.host_inner_mut().latest_submission
    }
}

impl Drop for RhiCommandRecorder {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: matched with `Box::into_raw` in `from_inner`.
            unsafe {
                drop(Box::from_raw(self.handle as *mut RhiCommandRecorderInner));
            }
        }
    }
}

impl std::fmt::Debug for RhiCommandRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RhiCommandRecorder").finish()
    }
}
