// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A reader of a picture's latest write, asking while a batch writing it is
//! between its submit and recording its value, is answered that batch's value
//! together with the layout the batch leaves the picture in.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::concurrent_helper_draw_batch_tests::A_BATCH_REACHES_THE_QUEUE_WITHIN;
use super::*;
use crate::core::rhi::TextureDescriptor;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;
use streamlib_consumer_rhi::VulkanLayout;

const SIDE: u32 = 64;
const SURFACE_ID: &str = "picture-read-while-submitted";
/// How long the submitting thread lets the reader run before it goes on: a
/// reader not held back has read by then.
const A_READER_RUNS_FOR_AT_MOST: Duration = Duration::from_secs(1);

/// What the reader read: the latest write's value and the picture's layout.
type LatestWriteRead = (Option<u64>, VulkanLayout);

/// The first batch drawing a picture registered with a completion timeline
/// runs, on its submitting thread right after its submit, a reader of the
/// picture's latest write. The reader is answered the batch's own value and
/// the layout the batch leaves, never the picture as it was before the batch.
#[test]
fn a_reader_while_a_batch_is_submitted_is_answered_its_value_and_its_layout() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("no GPU — skipping");
        return;
    };
    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let descriptor = TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
        TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC,
    );
    let picture = sandbox
        .host_inner()
        .device()
        .create_texture_exported_as_an_opaque_handle(&descriptor)
        .expect("an OPAQUE_FD render target");
    sandbox
        .escalate(|full| {
            full.register_texture_with_completion_timeline(
                SURFACE_ID,
                picture.clone(),
                Some(Arc::new(
                    HostVulkanTimelineSemaphore::new(host_device.device(), 0)
                        .expect("a completion timeline"),
                )),
            );
            Ok(())
        })
        .expect("the picture registers");
    let registration = sandbox
        .host_inner()
        .producer_registered_texture_for_surface_id(SURFACE_ID)
        .expect("the picture is registered");
    let registry = EscalateHandleRegistry::new();
    let kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("read-while-submitted", &frame_number_fragment_slang(1)),
    )
    .handle_id;

    let read: Arc<parking_lot::Mutex<Option<LatestWriteRead>>> = Arc::default();
    let reader_registration = registration.clone();
    let read_by_the_reader = Arc::clone(&read);
    sandbox
        .host_inner()
        .run_once_the_next_pass_list_is_submitted(move || {
            let reader = std::thread::spawn(move || {
                let completion_timeline = reader_registration
                    .completion_timeline()
                    .expect("the picture has a completion timeline");
                *read_by_the_reader.lock() = Some(
                    completion_timeline
                        .latest_submitted_write_and(|| reader_registration.current_layout()),
                );
            });
            let reading_since = Instant::now();
            while !reader.is_finished() && reading_since.elapsed() < A_READER_RUNS_FOR_AT_MOST {
                std::thread::sleep(Duration::from_millis(5));
            }
        });
    let mut run = make_run_req("frame-1", &kernel_id, SURFACE_ID);
    run.wire_draw.extent_width = SIDE;
    run.wire_draw.extent_height = SIDE;
    let drawn = draw(&sandbox, &registry, run);
    let value_drawn = completion_value_the_reply_names(&drawn, SURFACE_ID)
        .expect("the reply names the picture's completion value");
    let waiting_since = Instant::now();
    while read.lock().is_none() && waiting_since.elapsed() < A_BATCH_REACHES_THE_QUEUE_WITHIN {
        std::thread::sleep(Duration::from_millis(5));
    }

    let layout_drawn = registration.current_layout();
    assert_ne!(layout_drawn, VulkanLayout::UNDEFINED);
    assert_eq!(
        *read.lock(),
        Some((Some(value_drawn), layout_drawn)),
        "the reader was answered the picture as it was before the batch the queue had taken, \
         or its value without the layout it leaves"
    );
}
