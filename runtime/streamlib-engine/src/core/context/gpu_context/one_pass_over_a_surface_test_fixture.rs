// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list of one pass over a registered surface, lowered ahead of its
//! submit, for a test to submit behind other work nothing has waited for.
//! The validation layer tracks neither the layout nor the accesses of an
//! image whose memory can leave the process, so a hazard over one goes
//! unreported: a test after one passes over a texture that cannot.

use std::sync::{Arc, Weak};

use super::pass_lists_in_flight::PassListInFlight;
use super::pass_lists_submitted_together::{PassListPrepared, SubmittedByTheTest};
use super::pass_lowering::{LoweredPassNamed, SurfaceHeldByTheEngine};
use super::values_reserved_by_a_pass_list::RunsWhereNeverSubmitted;
use super::{GpuContext, PassListToBeSubmitted};
use crate::core::Result;
use crate::core::context::pass_declaration::{
    AccessUsage, ClearValue, ComputePass, DeclaredKernel, DeclaredTextureDescriptor,
    ExportedTexture, KernelInterface, PassDeclaration, PassKind, PassStages, ResourceAccess,
    StorageAccess, SubresourceRange,
};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::HasAReservedWriteSubmitted;
use crate::core::context::{
    BoundKernel, BoundResource, GpuContextLimitedAccess, PassListBoundForOneSubmission,
    PooledTextureHandle, TexturePoolDescriptor, TextureRegistration,
};
use crate::core::rhi::{
    Buffer, PixelBuffer, ShaderCompilationTargetStage, TextureFormat, TextureSourceLayout,
    TextureUsages,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
use crate::vulkan::rhi::gpu_let_go_on_drop_test_fixture::GpuLetGoOnDrop;

/// Copies every texel of the sampled surface into the picture.
const COPY_THE_SAMPLED_SURFACE_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D sampled_surface;
[[vk::binding(1, 0)]] [format(\"rgba8\")] RWTexture2D<float4> picture;
[numthreads(1, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    picture[invocation.xy] = sampled_surface.Load(int3(int2(invocation.xy), 0));
}
";

/// Copies every value of the buffer into the picture's red.
const COPY_THE_BUFFER_SLANG: &str = "\
[[vk::binding(0, 0)]] StructuredBuffer<uint> values;
[[vk::binding(1, 0)]] [format(\"rgba8\")] RWTexture2D<float4> picture;
[numthreads(1, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    picture[invocation.xy] = float4(float(values[invocation.x]) / 255.0, 0.0, 0.0, 1.0);
}
";

/// Draws the picture black.
const DRAW_BLACK_SLANG: &str = "\
[[vk::binding(1, 0)]] [format(\"rgba8\")] RWTexture2D<float4> picture;
[numthreads(1, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    picture[invocation.xy] = 0.0;
}
";

/// The longest a test waits for a write on another thread to be submitted,
/// the kernels it needs built first.
const A_WRITE_IS_SUBMITTED_WITHIN: std::time::Duration = std::time::Duration::from_secs(30);

/// The longest a test waits for the picture's readback.
const A_READBACK_WAITS_AT_MOST_NS: u64 = 30_000_000_000;

/// One pass over a registered surface, ready to submit.
pub(crate) struct OnePassOverASurface {
    gpu: GpuContext,
    lowered: Vec<LoweredPassNamed>,
    /// The picture a sampling pass draws, `None` for a clear.
    picture: Option<PooledTextureHandle>,
    validation_errors_before: Option<usize>,
}

impl OnePassOverASurface {
    /// A compute pass sampling the first level of `surface_id` into a
    /// picture of its own.
    pub(crate) fn sampling(gpu: &GpuContext, surface_id: &str) -> Self {
        let registration = gpu
            .producer_registered_texture_for_surface_id(surface_id)
            .expect("the sampled surface is registered");
        Self::sampling_the_texture_registered_as(gpu, surface_id, registration)
    }

    /// The same pass over `registration`, resolved for `surface_id`.
    pub(crate) fn sampling_the_texture_registered_as(
        gpu: &GpuContext,
        surface_id: &str,
        registration: TextureRegistration,
    ) -> Self {
        let extent = (
            registration.texture().width(),
            registration.texture().height(),
        );
        Self::dispatching(
            gpu,
            COPY_THE_SAMPLED_SURFACE_SLANG,
            &format!("picture-of-{surface_id}"),
            extent,
            Some((
                surface_id,
                BoundResource::Texture(registration),
                AccessUsage::SampledRead {
                    binding: 0,
                    element: 0,
                },
            )),
        )
    }

    /// A compute pass copying the first `width` values of `buffer` into the
    /// red of a row of a picture of its own.
    pub(crate) fn reading_the_buffer(gpu: &GpuContext, buffer: &Buffer, width: u32) -> Self {
        Self::dispatching(
            gpu,
            COPY_THE_BUFFER_SLANG,
            "picture-of-a-buffer",
            (width, 1),
            Some((
                "a-buffer",
                BoundResource::StorageBuffer(buffer.clone()),
                AccessUsage::StorageBuffer {
                    binding: 0,
                    access: StorageAccess::Read,
                },
            )),
        )
    }

    /// A list of its own, over no surface but the picture it draws, to hold
    /// back on the GPU.
    fn a_list_to_hold_back(gpu: &GpuContext) -> Self {
        Self::dispatching(
            gpu,
            DRAW_BLACK_SLANG,
            "picture-of-a-list-held-back",
            (1, 1),
            None,
        )
    }

    /// A gate the GPU can be held back behind.
    pub(crate) fn a_closed_gate(&self) -> Arc<HostVulkanTimelineSemaphore> {
        let device = &self.gpu.device().inner;
        Arc::new(HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline"))
    }

    /// Submit the list held back on the GPU behind `gate`, and with it every
    /// later submission to its queue and every one that waits for it. Where it
    /// runs a dispatch, each later list running one is held back behind it too.
    pub(crate) fn submit_held_back_behind<'test>(
        &'test self,
        gate: &'test Arc<HostVulkanTimelineSemaphore>,
    ) -> (PassListInFlight, GpuLetGoOnDrop<'test>) {
        if super::pass_list_submission::runs_a_compute_pass(&self.lowered) {
            self.gpu
                .hold_every_compute_batch_back_until(Arc::clone(gate), 1);
        } else {
            self.gpu
                .hold_the_next_pass_list_back_until(Arc::clone(gate), 1);
        }
        let gpu_held_back = GpuLetGoOnDrop::holding_back(&self.gpu.device().inner, gate);
        (self.submit(), gpu_held_back)
    }

    /// `slang` dispatched once a texel over `extent`, drawing the picture
    /// registered as `picture_id` at binding 1, with `read` at binding 0.
    fn dispatching(
        gpu: &GpuContext,
        slang: &str,
        picture_id: &str,
        (width, height): (u32, u32),
        read: Option<(&str, BoundResource, AccessUsage)>,
    ) -> Self {
        let (picture, kernel) = GpuContextLimitedAccess::new(gpu.clone())
            .escalate(|full| {
                let spirv = full.host_inner().compile_slang_shader_source_to_spirv(
                    slang,
                    ShaderCompilationTargetStage::Compute,
                    "main",
                    "one_pass_over_a_surface",
                )?;
                let (_, kernel) =
                    full.create_or_reuse_compute_kernel(&spirv, 0, &[], "main", &[])?;
                let picture = full.host_inner().acquire_texture(
                    &TexturePoolDescriptor::new(width, height, TextureFormat::Rgba8Unorm)
                        .with_usage(TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC),
                )?;
                Ok((picture, kernel))
            })
            .expect("a kernel and the picture it draws");
        gpu.register_texture_staying_in_the_allocating_process(
            picture_id,
            picture.texture().clone(),
        );
        let picture_registration = gpu
            .producer_registered_texture_for_surface_id(picture_id)
            .expect("the picture is registered");

        let mut bound = PassListBoundForOneSubmission::default();
        let first_level = SubresourceRange::level_of_layer(0, 0);
        let mut accesses = Vec::new();
        if let Some((surface_id, resource, usage)) = read {
            let read = bound.resource_of_the_surface(surface_id, resource);
            accesses.push(
                ResourceAccess::of(read, usage, PassStages::COMPUTE_SHADER)
                    .of_subresources(first_level.clone()),
            );
        }
        let drawn =
            bound.resource_of_the_surface(picture_id, BoundResource::Texture(picture_registration));
        accesses.push(
            ResourceAccess::of(
                drawn,
                AccessUsage::StorageImage {
                    binding: 1,
                    access: StorageAccess::Write,
                },
                PassStages::COMPUTE_SHADER,
            )
            .of_subresources(first_level),
        );
        let kernel_id = bound.bind_the_kernel(
            "one pass over a surface",
            BoundKernel::Compute(Arc::clone(&kernel)),
        );
        bound
            .push(PassDeclaration {
                name: "dispatch over the surface".to_owned(),
                kind: PassKind::Compute(ComputePass {
                    kernel: DeclaredKernel {
                        kernel_id,
                        interface: Arc::new(KernelInterface::of_compute_kernel_bindings(
                            kernel.host_inner().bindings(),
                        )),
                    },
                    group_count: [width, height, 1],
                    push_constants: Vec::new(),
                    uniform_buffers: Vec::new(),
                }),
                accesses,
            })
            .expect("the dispatch is declared");
        Self::lowered_from(gpu, &bound, Some(picture))
    }

    /// A clear of the one level of `surface_id` to `color`.
    pub(crate) fn clearing(gpu: &GpuContext, surface_id: &str, color: [f32; 4]) -> Self {
        Self::clearing_each(gpu, &[surface_id], color)
    }

    /// A clear of the one level of each of `surface_ids` to `color`, a pass
    /// each.
    pub(crate) fn clearing_each(gpu: &GpuContext, surface_ids: &[&str], color: [f32; 4]) -> Self {
        Self::clearing_in(
            PassListBoundForOneSubmission::default(),
            gpu,
            surface_ids,
            color,
        )
    }

    /// The same clear of a texture the engine exports for the list, which the
    /// list leaves for its readers.
    pub(crate) fn clearing_an_export(gpu: &GpuContext, surface_id: &str, color: [f32; 4]) -> Self {
        let texture = gpu
            .producer_registered_texture_for_surface_id(surface_id)
            .expect("the cleared surface is registered")
            .texture()
            .clone();
        let mut bound = PassListBoundForOneSubmission::default();
        bound.hold_the_surface(
            surface_id.to_owned(),
            SurfaceHeldByTheEngine::Exported(ExportedTexture {
                output_pool_key: surface_id.to_owned(),
                rotation_depth: 1,
                descriptor: DeclaredTextureDescriptor {
                    width: texture.width(),
                    height: texture.height(),
                    format: texture.format(),
                    usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                    mip_level_count: 1,
                    array_layer_count: 1,
                },
            }),
        );
        Self::clearing_in(bound, gpu, &[surface_id], color)
    }

    fn clearing_in(
        mut bound: PassListBoundForOneSubmission,
        gpu: &GpuContext,
        surface_ids: &[&str],
        color: [f32; 4],
    ) -> Self {
        for surface_id in surface_ids {
            let registration = gpu
                .producer_registered_texture_for_surface_id(surface_id)
                .expect("the cleared surface is registered");
            let cleared =
                bound.resource_of_the_surface(surface_id, BoundResource::Texture(registration));
            bound
                .push(PassDeclaration {
                    name: "clear the surface".to_owned(),
                    kind: PassKind::Clear(ClearValue::Color(color)),
                    accesses: vec![
                        ResourceAccess::of(
                            cleared,
                            AccessUsage::TransferDestination,
                            PassStages::TRANSFER,
                        )
                        .of_subresources(SubresourceRange::level_of_layer(0, 0)),
                    ],
                })
                .expect("the clear is declared");
        }
        Self::lowered_from(gpu, &bound, None)
    }

    /// A copy of the whole of `source` into the one level of the texture
    /// registered as `destination_id`.
    pub(crate) fn copying_the_pixel_buffer(
        gpu: &GpuContext,
        source: &PixelBuffer,
        destination_id: &str,
    ) -> Self {
        Self::copying(
            gpu,
            "a-pixel-buffer",
            BoundResource::PixelBuffer(source.clone()),
            destination_id,
        )
    }

    /// A copy of the first level of `source_id` into that of `destination_id`.
    pub(crate) fn copying_the_texture(
        gpu: &GpuContext,
        source_id: &str,
        destination_id: &str,
    ) -> Self {
        let source = gpu
            .producer_registered_texture_for_surface_id(source_id)
            .expect("the source is registered");
        Self::copying(
            gpu,
            source_id,
            BoundResource::Texture(source),
            destination_id,
        )
    }

    fn copying(
        gpu: &GpuContext,
        source_id: &str,
        source: BoundResource,
        destination_id: &str,
    ) -> Self {
        let destination = gpu
            .producer_registered_texture_for_surface_id(destination_id)
            .expect("the destination is registered");
        let mut bound = PassListBoundForOneSubmission::default();
        let source = bound.resource_of_the_surface(source_id, source);
        let destination =
            bound.resource_of_the_surface(destination_id, BoundResource::Texture(destination));
        let side = |resource, usage| {
            ResourceAccess::of(resource, usage, PassStages::TRANSFER)
                .of_subresources(SubresourceRange::level_of_layer(0, 0))
        };
        bound
            .push(PassDeclaration {
                name: "copy into the destination".to_owned(),
                kind: PassKind::Copy,
                accesses: vec![
                    side(source, AccessUsage::TransferSource),
                    side(destination, AccessUsage::TransferDestination),
                ],
            })
            .expect("the copy is declared");
        Self::lowered_from(gpu, &bound, None)
    }

    fn lowered_from(
        gpu: &GpuContext,
        bound: &PassListBoundForOneSubmission,
        picture: Option<PooledTextureHandle>,
    ) -> Self {
        Self {
            gpu: gpu.clone(),
            lowered: gpu.lower_the_pass_list(bound).expect("the list lowers"),
            picture,
            validation_errors_before: validation_errors_so_far(gpu),
        }
    }

    /// Run `write` on another thread, and submit the list behind the
    /// submission it makes outside a pass list after `submissions_ahead`
    /// others. The GPU is held back from both until the list is submitted, so
    /// nothing can have found the write complete: the list's barriers alone
    /// order the list after it, and synchronization validation, which forgets
    /// a submission known to have completed, checks them. Answers what
    /// `write` answered, the list finished.
    pub(crate) fn run_behind_a_write_nothing_waited_for<Answer: Send>(
        &self,
        submissions_ahead: usize,
        write: impl FnOnce() -> Answer + Send,
    ) -> Answer {
        let gate = self.a_closed_gate();
        // Built before the write's thread is held, whatever locks it is held
        // under.
        let held_back = Self::a_list_to_hold_back(&self.gpu);
        let (once_held, go_on) = self
            .gpu
            .hold_the_thread_of_a_write_outside_a_pass_list(submissions_ahead);
        std::thread::scope(|scope| {
            // Dropped however this ends, before the scope joins the write's thread.
            let go_on = go_on;
            let once_held = once_held;
            let writing = scope.spawn(write);
            once_held
                .recv_timeout(A_WRITE_IS_SUBMITTED_WITHIN)
                .expect("the write is about to be submitted");
            let (held_back_in_flight, gpu_held_back) = held_back.submit_held_back_behind(&gate);
            go_on.send(()).expect("the write's thread is held");
            once_held
                .recv_timeout(A_WRITE_IS_SUBMITTED_WITHIN)
                .expect("the write is submitted");
            let in_flight = self.submit();
            gpu_held_back.let_go();
            drop(go_on);
            self.finish(in_flight);
            held_back.finish(held_back_in_flight);
            writing.join().expect("the write's thread")
        })
    }

    /// Submit the list, and run `write` on another thread behind it, the GPU
    /// held back from the list until the first submission `write` makes
    /// outside a pass list. Answers what `write` answered, the list finished.
    pub(crate) fn run_ahead_of_a_write<Answer: Send>(
        &self,
        write: impl FnOnce() -> Answer + Send,
    ) -> Answer {
        let gate = self.a_closed_gate();
        let held_back = Self::a_list_to_hold_back(&self.gpu);
        let (held_back_in_flight, gpu_held_back) = held_back.submit_held_back_behind(&gate);
        let in_flight = self.submit();
        let (once_held, go_on) = self.gpu.hold_the_thread_of_a_write_outside_a_pass_list(0);
        let answer = std::thread::scope(|scope| {
            // Dropped however this ends, before the scope joins the write's
            // thread, which may wait for the GPU.
            let gpu_held_back = gpu_held_back;
            let go_on = go_on;
            let once_held = once_held;
            let writing = scope.spawn(write);
            once_held
                .recv_timeout(A_WRITE_IS_SUBMITTED_WITHIN)
                .expect("the write is about to be submitted");
            go_on.send(()).expect("the write's thread is held");
            once_held
                .recv_timeout(A_WRITE_IS_SUBMITTED_WITHIN)
                .expect("the write is submitted");
            gpu_held_back.let_go();
            drop(go_on);
            writing.join().expect("the write's thread")
        });
        self.finish(in_flight);
        held_back.finish(held_back_in_flight);
        answer
    }

    /// Submit the list behind the submission `submit_the_work` makes and
    /// waits for nothing of, the GPU held back from both until then as in
    /// [`Self::run_behind_a_write_nothing_waited_for`]. Answers what
    /// `submit_the_work` answered, the list finished.
    pub(crate) fn run_behind<Answer>(&self, submit_the_work: impl FnOnce() -> Answer) -> Answer {
        let gate = self.a_closed_gate();
        let held_back = Self::a_list_to_hold_back(&self.gpu);
        let (held_back_in_flight, gpu_held_back) = held_back.submit_held_back_behind(&gate);
        let answer = submit_the_work();
        let in_flight = self.submit();
        gpu_held_back.let_go();
        self.finish(in_flight);
        held_back.finish(held_back_in_flight);
        answer
    }

    pub(crate) fn lowered(&self) -> &[LoweredPassNamed] {
        &self.lowered
    }

    /// One list of this one's pass and `later`'s after it, keeping this one's
    /// picture.
    pub(crate) fn followed_by(mut self, mut later: Self) -> Self {
        // `later` was lowered as a list of its own, whose table's places come
        // after this list's in the one they make together.
        let places_of_this_list = self
            .lowered
            .iter()
            .flat_map(|named| &named.accesses)
            .filter_map(|access| access.place_in_the_list)
            .max()
            .map_or(0, |last| last + 1);
        for access in later
            .lowered
            .iter_mut()
            .flat_map(|named| &mut named.accesses)
        {
            if let Some(place) = &mut access.place_in_the_list {
                *place += places_of_this_list;
            }
        }
        self.lowered.append(&mut later.lowered);
        self
    }

    /// Submit the list together with `later`, each recorded before either is
    /// submitted, and finish both; neither has a pass left to run again.
    pub(crate) fn run_together_with(&mut self, later: &mut Self) {
        for ran in self.run_together_with_once_prepared(later, || {}) {
            ran.expect("the list is submitted and completes");
        }
    }

    /// The same, running `once_prepared` once both are recorded and neither is
    /// submitted: what each came to, this list's first.
    pub(crate) fn run_together_with_once_prepared(
        &mut self,
        later: &mut Self,
        once_prepared: impl FnOnce(),
    ) -> Vec<Result<()>> {
        let prepared = [&mut self.lowered, &mut later.lowered]
            .into_iter()
            .map(|lowered| {
                let passes = std::mem::take(lowered);
                self.gpu
                    .prepare_the_lowered_passes_to_submit_with_others(passes, None)
            })
            .collect();
        once_prepared();
        self.finish_together(prepared)
    }

    /// Prepare the list to be submitted with others, `answered` called once
    /// the value of each surface it writes is reserved, where each is; it has
    /// no pass left to run again.
    pub(crate) fn prepared_once_its_values_are_reserved(
        &mut self,
        answered: &mut dyn FnMut(&PassListToBeSubmitted<'_>),
    ) -> PassListPrepared {
        self.prepared_with_what_runs_where_never_submitted(&mut |to_be_submitted| {
            answered(to_be_submitted);
            None
        })
    }

    /// The same, running what `answered` answered where the list is never
    /// submitted.
    pub(crate) fn prepared_with_what_runs_where_never_submitted(
        &mut self,
        answered: &mut dyn FnMut(&PassListToBeSubmitted<'_>) -> Option<RunsWhereNeverSubmitted>,
    ) -> PassListPrepared {
        self.gpu.prepare_the_lowered_passes_answered_once_reserved(
            std::mem::take(&mut self.lowered),
            None,
            &(Weak::<SubmittedByTheTest>::new() as Weak<dyn HasAReservedWriteSubmitted>),
            Some(answered),
        )
    }

    /// Submit `prepared` together and finish each: what each came to, in the
    /// order given.
    pub(crate) fn finish_together(&self, prepared: Vec<PassListPrepared>) -> Vec<Result<()>> {
        let ran = self
            .gpu
            .submit_the_pass_lists_prepared_together(prepared)
            .into_iter()
            .map(|list| self.gpu.wait_for_the_pass_list(list.in_flight?).map(|_| ()))
            .collect();
        expect_no_validation_error_since(&self.gpu, self.validation_errors_before);
        ran
    }

    /// Submit the list, answered before the GPU has run it.
    pub(crate) fn submit(&self) -> PassListInFlight {
        self.gpu
            .submit_the_lowered_passes(&self.lowered, None)
            .expect("the list is submitted")
    }

    /// Wait for the submitted list, and fail where the validation layer, on
    /// for the run, found an error since it was lowered.
    pub(crate) fn finish(&self, in_flight: PassListInFlight) {
        self.gpu
            .wait_for_the_pass_list(in_flight)
            .expect("the list completes");
        expect_no_validation_error_since(&self.gpu, self.validation_errors_before);
    }

    /// The picture's RGBA8 texels, once a sampling list finished.
    pub(crate) fn sampled_texels(&self) -> Vec<u8> {
        self.texels_read_back_running_once_submitted(|| {})
    }

    /// The picture's RGBA8 texels, `once_submitted` run between the submission
    /// that copies them out and the wait for it.
    pub(crate) fn texels_read_back_running_once_submitted(
        &self,
        once_submitted: impl FnOnce(),
    ) -> Vec<u8> {
        let picture = self.picture.as_ref().expect("a sampling pass's picture");
        GpuContextLimitedAccess::new(self.gpu.clone())
            .escalate(|full| {
                let readback = full.create_texture_readback(
                    "one-pass-over-a-surface",
                    picture.texture().width(),
                    picture.texture().height(),
                    TextureFormat::Rgba8Unorm,
                )?;
                let ticket = readback.submit(picture.texture(), TextureSourceLayout::General)?;
                once_submitted();
                Ok(readback
                    .wait_and_read(ticket, A_READBACK_WAITS_AT_MOST_NS)?
                    .to_vec())
            })
            .expect("the picture reads back")
    }
}

fn expect_no_validation_error_since(gpu: &GpuContext, errors_before: Option<usize>) {
    assert_eq!(
        validation_errors_so_far(gpu),
        errors_before,
        "the validation layer found an error in the list or in the work around it"
    );
}

/// How many errors the validation layer reported, where one is on.
fn validation_errors_so_far(gpu: &GpuContext) -> Option<usize> {
    gpu.device()
        .inner
        .validation_layer_message_counts()
        .map(|counts| counts.error_count)
}
