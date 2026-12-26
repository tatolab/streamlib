// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a second viewer of one frame is answered while the first viewer's copy runs.

use streamlib_surface_client::ViewedFrameReadBy;

use super::*;

/// A second viewer asking for a frame whose copy for the first is still
/// running is answered only once that copy completes: nothing in its answer
/// tells it to wait. GPU-gated: skips when no device is present.
#[test]
fn a_viewer_asking_for_a_frame_whose_copy_is_still_running_is_answered_once_it_completes() {
    let Some(gpu) = gpu_context_or_skip() else {
        return;
    };
    let surface_share =
        crate::core::test_support::LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let (pool_id, _viewed_frame) = gpu
        .acquire_pixel_buffer(SURFACE_WIDTH, SURFACE_HEIGHT, PixelFormat::Rgba32)
        .expect("acquire the viewed frame");
    let frame_id = pool_id.to_string();
    let ask = || {
        gpu.surface_share_id_a_viewer_reads_the_frame_through(
            &frame_id,
            ViewedFrameReadBy::CpuRead,
            None,
        )
    };
    let import_id = ask().expect("the first viewer's ask");
    let staging = gpu
        .surface_export_staging(&frame_id, SurfaceExportStagingResidency::HostVisible)
        .expect("the staging is cached");
    // A copy submitted and never completed, as far as the staging's timeline says.
    let value_of_the_running_copy = {
        let mut submission = staging.refill_submission.lock();
        submission.next_signal_value += 1;
        submission.next_signal_value - 1
    };

    std::thread::scope(|threads| {
        let second_ask = threads.spawn(ask);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(
            !second_ask.is_finished(),
            "the second viewer was answered while the copy was still running"
        );
        staging
            .refill_done_timeline
            .signal_host(value_of_the_running_copy)
            .expect("the copy completes");
        let answered = second_ask.join().expect("the second viewer's thread");
        assert_eq!(answered.expect("the second viewer's ask"), import_id);
    });
    surface_share.stop();
}
