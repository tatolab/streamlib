// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use std::collections::HashSet;

use crate::core::context::surfaces_and_their_stores::surface_to_surface_copy::ResolvedSurfaceCopy;
use crate::core::context::texture_pools_and_rings::texture_registration::TextureLayoutSettledByThisCopy;
use crate::vulkan::rhi::MOST_GPU_TIMESTAMP_MARKS;

/// One draw inside a batched recording, every surface it names already
/// resolved to a registration or a buffer.
///
/// Resolved before the recording opens, for the reason a batched compute
/// dispatch is: a caller's mistake refused while a command buffer is open
/// costs an abort, and half a frame is not what the caller asked for.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedGraphicsKernelDraw {
    /// The kernel to bind and draw. A kernel appears in one batch at most once
    /// per slot of its descriptor ring — see
    /// [`GpuContext::draw_graphics_kernel_batch`].
    pub kernel: Arc<crate::vulkan::rhi::VulkanGraphicsKernel>,
    /// The slot of the kernel's descriptor ring this draw records through.
    pub frame_index: u32,
    /// Every surface-bound binding the kernel declares. Bindings do not
    /// persist on a kernel, so this is complete for each draw.
    pub bindings: Vec<BatchedGraphicsKernelDrawBinding>,
    /// One per vertex input binding the kernel declares.
    pub vertex_buffers: Vec<BatchedGraphicsKernelDrawVertexBuffer>,
    /// Present exactly when `draw` is indexed.
    pub index_buffer: Option<BatchedGraphicsKernelDrawIndexBuffer>,
    /// Push-constant payload for this draw alone, recorded into the command
    /// buffer, so consecutive draws keep their own.
    pub push_constants: Vec<u8>,
    /// The bytes of each uniform buffer the kernel declares, by binding.
    pub uniform_buffers: Vec<BatchedGraphicsKernelDrawUniformBuffer>,
    /// The color attachments, one per color format the kernel's pipeline
    /// declares, in its order. A cleared one starts from transparent black.
    pub color_targets: Vec<BatchedGraphicsKernelDrawTarget>,
    /// The depth attachment, present exactly when the kernel's pipeline
    /// declares one. A cleared one starts at `clear_depth`.
    pub depth_target: Option<BatchedGraphicsKernelDrawTarget>,
    /// The depth every pixel of a cleared `depth_target` starts the pass at.
    pub clear_depth: f32,
    /// The render area, from the attachments' origin.
    pub extent: (u32, u32),
    /// The draw call itself.
    pub draw: crate::vulkan::rhi::OffscreenDraw,
}

/// One attachment of a [`BatchedGraphicsKernelDraw`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedGraphicsKernelDrawTarget {
    pub registration: TextureRegistration,
    /// The mip level drawn into; a depth target has one, level 0.
    pub mip_level: u32,
    /// The array layer drawn into: 0 for a flat texture, or a cube's face.
    pub array_layer: u32,
    /// `true` draws over the pixels the target holds when its pass starts,
    /// whatever an earlier draw of the batch or an earlier batch left there;
    /// `false` clears it first, discarding them.
    pub keeps_what_it_holds: bool,
}

/// One resolved surface-bound binding of a [`BatchedGraphicsKernelDraw`].
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedGraphicsKernelDrawBinding {
    /// Descriptor binding number the kernel declares this resource at.
    pub binding: u32,
    /// The element of an array binding this resource fills; 0 for a binding
    /// of one resource.
    pub element: u32,
    /// The surface bound there, as the kind the shader declares it.
    pub surface_bound_resource: SurfaceBoundKernelBindingResource,
}

/// The bytes one uniform buffer of a [`BatchedGraphicsKernelDraw`] is filled
/// with, at least the bytes its shaders lay it out over.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedGraphicsKernelDrawUniformBuffer {
    /// Descriptor binding number the kernel declares the uniform buffer at.
    pub binding: u32,
    pub bytes: Vec<u8>,
}

