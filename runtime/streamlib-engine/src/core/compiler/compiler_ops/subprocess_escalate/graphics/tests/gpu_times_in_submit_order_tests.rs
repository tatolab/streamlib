// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The GPU times a helper's replies carry, in the order its batches were
//! submitted, though a batch waited on is timed in its own reply while one
//! handed off before it is timed only once found complete.

use std::sync::Arc;
use std::time::Duration;

use super::a_picture_handed_off_at_its_submit_tests::picture_whose_writes_signal;
use super::batches_held_back_under_test::{drawing_into, kernels_drawing_frames};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// A batch handed off at its submit, held back on the GPU, then a batch
/// copying into a pixel buffer, which is waited on: once the GPU is let go
/// the waited batch's reply carries the earlier batch's times, then its own.
#[test]
fn a_waited_batchs_reply_carries_the_times_of_a_batch_handed_off_before_it_first() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host = sandbox.host_inner();
    let host_device = Arc::clone(&host.device().inner);
    let (_picture, _) = picture_whose_writes_signal(&sandbox, "timed-in-order");
    let (pixel_buffer_frame_id, _pixel_buffer) = host
        .acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)
        .expect("a pixel buffer a batch copies into");
    let registry = EscalateHandleRegistry::new();
    let frames = kernels_drawing_frames(&sandbox, &registry, &[1, 2]);

    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    host.hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let gpu = GpuLetGoOnDrop::holding_back(&host_device, &gate);
    let (handed_off, waited_on) = std::thread::scope(|scope| {
        let handed_off = draw(
            &sandbox,
            &registry,
            drawing_into("handed-off", &frames[0], "timed-in-order"),
        );
        let letting_go = scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(200));
            gpu.let_go();
        });
        let mut copying_into_a_pixel_buffer = batch_under_test_of(
            "waited-on",
            vec![drawing_into("waited-on", &frames[1], "timed-in-order")],
        );
        {
            let batch = &mut copying_into_a_pixel_buffer;
            batch.copies_after_the_draws.push(CopyUnderTest {
                source_surface_id: "timed-in-order".to_string(),
                destination_surface_id: pixel_buffer_frame_id.to_string(),
            });
        }
        let copying_into_a_pixel_buffer = frame_program_of(copying_into_a_pixel_buffer);
        let waited_on = answered(&sandbox, &registry, copying_into_a_pixel_buffer);
        letting_go.join().expect("the letting-go thread");
        (handed_off, waited_on)
    });
    let EscalateResponse::Ok(handed_off) = handed_off else {
        panic!("the handed-off batch failed: {handed_off:?}");
    };
    let EscalateResponse::Ok(waited_on) = waited_on else {
        panic!("the waited-on batch failed: {waited_on:?}");
    };
    let timed: Vec<u64> = waited_on
        .gpu_times_of_completed_batches
        .iter()
        .flatten()
        .map(|times| times.batch_number)
        .collect();
    assert_eq!(
        timed,
        vec![
            handed_off.batch_number.expect("a number"),
            waited_on.batch_number.expect("a number"),
        ],
        "the waited batch's reply carries the batch handed off before it, then its own"
    );
    let measured = registry
        .pass_lists_of_the_helper()
        .graphics_time_of_the_node()
        .expect("both batches are measured, though the node reports nothing");
    assert!(!measured.each_frame.average.is_zero());
    assert!(!measured.passes.is_empty());
}
