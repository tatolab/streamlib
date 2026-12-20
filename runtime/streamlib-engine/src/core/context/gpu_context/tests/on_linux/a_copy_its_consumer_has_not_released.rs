// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The CUDA producer copy never waits on the GPU for its consumer's release
//! of the buffer: a submission's wait has no timeout, so a consumer process
//! that never releases would park the queue for every node.

use std::time::Duration;

use super::*;

/// A copy into a buffer whose consumer has not signaled `consume_done` is
/// refused by name with nothing submitted, and the queue goes on serving the
/// engine's other submissions.
///
/// Fail-without-fix: the copy GPU-waits on `consume_done` and answers `Ok`,
/// and the submission after it waits behind the consumer.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_copy_into_a_buffer_its_consumer_has_not_released_is_refused_and_parks_no_queue() {
    const SIDE: u32 = 16;
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("no GPU — skipping");
        return;
    };
    let source = gpu
        .acquire_texture(
            &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC),
        )
        .expect("a source texture");
    let shared_buffer = crate::core::rhi::Buffer::from_host_vulkan_buffer(Arc::new(
        crate::vulkan::rhi::HostVulkanBuffer::new_storage_buffer_host_visible(
            &gpu.device().inner,
            u64::from(SIDE * SIDE * 4),
        )
        .expect("a shared buffer"),
    ));
    let consume_done = gpu
        .create_exportable_timeline_semaphore(0)
        .expect("the consumer's release timeline");
    let produce_done = gpu
        .create_exportable_timeline_semaphore(0)
        .expect("the copy's completion timeline");

    let copied = gpu.copy_texture_to_storage_buffer_and_signal(
        source.texture(),
        VulkanLayout::GENERAL,
        &shared_buffer,
        Some((&consume_done, 1)),
        Some((&produce_done, 1)),
    );
    let mut after_the_copy = gpu
        .create_command_recorder("after a refused copy")
        .expect("a recorder");
    after_the_copy.begin().expect("begin");
    after_the_copy
        .submit()
        .expect("a submission behind the copy");
    let queue_served_the_next_submission = gpu
        .device()
        .wait_for_every_queue_submission_in_snapshot(
            &gpu.device().snapshot_of_queue_submissions_made_so_far(),
            Duration::from_secs(1),
        )
        .expect("the queue's completion reads");
    // Unparks a queue a copy left waiting, so the context can be torn down.
    consume_done
        .signal_host(1)
        .expect("the consumer releases the buffer");

    let refusal = copied.expect_err("a buffer its consumer still holds is not copied into");
    assert!(
        matches!(
            refusal,
            Error::SharedBufferNotYetReleasedByItsConsumer {
                released: 0,
                value_this_write_overwrites: 1
            }
        ),
        "{refusal}"
    );
    assert!(
        queue_served_the_next_submission,
        "a submission behind the copy waited on the consumer"
    );
    assert_eq!(
        produce_done.current_value().expect("the counter reads"),
        0,
        "a refused copy signaled its completion"
    );
}