/// One vertex buffer a [`BatchedGraphicsKernelDraw`] binds.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedGraphicsKernelDrawVertexBuffer {
    /// The kernel's vertex input binding it fills.
    pub binding: u32,
    pub buffer: crate::core::rhi::Buffer,
    /// The byte offset vertex 0 starts at.
    pub offset: u64,
}

/// The index buffer an indexed [`BatchedGraphicsKernelDraw`] reads.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub struct BatchedGraphicsKernelDrawIndexBuffer {
    pub buffer: crate::core::rhi::Buffer,
    /// The byte offset index 0 starts at.
    pub offset: u64,
    pub index_type: crate::core::rhi::IndexType,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl BatchedGraphicsKernelDrawTarget {
    /// What this attachment holds when its pass starts: `clear_value`, or for
    /// a kept one its pixels, entered from the layout the recording has left
    /// its image in so far — read as a reader reads it, so a macOS surface a
    /// CPU lock filled keeps what it holds.
    ///
    /// A kept target still UNDEFINED there holds nothing any write left, so
    /// it is cleared rather than drawn over undefined pixels. A target with a
    /// mip chain or a cube's faces clears only the level of the face drawn: a
    /// whole clear enters from UNDEFINED, which would discard every level of
    /// every face.
    fn start<V>(
        &self,
        layout_during_recording: &mut HashMap<vulkanalia::vk::Image, VulkanLayout>,
        clear_value: V,
    ) -> crate::vulkan::rhi::OffscreenAttachmentStart<V> {
        use crate::vulkan::rhi::OffscreenAttachmentStart;
        // A chain or a cube is never an IOSurface, so the reader's view of an
        // UNDEFINED macOS surface as GENERAL would name a layout its image is
        // not in.
        let texture = self.registration.texture();
        let has_images_the_draw_leaves_alone =
            texture.mip_level_count() > 1 || !texture.shape().is_flat();
        let layout_at_the_start = || {
            if has_images_the_draw_leaves_alone {
                self.registration.current_layout()
            } else {
                self.registration.layout_a_reader_barriers_from()
            }
        };
        let layout_now = match self.registration.texture().vulkan_inner().image() {
            Some(image) => *layout_during_recording
                .entry(image)
                .or_insert_with(layout_at_the_start),
            None => layout_at_the_start(),
        };
        if !self.keeps_what_it_holds || layout_now == VulkanLayout::UNDEFINED {
            if has_images_the_draw_leaves_alone {
                return OffscreenAttachmentStart::ClearLevelTo {
                    value: clear_value,
                    layout_now,
                };
            }
            return OffscreenAttachmentStart::ClearTo(clear_value);
        }
        OffscreenAttachmentStart::Keep { layout_now }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl BatchedGraphicsKernelDraw {
    /// Every texture registration this draw names, bound or rendered into,
    /// each of which learns the layout its image ends the recording in.
    fn texture_registrations(&self) -> impl Iterator<Item = &TextureRegistration> {
        self.bindings
            .iter()
            .filter_map(|binding| {
                binding
                    .surface_bound_resource
                    .texture_and_required_layout()
                    .map(|(registration, _)| registration)
            })
            .chain(self.color_targets.iter().map(|target| &target.registration))
            .chain(self.depth_target.iter().map(|target| &target.registration))
    }
}

/// How long one batch of draws took, on the CPU and on the GPU.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsBatchTimes {
    /// The CPU's time from the start of the batch's recording until it hands
    /// the recording to the queue, which the wire carries as
    /// `cpu_ms_through_the_submit`.
    pub cpu_time_until_the_submit: std::time::Duration,
    /// The CPU's time from handing the recording to the queue until the GPU
    /// finished it: the submit, publishing the layouts the batch leaves, the
    /// GPU's own execution, which may begin before the submit returns,
    /// whatever the queue held ahead of it, and waking this thread.
    pub gpu_wait: std::time::Duration,
    /// How long the GPU spent on each draw, in the batch's order, read from a
    /// timestamp the recording writes after each: from the previous draw
    /// finishing, or the recording starting, to this one finishing, so a
    /// draw's barriers count as its own. `None` when the queue writes no
    /// timestamps, or the batch holds more draws than a recording marks.
    pub gpu_time_of_each_draw: Option<Vec<std::time::Duration>>,
    /// How long the GPU spent on the batch's whole submission, from its
    /// recording's first timestamp to its last; the wait less this is the
    /// time the submission spent queued and the waiting thread took to wake.
    /// `None` when the queue writes no timestamps.
    pub gpu_execution: Option<std::time::Duration>,
}

impl GpuContext {
    /// Record every draw in `batch` into one command buffer, submit once, and
    /// return when that submission has retired.
    ///
    /// The graphics twin of [`Self::dispatch_compute_kernel_batch`], for the
    /// same cost: N passes drawn on their own cost N submissions and N waits,
    /// and a lit frame has four or more. Batched, the frame costs one of each,
    /// and the caller still leaves this call with every pass's pixels written.
    ///
    /// Each draw's bound textures are barriered into the layout their
    /// descriptors require, and each attachment enters its pass behind a
    /// barrier on every prior stage and write, so a draw reads what an earlier
    /// draw in the batch rendered, and a kept attachment carries an earlier
    /// draw's pixels under this draw's. Layouts are tracked by image as the
    /// recording proceeds, so two draws over one image must hold that one
    /// image: a caller resolving a surface imported from another process
    /// resolves it once per batch, since each import is a fresh image.
    ///
    /// A graphics kernel stages each draw's bindings on itself, in the slot of
    /// its descriptor-set ring the draw's `frame_index` names, and the kernel
    /// cache hands one kernel to every helper registering the same shaders.
    /// So every batch holds the context's draw recorder from its first staged
    /// binding through its wait, and one kernel may appear in a batch once per
    /// slot: two draws through one slot would give the first the second's
    /// bindings before either had run, and a slot past the kernel's ring has no
    /// descriptor set. Both are refused by name.
    ///
    /// Returns how long the CPU took up to the submission, how long it then
    /// waited on the GPU, and how long the GPU spent on each draw, as
    /// [`GraphicsBatchTimes`] says.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub fn draw_graphics_kernel_batch(
        &self,
        batch: &[BatchedGraphicsKernelDraw],
    ) -> Result<GraphicsBatchTimes> {
        self.draw_graphics_kernel_batch_with_copies(&[], batch, &[])
    }

    /// [`Self::draw_graphics_kernel_batch`], with `copies_before` recorded in
    /// the same recording ahead of every draw and `copies_after` after every
    /// draw, each in order: one submission and one wait for the copies and the
    /// draws alike. A draw reads what a copy before it wrote, and a copy after
    /// the draws reads what they left; a copy's time is no draw's, so it adds
    /// no GPU time of its own.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    pub(crate) fn draw_graphics_kernel_batch_with_copies(
        &self,
        copies_before: &[ResolvedSurfaceCopy<'_>],
        batch: &[BatchedGraphicsKernelDraw],
        copies_after: &[ResolvedSurfaceCopy<'_>],
    ) -> Result<GraphicsBatchTimes> {
        if copies_before.is_empty() && batch.is_empty() && copies_after.is_empty() {
            return Ok(GraphicsBatchTimes {
                cpu_time_until_the_submit: std::time::Duration::ZERO,
                gpu_wait: std::time::Duration::ZERO,
                gpu_time_of_each_draw: Some(Vec::new()),
                gpu_execution: Some(std::time::Duration::ZERO),
            });
        }
        for (index, draw) in batch.iter().enumerate() {
            let descriptor_sets = draw.kernel.descriptor_sets_in_flight();
            if draw.frame_index >= descriptor_sets {
                return Err(Error::GpuError(format!(
                    "draw {index} of this batch draws its kernel through descriptor set {}, and \
                     the kernel holds {descriptor_sets}; a kernel is drawn at most \
                     {descriptor_sets} times in one batch",
                    draw.frame_index
                )));
            }
            if let Some(earlier) = batch[..index].iter().position(|prior| {
                std::ptr::eq(prior.kernel.host_inner(), draw.kernel.host_inner())
                    && prior.frame_index == draw.frame_index
            }) {
                return Err(Error::GpuError(format!(
                    "draw {index} of this batch draws the kernel draw {earlier} already draws, \
                     through the same descriptor set {}; two draws through one set would give \
                     draw {earlier} this draw's bindings. Give each draw of one kernel its own \
                     frame_index",
                    draw.frame_index
                )));
            }
        }

        let started = std::time::Instant::now();
        let mut recorder_slot = self.graphics_draw_recorder.lock();
        let recorder = match recorder_slot.as_mut() {
            Some(recorder) => recorder,
            None => {
                let mut recorder = self.create_command_recorder("batched_graphics_draw")?;
                recorder.time_each_recording_on_the_gpu()?;
                recorder_slot.insert(recorder)
            }
        };
        recorder.begin()?;
        let mut recorded = CopiesRecordedInABatch {
            layout_each_image_landed_in: HashMap::new(),
            images_written: HashSet::new(),
            copied_layouts: Vec::with_capacity(copies_before.len() + copies_after.len()),
        };
        recorded.record(recorder, copies_before, "before this batch's draws")?;
        // The copies before the draws end the interval that opens the recording, so the first
        // draw's GPU time is its own; a batch with every mark taken by its draws goes untimed.
        let copies_before_are_timed_apart =
            !copies_before.is_empty() && batch.len() < MOST_GPU_TIMESTAMP_MARKS as usize;
        if copies_before_are_timed_apart {
            recorder.record_a_gpu_timestamp_mark();
        }
        Self::record_graphics_kernel_batch(
            recorder,
            batch,
            &mut recorded.layout_each_image_landed_in,
        )
        .inspect_err(|_| recorder.abort_recording())?;
        recorded
            .images_written
            .extend(batch.iter().flat_map(|draw| {
                draw.color_targets
                    .iter()
                    .chain(&draw.depth_target)
                    .filter_map(|target| target.registration.texture().vulkan_inner().image())
            }));
        recorded.record(recorder, copies_after, "after this batch's draws")?;
        let CopiesRecordedInABatch {
            layout_each_image_landed_in,
            copied_layouts,
            ..
        } = recorded;
        // One boundary before the submit: the GPU may start on the recording
        // before the submit returns, so all of its execution falls after it.
        let submitting = std::time::Instant::now();
        self.submit_the_graphics_batch(recorder)?;
        for settled in &copied_layouts {
            settled.registration.update_layout(settled.settled_layout);
        }

        // Published between the submit and the wait, as a compute batch does:
        // once the queue has taken the recording the transitions are the
        // GPU's, so a wait that fails must not leave the tracked layouts
        // describing a state the hardware has already left. Per registration,
        // so every layout cell naming one image learns where it landed.
        for registration in batch
            .iter()
            .flat_map(BatchedGraphicsKernelDraw::texture_registrations)
        {
            let Some(image) = registration.texture().vulkan_inner().image() else {
                continue;
            };
            if let Some(layout_landed_in) = layout_each_image_landed_in.get(&image) {
                registration.update_layout(*layout_landed_in);
            }
        }
        recorder.wait_for_completion_on_the_queue_completion_timeline()?;

        // Up to the submit is the CPU's own cost of the batch. The wait is the
        // GPU's own execution plus whatever is not: the submit, the queue ahead
        // of it and waking this thread. The GPU's part is read from the recording's own
        // timestamps, so the three are reported apart. An idle GPU clocks
        // down, so a short batch's execution stretches with the clock and not
        // with what it draws; a wait close to its execution is that, not a
        // stall.
        let times = GraphicsBatchTimes {
            cpu_time_until_the_submit: submitting.duration_since(started),
            gpu_wait: submitting.elapsed(),
            gpu_time_of_each_draw: recorder
                .gpu_times_between_the_latest_submissions_marks()
                .map(|mut times| {
                    if copies_before_are_timed_apart && !times.is_empty() {
                        times.remove(0);
                    }
                    times
                })
                .filter(|times| times.len() == batch.len()),
            gpu_execution: recorder.gpu_time_of_the_latest_submission(),
        };
        tracing::debug!(
            rhi_op = "draw_graphics_kernel_batch",
            draws = batch.len(),
            before_the_wait_ms = times.cpu_time_until_the_submit.as_secs_f64() * 1000.0,
            waited_ms = times.gpu_wait.as_secs_f64() * 1000.0,
            gpu_execution_ms = times.gpu_execution.map(|gpu| gpu.as_secs_f64() * 1000.0),
            "GpuContext::draw_graphics_kernel_batch — one submission, one wait"
        );
        Ok(times)
    }

    /// Submit a recorded batch of graphics draws, held back behind the timeline
    /// a test set where it set one.
    fn submit_the_graphics_batch(
        &self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
    ) -> Result<()> {
        #[cfg(all(test, target_os = "linux"))]
        if let Some(held_back) = self.graphics_batch_held_back_until.lock().take() {
            return recorder
                .host_inner_mut()
                .submit_waiting_and_signaling_timeline(
                    Some((&held_back.timeline, held_back.value)),
                    None,
                );
        }
        recorder.submit()
    }

    /// Hold the next batch of graphics draws back on the GPU until `timeline`
    /// reaches `value`: it is submitted as any batch is, and runs once the
    /// test signals the timeline.
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn hold_the_next_graphics_batch_back_until(
        &self,
        timeline: Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
        value: u64,
    ) {
        *self.graphics_batch_held_back_until.lock() =
            Some(GraphicsBatchHeldBackUntil { timeline, value });
    }

    /// The draw recorder, held: no batch stages a binding or records while the
    /// caller keeps it.
    #[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
    pub(crate) fn hold_every_graphics_draw(
        &self,
    ) -> parking_lot::MutexGuard<'_, Option<crate::vulkan::rhi::RhiCommandRecorder>> {
        self.graphics_draw_recorder.lock()
    }

    /// The recording half of [`Self::draw_graphics_kernel_batch`], split out
    /// so every failure funnels through one `abort_recording`. Returns the
    /// layout each texture's image ends the recording in. A refusal in a batch
    /// of several names the draw it came from.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn record_graphics_kernel_batch(
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        batch: &[BatchedGraphicsKernelDraw],
        layout_during_recording: &mut HashMap<vulkanalia::vk::Image, VulkanLayout>,
    ) -> Result<()> {
        for (draw_index, draw) in batch.iter().enumerate() {
            let an_earlier_draw_recorded = draw_index > 0;
            Self::record_one_graphics_draw(
                recorder,
                draw,
                an_earlier_draw_recorded,
                layout_during_recording,
            )
            .map_err(|refusal| {
                if batch.len() == 1 {
                    refusal
                } else {
                    Error::GpuError(format!("draw {draw_index} of this batch: {refusal}"))
                }
            })?;
            recorder.record_a_gpu_timestamp_mark();
        }
        Ok(())
    }

    /// Record `draw`'s input barriers, its staged state and its pass, with
    /// `layout_during_recording` holding the layout each image is in so far.
    /// `an_earlier_draw_recorded` says whether a pass of this recording runs
    /// before this one, whose writes a vertex or index fetch must wait on.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn record_one_graphics_draw(
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        draw: &BatchedGraphicsKernelDraw,
        an_earlier_draw_recorded: bool,
        layout_during_recording: &mut HashMap<vulkanalia::vk::Image, VulkanLayout>,
    ) -> Result<()> {
        use crate::vulkan::rhi::{
            OffscreenColorTarget, OffscreenDepthTarget, VulkanAccess, VulkanStage,
        };

        // Whatever wrote a bound surface before this draw — an earlier
        // draw of the batch, a transfer upload, a camera, another node —
        // is not this draw's to know, so the source scope is the wide one.
        let mut images_barriered_for_this_draw = Vec::new();
        for binding in &draw.bindings {
            if let Some(buffer) = binding.surface_bound_resource.storage_buffer() {
                // A buffer has no layout to compare, so it is barriered on
                // every draw: the barrier is the memory dependency itself.
                recorder.record_buffer_barrier(
                    buffer,
                    VulkanStage::ALL_COMMANDS,
                    VulkanStage::ALL_GRAPHICS,
                    VulkanAccess::MEMORY_WRITE,
                    VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
                )?;
                continue;
            }
            let Some((registration, required_layout)) =
                binding.surface_bound_resource.texture_and_required_layout()
            else {
                continue;
            };
            let image = registration
                .texture()
                .vulkan_inner()
                .image()
                .ok_or_else(|| {
                    Error::GpuError(format!(
                        "binding {} names a texture with no image, which a descriptor cannot be \
                     written from",
                        binding.binding
                    ))
                })?;
            // One texture bound at two slots is one image and one barrier.
            if images_barriered_for_this_draw.contains(&image) {
                continue;
            }
            images_barriered_for_this_draw.push(image);
            let layout_so_far = *layout_during_recording
                .entry(image)
                .or_insert_with(|| registration.current_layout());
            // A storage image is written by the draw, so its barrier is
            // what orders that write after the image's earlier readers,
            // even with no layout to change.
            let written_by_the_draw = matches!(
                binding.surface_bound_resource,
                SurfaceBoundKernelBindingResource::StorageImage(_)
            );
            if layout_so_far == required_layout && !written_by_the_draw {
                continue;
            }
            recorder.record_image_barrier(
                registration.texture(),
                layout_so_far,
                required_layout,
                VulkanStage::ALL_COMMANDS,
                VulkanStage::ALL_GRAPHICS,
                VulkanAccess::MEMORY_WRITE,
                VulkanAccess::SHADER_READ | VulkanAccess::SHADER_WRITE,
            )?;
            layout_during_recording.insert(image, required_layout);
        }

        let kernel = &draw.kernel;
        // Whatever an earlier draw that failed before it drew left staged on
        // this slot is dropped, so an array element it set is not read by this
        // draw in place of element 0.
        kernel.discard_what_is_staged(draw.frame_index)?;
        for binding in &draw.bindings {
            match &binding.surface_bound_resource {
                SurfaceBoundKernelBindingResource::SampledTexture(registration) => kernel
                    .set_sampled_texture_element(
                        draw.frame_index,
                        binding.binding,
                        binding.element,
                        registration.texture(),
                    )?,
                SurfaceBoundKernelBindingResource::StorageImage(registration) => kernel
                    .set_storage_image(draw.frame_index, binding.binding, registration.texture())?,
                SurfaceBoundKernelBindingResource::StorageBuffer(buffer) => {
                    kernel.set_storage_buffer(draw.frame_index, binding.binding, buffer)?
                }
            }
        }
        // Geometry an earlier pass of this recording wrote through a storage
        // binding reaches the vertex fetch only behind a barrier of its own.
        if an_earlier_draw_recorded {
            for vertex_buffer in &draw.vertex_buffers {
                recorder.record_buffer_barrier(
                    &vertex_buffer.buffer,
                    VulkanStage::ALL_COMMANDS,
                    VulkanStage::VERTEX_INPUT,
                    VulkanAccess::MEMORY_WRITE,
                    VulkanAccess::VERTEX_ATTRIBUTE_READ,
                )?;
            }
            if let Some(index_buffer) = &draw.index_buffer {
                recorder.record_buffer_barrier(
                    &index_buffer.buffer,
                    VulkanStage::ALL_COMMANDS,
                    VulkanStage::VERTEX_INPUT,
                    VulkanAccess::MEMORY_WRITE,
                    VulkanAccess::INDEX_READ,
                )?;
            }
        }
        for vertex_buffer in &draw.vertex_buffers {
            kernel.set_vertex_buffer(
                draw.frame_index,
                vertex_buffer.binding,
                &vertex_buffer.buffer,
                vertex_buffer.offset,
            )?;
        }
        if let Some(index_buffer) = &draw.index_buffer {
            kernel.set_index_buffer(
                draw.frame_index,
                &index_buffer.buffer,
                index_buffer.offset,
                index_buffer.index_type,
            )?;
        }
        // A kernel that declares push constants must be given them even
        // when the payload is empty, so `set_push_constants` produces the
        // size mismatch rather than the draw running against whatever the
        // kernel's staged buffer last held.
        if kernel.push_constant_size() > 0 || !draw.push_constants.is_empty() {
            kernel.set_push_constants(draw.frame_index, &draw.push_constants)?;
        }
        for uniform_buffer in &draw.uniform_buffers {
            kernel.set_uniform_bytes(
                draw.frame_index,
                uniform_buffer.binding,
                &uniform_buffer.bytes,
            )?;
        }

        let color_targets: Vec<OffscreenColorTarget<'_>> = draw
            .color_targets
            .iter()
            .map(|target| OffscreenColorTarget {
                texture: target.registration.texture(),
                mip_level: target.mip_level,
                array_layer: target.array_layer,
                start: target.start(layout_during_recording, [0.0, 0.0, 0.0, 0.0]),
            })
            .collect();
        let depth_target = draw
            .depth_target
            .as_ref()
            .map(|target| OffscreenDepthTarget {
                texture: target.registration.texture(),
                start: target.start(layout_during_recording, draw.clear_depth),
            });
        recorder.record_offscreen_graphics_pass(
            kernel,
            draw.frame_index,
            &color_targets,
            depth_target,
            draw.extent,
            draw.draw,
        )?;
        for target in &draw.color_targets {
            if let Some(image) = target.registration.texture().vulkan_inner().image() {
                layout_during_recording.insert(image, VulkanLayout::COLOR_ATTACHMENT_OPTIMAL);
            }
        }
        if let Some(target) = &draw.depth_target
            && let Some(image) = target.registration.texture().vulkan_inner().image()
        {
            layout_during_recording.insert(image, VulkanLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL);
        }
        Ok(())
    }
}

