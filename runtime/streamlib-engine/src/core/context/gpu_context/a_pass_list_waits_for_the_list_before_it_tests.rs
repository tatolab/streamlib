// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list submitted behind another, or behind a dispatch recorded
//! outside any, that nothing has waited for.

use std::sync::Arc;

use super::StorageBufferAllocationFlavor;
use super::one_pass_over_a_surface_test_fixture::OnePassOverASurface;
use crate::core::context::{GpuContext, TextureAccessLeft};
use crate::core::rhi::{
    Buffer, PixelFormat, ShaderCompilationTargetStage, TensorStorageBufferLayout, Texture,
    TextureDescriptor, TextureFormat, TextureUsages, VulkanLayout,
};
use crate::host_rhi::HostGpuDeviceExt;
use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, RhiCommandRecorder};

/// Writes each value its own place, and one.
const WRITE_EVERY_VALUE_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<uint> values;
[numthreads(1, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    values[invocation.x] = invocation.x + 1;
}
";

const SIDE: u32 = 32;
const EXPORT_SURFACE_ID: &str = "an-export-one-list-clears-and-the-next-samples";

/// A list sampling the export a list before it cleared finds it left for its
/// readers: in the layout they sample it in, the clear visible to them.
///
/// Fail-without-fix: record a list without its closing barriers, and the
/// export is still in the layout the clear wrote it in when it is sampled.
#[test]
fn a_list_samples_the_export_a_list_before_it_cleared() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list behind another: no GPU — skipping");
        return;
    };
    let export = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a texture whose memory cannot leave the process");
    gpu.register_texture_left_as(
        EXPORT_SURFACE_ID,
        export,
        TextureAccessLeft::never_written(),
    );
    let clear =
        OnePassOverASurface::clearing_an_export(&gpu, EXPORT_SURFACE_ID, [1.0, 0.0, 0.0, 1.0]);
    let sampling = OnePassOverASurface::sampling(&gpu, EXPORT_SURFACE_ID);
    let (cleared, left) = sampling.run_behind(|| {
        let cleared = clear.submit();
        let left = gpu
            .producer_registered_texture_for_surface_id(EXPORT_SURFACE_ID)
            .expect("the export is registered")
            .access_left();
        (cleared, left)
    });
    clear.finish(cleared);
    assert_eq!(left.layout(), VulkanLayout::SHADER_READ_ONLY_OPTIMAL);
    assert_eq!(
        sampling.sampled_texels(),
        [255, 0, 0, 255].repeat((SIDE * SIDE) as usize)
    );
}

/// Two lists recorded before either is submitted clear one image in the layout
/// it is already in, so the first moves no layout and leaves a write behind:
/// the second is recorded again, waiting for that write.
///
/// Fail-without-fix: compare only the layout an image is found in, and
/// synchronization validation finds the second clear racing the first.
#[test]
fn a_list_waits_for_a_write_in_the_same_layout_by_the_list_recorded_with_it() {
    const CLEARED_SURFACE_ID: &str = "what-two-lists-clear-in-one-layout";
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("two lists clearing one image in one layout: no GPU — skipping");
        return;
    };
    let cleared = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a texture whose memory cannot leave the process");
    gpu.register_texture_left_as(
        CLEARED_SURFACE_ID,
        cleared,
        TextureAccessLeft::never_written(),
    );
    let clearing_to = |color| OnePassOverASurface::clearing(&gpu, CLEARED_SURFACE_ID, color);
    let ahead_of_both = clearing_to([0.0; 4]);
    ahead_of_both.finish(ahead_of_both.submit());
    // As a submission outside any list leaves it behind its own barrier.
    gpu.note_the_access_left_on_a_registered_texture(
        CLEARED_SURFACE_ID,
        TextureAccessLeft::visible_to_every_later_command(VulkanLayout::TRANSFER_DST_OPTIMAL),
    );
    let recorded_again_before = gpu.pass_lists_recorded_again();
    clearing_to([1.0, 0.0, 0.0, 1.0]).run_together_with(&mut clearing_to([0.0, 1.0, 0.0, 1.0]));
    assert_eq!(gpu.pass_lists_recorded_again() - recorded_again_before, 1);
    let sampling = OnePassOverASurface::sampling(&gpu, CLEARED_SURFACE_ID);
    sampling.finish(sampling.submit());
    assert_eq!(
        sampling.sampled_texels(),
        [0, 255, 0, 255].repeat((SIDE * SIDE) as usize)
    );
}

