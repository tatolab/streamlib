// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::vulkan::rhi::RhiCommandRecorder;

/// How long after the test starts its unguarded work is let go.
const THE_LATER_WORK_IS_LET_GO_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

/// Several held-back works let go by their group's drop, a panic's
/// cleanup, have all run on the GPU once the drops end: the group drains
/// what it let go, which no single drop then drains.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn works_their_group_let_go_of_have_run_once_the_drops_end() {
    let device = HostVulkanDevice::new().expect("the rig must produce a Vulkan device");
    let first_gate = HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let second_gate =
        HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    // Work no guard holds, let go by another thread a while after the
    // guards let theirs go: only a drain waits for it.
    let let_go_a_while_later =
        HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline");
    let mut recorders: Vec<RhiCommandRecorder> = [&first_gate, &second_gate, &let_go_a_while_later]
        .into_iter()
        .map(|gate| {
            let mut recorder = RhiCommandRecorder::new(&device, "held back").expect("a recorder");
            recorder.begin().expect("begin");
            recorder
                .host_inner_mut()
                .submit_waiting_and_signaling_timeline(Some((gate, 1)), None)
                .expect("the work is held back");
            recorder
        })
        .collect();
    let submitted = recorders
        .iter_mut()
        .map(|recorder| recorder.latest_submission())
        .fold(
            crate::vulkan::rhi::HostVulkanQueueSubmissionsSnapshot::default(),
            |both, one| both.covering_both(&one),
        );

    let run_once_the_drops_ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(THE_LATER_WORK_IS_LET_GO_AFTER);
            let_go_a_while_later
                .signal_host(1)
                .expect("the later work is let go");
        });
        {
            let second_held = GpuLetGoOnDrop::holding_back(&device, &second_gate);
            let first_held = GpuLetGoOnDrop::holding_back(&device, &first_gate);
            let every_one_held = [&first_held, &second_held];
            let _both_let_go = GpuLetGoOfEveryOneOnDrop(&every_one_held);
        }
        device
            .every_queue_submission_in_snapshot_has_completed(&submitted)
            .expect("the queue completion timelines read")
    });
    for mut recorder in recorders {
        recorder
            .wait_for_completion()
            .expect("the work completes once let go");
    }

    assert!(
        run_once_the_drops_ended,
        "the device's work was still running once every guard's drop ended: the group let \
         its works go without draining the device"
    );
}