/// What a draw batch's recording has done so far that its copies read: the
/// layout it left each image in, the images it wrote, and the layout each copy
/// settled its destination in.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct CopiesRecordedInABatch {
    layout_each_image_landed_in: HashMap<vulkanalia::vk::Image, VulkanLayout>,
    images_written: HashSet<vulkanalia::vk::Image>,
    copied_layouts: Vec<TextureLayoutSettledByThisCopy>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl CopiesRecordedInABatch {
    /// Record `copies` into the recording, each texture found where the
    /// recording has left its image so far, each source refused unless
    /// written before the batch or by what the batch recorded ahead of it.
    /// Aborts the recording on a refusal, which names the copy and `where_`.
    fn record(
        &mut self,
        recorder: &mut crate::vulkan::rhi::RhiCommandRecorder,
        copies: &[ResolvedSurfaceCopy<'_>],
        where_: &str,
    ) -> Result<()> {
        for (copy_index, copy) in copies.iter().enumerate() {
            let layouts = &self.layout_each_image_landed_in;
            let written = &self.images_written;
            let settled = copy
                .record_in_a_batch(
                    recorder,
                    &|registration| {
                        let image = registration.texture().vulkan_inner().image()?;
                        layouts.get(&image).copied()
                    },
                    &|registration| {
                        registration
                            .texture()
                            .vulkan_inner()
                            .image()
                            .is_some_and(|image| written.contains(&image))
                    },
                )
                .inspect_err(|_| recorder.abort_recording())
                .map_err(|refusal| {
                    Error::GpuError(format!("copy {copy_index} {where_}: {refusal}"))
                })?;
            if let Some(settled) = settled {
                if let Some(image) = settled.registration.texture().vulkan_inner().image() {
                    self.layout_each_image_landed_in
                        .insert(image, settled.settled_layout);
                    self.images_written.insert(image);
                }
                self.copied_layouts.push(settled);
            }
        }
        Ok(())
    }
}

/// The timeline, and the value on it, the next batch of graphics draws waits
/// on before the GPU runs it.
#[cfg(all(test, target_os = "linux"))]
pub(super) struct GraphicsBatchHeldBackUntil {
    timeline: Arc<crate::vulkan::rhi::HostVulkanTimelineSemaphore>,
    value: u64,
}