/// Of two lists handed in together, the one sampling an export runs after the
/// one clearing it, handed in behind it, and draws the color cleared to. A clear
/// leaves an export for its readers as it found it, so the barriers the
/// sampling list was recorded with still hold.
///
/// Fail-without-fix: submit the lists in the order they are handed in, and
/// the picture is the black the export held before either.
#[test]
fn a_list_samples_the_export_the_list_handed_in_behind_it_clears() {
    const EXPORT_SURFACE_ID: &str = "an-export-cleared-by-the-list-handed-in-behind-its-reader";
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list ordered behind its producer: no GPU — skipping");
        return;
    };
    let export = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a texture whose memory cannot leave the process");
    gpu.register_texture_left_as(
        EXPORT_SURFACE_ID,
        export,
        TextureAccessLeft::never_written(),
    );
    let clearing_to =
        |color| OnePassOverASurface::clearing_an_export(&gpu, EXPORT_SURFACE_ID, color);
    let ahead_of_both = clearing_to([0.0, 0.0, 0.0, 1.0]);
    ahead_of_both.finish(ahead_of_both.submit());
    let recorded_again_before = gpu.pass_lists_recorded_again();
    let mut sampling = OnePassOverASurface::sampling(&gpu, EXPORT_SURFACE_ID);
    sampling.run_together_with(&mut clearing_to([1.0, 0.0, 0.0, 1.0]));
    assert_eq!(
        sampling.sampled_texels(),
        [255, 0, 0, 255].repeat((SIDE * SIDE) as usize)
    );
    assert_eq!(gpu.pass_lists_recorded_again(), recorded_again_before);
}

/// A texture of [`SIDE`] texels a side that lists clear, copy and sample,
/// whose memory cannot leave the process.
fn a_texture_cleared_copied_and_sampled(gpu: &GpuContext) -> Texture {
    gpu.device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::COPY_SRC,
            ),
        )
        .expect("a texture whose memory cannot leave the process")
}

/// Two lists of one compile writing one surface each take a value of its
/// completion timeline, and the one submission signals the later of them.
///
/// Fail-without-fix: signal the timeline once for each list, and the
/// validation layer finds one semaphore signaled twice by a batch.
#[test]
fn two_lists_writing_one_surface_signal_its_completion_timeline_once() {
    const WRITTEN_SURFACE_ID: &str = "what-two-lists-write-signaling-its-completion";
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("two lists signaling one completion timeline: no GPU — skipping");
        return;
    };
    let completion_timeline = HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), 0)
        .expect("a completion timeline");
    gpu.register_texture_with_completion_timeline(
        WRITTEN_SURFACE_ID,
        a_texture_cleared_copied_and_sampled(&gpu),
        Some(Arc::new(completion_timeline)),
    );
    let clearing_to = |color| OnePassOverASurface::clearing(&gpu, WRITTEN_SURFACE_ID, color);
    clearing_to([1.0, 0.0, 0.0, 1.0]).run_together_with(&mut clearing_to([0.0, 1.0, 0.0, 1.0]));
    let registration = gpu
        .producer_registered_texture_for_surface_id(WRITTEN_SURFACE_ID)
        .expect("the surface is registered");
    let completion = registration
        .completion_timeline()
        .expect("the surface carries a completion timeline");
    assert_eq!(completion.latest_submitted_write(), Some(2));
    assert!(completion.has_reached(2).expect("the timeline is read"));
    let sampling = OnePassOverASurface::sampling(&gpu, WRITTEN_SURFACE_ID);
    sampling.finish(sampling.submit());
    assert_eq!(
        sampling.sampled_texels(),
        [0, 255, 0, 255].repeat((SIDE * SIDE) as usize)
    );
}

/// A list recorded to copy a texture is refused at the submit it shares, once
/// the texture came to hold nothing written since: the other list is submitted
/// and its picture is the color it sampled.
///
/// Fail-without-fix: refuse every list with the one refused, and the other
/// list never draws.
#[test]
fn a_list_refused_at_the_joint_submit_leaves_the_others_picture_as_it_drew_it() {
    const SAMPLED_SURFACE_ID: &str = "what-the-list-submitted-samples";
    const SOURCE_SURFACE_ID: &str = "what-the-refused-list-copies";
    const DESTINATION_SURFACE_ID: &str = "what-the-refused-list-copies-into";
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a list refused at the joint submit: no GPU — skipping");
        return;
    };
    for surface_id in [
        SAMPLED_SURFACE_ID,
        SOURCE_SURFACE_ID,
        DESTINATION_SURFACE_ID,
    ] {
        gpu.register_texture_left_as(
            surface_id,
            a_texture_cleared_copied_and_sampled(&gpu),
            TextureAccessLeft::never_written(),
        );
        let clearing = OnePassOverASurface::clearing(&gpu, surface_id, [0.0, 0.0, 1.0, 1.0]);
        clearing.finish(clearing.submit());
    }
    let mut copying =
        OnePassOverASurface::copying_the_texture(&gpu, SOURCE_SURFACE_ID, DESTINATION_SURFACE_ID);
    let mut sampling = OnePassOverASurface::sampling(&gpu, SAMPLED_SURFACE_ID);
    let ran = copying.run_together_with_once_prepared(&mut sampling, || {
        gpu.note_the_access_left_on_a_registered_texture(
            SOURCE_SURFACE_ID,
            TextureAccessLeft::never_written(),
        );
    });
    assert!(ran[0].is_err(), "the copy of what nothing wrote is refused");
    assert!(ran[1].is_ok(), "the other list runs: {:?}", ran[1]);
    assert_eq!(
        sampling.sampled_texels(),
        [0, 0, 255, 255].repeat((SIDE * SIDE) as usize)
    );
}

/// A storage buffer of [`SIDE`] values, whose memory cannot leave the process.
fn a_buffer_of_values(gpu: &GpuContext) -> Buffer {
    let layout =
        TensorStorageBufferLayout::from_wire(vec![SIDE as u64], "int32").expect("a tensor layout");
    gpu.acquire_storage_buffer_of_flavor(
        &layout,
        StorageBufferAllocationFlavor::CallerHeldHostVisible,
    )
    .expect("a storage buffer")
}

/// Run `list` behind a dispatch recorded outside any list that writes each
/// value of `written` its own place, and one, and that nothing waits for.
fn run_behind_a_dispatch_writing(gpu: &GpuContext, written: &Buffer, list: &OnePassOverASurface) {
    let spirv = gpu
        .compile_slang_shader_source_to_spirv(
            WRITE_EVERY_VALUE_SLANG,
            ShaderCompilationTargetStage::Compute,
            "main",
            "write-every-value",
        )
        .expect("the test's Slang compiles");
    let (_, kernel) = gpu
        .create_or_reuse_compute_kernel(&spirv, 0, &[], "main", &[])
        .expect("the writing kernel");
    kernel
        .set_storage_buffer(0, written)
        .expect("the buffer binds");
    let device = gpu.device().vulkan_device();
    let mut recorder = RhiCommandRecorder::new(device, "write-every-value").expect("a recorder");
    let timeline = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a timeline");
    list.run_behind(|| {
        recorder.begin().expect("the recording begins");
        recorder
            .record_dispatch(&kernel, SIDE, 1, 1)
            .expect("the write is recorded");
        recorder
            .submit_signaling_timeline(&timeline, 1)
            .expect("the write is submitted");
    });
}

/// A list reading a buffer waits for the dispatch that wrote it outside any
/// list, which no barrier follows and nothing has waited for.
///
/// Fail-without-fix: enter the buffer as visible to every later command, and
/// synchronization validation finds the list reading it with the write
/// unfinished.
#[test]
fn a_list_reads_the_buffer_a_dispatch_outside_any_list_wrote() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list behind a dispatch: no GPU — skipping");
        return;
    };
    let written = a_buffer_of_values(&gpu);
    let reading = OnePassOverASurface::reading_the_buffer(&gpu, &written, SIDE);
    run_behind_a_dispatch_writing(&gpu, &written, &reading);
    let expected: Vec<u8> = (1..=SIDE)
        .flat_map(|value| [value as u8, 0, 0, 255])
        .collect();
    assert_eq!(reading.sampled_texels(), expected);
}

/// A list copying a pixel buffer waits for the dispatch that wrote its memory
/// outside any list.
///
/// Fail-without-fix: enter the pixel buffer as one only another process
/// writes, and synchronization validation finds the copy reading it with the
/// write unfinished.
#[test]
fn a_list_copies_the_pixel_buffer_a_dispatch_outside_any_list_wrote() {
    const DESTINATION_SURFACE_ID: &str = "what-a-pixel-buffer-is-copied-into";
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a pass list copying behind a dispatch: no GPU — skipping");
        return;
    };
    let written = a_buffer_of_values(&gpu);
    let pixel_buffer = gpu
        .wrap_storage_buffer_as_pixel_buffer(&written, SIDE, 1, 4, PixelFormat::Rgba32)
        .expect("the buffer as pixels");
    let destination = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE, 1, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
        )
        .expect("a texture whose memory cannot leave the process");
    gpu.register_texture_left_as(
        DESTINATION_SURFACE_ID,
        destination,
        TextureAccessLeft::never_written(),
    );
    let copying =
        OnePassOverASurface::copying_the_pixel_buffer(&gpu, &pixel_buffer, DESTINATION_SURFACE_ID);
    run_behind_a_dispatch_writing(&gpu, &written, &copying);
    let sampling = OnePassOverASurface::sampling(&gpu, DESTINATION_SURFACE_ID);
    sampling.finish(sampling.submit());
    let expected: Vec<u8> = (1..=SIDE).flat_map(u32::to_le_bytes).collect();
    assert_eq!(sampling.sampled_texels(), expected);
}
