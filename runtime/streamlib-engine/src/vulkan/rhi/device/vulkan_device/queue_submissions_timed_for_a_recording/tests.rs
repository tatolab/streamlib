// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::*;
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::performance_recording::tests::{
    SliceOfAFile, recordings_saved_in, slices_of_the_file_at, the_show,
};
use crate::core::performance_recording::{
    PerformanceRecorderOfOneProject, this_thread_runs_the_node_of,
};
use crate::core::rhi::{BufferUsages, TextureDescriptor, TextureFormat, TextureUsages};
use crate::vulkan::rhi::{
    HostVulkanBuffer, HostVulkanTexture, RhiCommandRecorder, naming_whose_work_this_thread_submits,
};

/// A device that times submissions for a recording, or `None` where there is none here.
fn a_device_that_times_submissions() -> Option<Arc<HostVulkanDevice>> {
    HostVulkanDevice::new()
        .inspect_err(|refusal| println!("Skipping test — Vulkan not available: {refusal}"))
        .ok()
        .filter(|device| device.resets_queries_from_the_host && device.reads_its_gpus_clock())
}

/// The slices of a recording of "render", which the thread that `works` for it runs, and how many
/// of its events were lost.
fn a_recording_while(
    works: impl FnOnce(&Arc<PerformanceRecorderOfOneProject>),
) -> (Vec<SliceOfAFile>, u64) {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"render-1".into(), None, "render");
    recorder.row_of_the_node(&"blur-1".into(), None, "blur");
    this_thread_runs_the_node_of(Arc::clone(&recorder), row);
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    works(&recorder);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    (slices_of_the_file_at(&saved.path), saved.events_lost)
}

fn submit_an_empty_recording(device: &Arc<HostVulkanDevice>, label: &str) {
    let mut recorder = RhiCommandRecorder::new(device, label).expect("a recorder");
    recorder.begin().expect("begin");
    recorder.submit_and_wait().expect("submit");
}

/// Submit an empty command buffer to each queue `device` has.
fn submit_to_each_queue(device: &Arc<HostVulkanDevice>) {
    let each_queue = [
        (
            "on graphics",
            Some((device.queue, device.queue_family_index)),
        ),
        (
            "on transfer",
            Some((device.transfer_queue, device.transfer_queue_family_index)),
        ),
        (
            "on compute",
            device.compute_queue.zip(device.compute_queue_family_index),
        ),
    ];
    for (name, queue) in each_queue {
        let Some((queue, family)) = queue else {
            continue;
        };
        unsafe {
            let command_pool = device
                .device
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::builder().queue_family_index(family),
                    None,
                )
                .unwrap();
            let command_buffer = device
                .device
                .allocate_command_buffers(
                    &vk::CommandBufferAllocateInfo::builder()
                        .command_pool(command_pool)
                        .level(vk::CommandBufferLevel::PRIMARY)
                        .command_buffer_count(1),
                )
                .unwrap()[0];
            device
                .device
                .begin_command_buffer(command_buffer, &vk::CommandBufferBeginInfo::default())
                .unwrap();
            device.device.end_command_buffer(command_buffer).unwrap();
            let command_buffers = [vk::CommandBufferSubmitInfo::builder()
                .command_buffer(command_buffer)
                .build()];
            let submit = vk::SubmitInfo2::builder()
                .command_buffer_infos(&command_buffers)
                .build();
            device
                .submit_to_queue_as(name, queue, &[submit], vk::Fence::null())
                .unwrap();
            device.wait_idle().unwrap();
            device.device.destroy_command_pool(command_pool, None);
        }
    }
}

/// Fail-without-fix: the color conversion of a camera's picture, an upload and a copy back are the
/// graphics card's time a recording never tells, so a node that only does those looks idle.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_submission_is_a_slice_by_its_name_under_the_node_its_thread_runs() {
    let Some(device) = a_device_that_times_submissions() else {
        return;
    };
    let (slices, lost) = a_recording_while(|_| {
        submit_an_empty_recording(&device, "surface_color_conversion");
        submit_to_each_queue(&device);
    });
    assert_eq!(lost, 0, "{slices:?}");
    let on_the_card: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name.starts_with("graphics card"))
        .collect();
    let mut expected = vec![
        ("surface_color_conversion", "graphics card"),
        ("on graphics", "graphics card"),
        (
            "on transfer",
            if device.transfer_queue == device.queue {
                "graphics card"
            } else {
                "graphics card, transfer queue"
            },
        ),
    ];
    if device.compute_queue.is_some() {
        expected.push(("on compute", "graphics card, compute queue"));
    }
    assert_eq!(
        on_the_card
            .iter()
            .map(|slice| (slice.name.as_str(), slice.track_name.as_str()))
            .collect::<Vec<_>>(),
        expected
    );
    let submissions: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name == "submissions")
        .collect();
    assert_eq!(submissions.len(), on_the_card.len());
    let clocks_off_by_at_most_ns: u64 = slices
        .iter()
        .find_map(|slice| slice.fact("graphics_clock_off_by_at_most_ns"))
        .expect("the project's own slice says")
        .parse()
        .unwrap();
    for (submission, ran) in submissions.iter().zip(&on_the_card) {
        assert_eq!(ran.under_the_track.as_deref(), Some("render"));
        assert_eq!(submission.under_the_track.as_deref(), Some("render"));
        assert!(
            submission.began_at_ns <= ran.began_at_ns + clocks_off_by_at_most_ns,
            "{ran:?} began before it was handed over: {submission:?}"
        );
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn the_node_a_thread_names_has_its_submission_in_place_of_the_one_it_runs() {
    let Some(device) = a_device_that_times_submissions() else {
        return;
    };
    let (slices, lost) = a_recording_while(|recorder| {
        let of = |nodes: &[&str]| -> Vec<_> {
            nodes
                .iter()
                .map(|node| ((*node).to_owned(), Some(7)))
                .collect()
        };
        naming_whose_work_this_thread_submits(
            Some(recorder),
            || of(&["blur-1"]),
            || submit_an_empty_recording(&device, "for one"),
        );
        naming_whose_work_this_thread_submits(
            Some(recorder),
            || of(&["blur-1", "render-1"]),
            || submit_an_empty_recording(&device, "for both"),
        );
    });
    assert_eq!(lost, 0);
    let on_the_card: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name == "graphics card")
        .map(|slice| {
            (
                slice.name.as_str(),
                slice.under_the_track.as_deref(),
                slice.fact("tick"),
            )
        })
        .collect();
    assert_eq!(on_the_card, [("for one", Some("blur"), Some("7"))]);
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn timestamps_are_written_around_later_submissions_once_the_earlier_ones_completed() {
    let Some(device) = a_device_that_times_submissions() else {
        return;
    };
    const SUBMISSIONS: usize = 2 * MOST_TIMED_AT_ONCE_ON_A_QUEUE;
    let (slices, lost) = a_recording_while(|_| {
        for _ in 0..SUBMISSIONS {
            submit_an_empty_recording(&device, "again");
        }
    });
    assert_eq!(lost, 0);
    assert_eq!(
        slices.iter().filter(|slice| slice.name == "again").count(),
        SUBMISSIONS
    );
    let made: usize = device
        .queue_submissions_timed_for_a_recording
        .lock()
        .iter()
        .flatten()
        .map(|on_the_queue| on_the_queue.made)
        .sum();
    assert!(made <= 2, "{made} were made for one submission at a time");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn no_timestamp_is_made_for_a_project_that_is_not_recorded() {
    let Some(device) = a_device_that_times_submissions() else {
        return;
    };
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recorder = recordings_saved_in(state_directory.path()).recorder_of_the_project("show");
    let row = recorder.row_of_the_node(&"render-1".into(), None, "render");
    this_thread_runs_the_node_of(recorder, row);
    submit_an_empty_recording(&device, "unseen");
    assert!(
        device
            .queue_submissions_timed_for_a_recording
            .lock()
            .iter()
            .all(Option::is_none)
    );
}

/// Fail-without-fix: a node that copies pictures or meshes to the graphics card every frame shows
/// only that it submitted something, and not how much. A copy between two buffers the processor
/// reaches uploads nothing, and says nothing.
#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn an_upload_says_how_many_bytes_it_carried() {
    let Some(device) = a_device_that_times_submissions() else {
        return;
    };
    let host_buffer_of = |bytes: u64| HostVulkanBuffer::new(&device, bytes).expect("a buffer");
    let picture = HostVulkanTexture::new(
        &device,
        &TextureDescriptor::new(8, 4, TextureFormat::Rgba16Float)
            .with_usage(TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING),
    )
    .expect("a texture");
    let mesh = HostVulkanBuffer::new_geometry_for(
        &device,
        1024,
        BufferUsages::VERTEX | BufferUsages::COPY_DST,
    )
    .expect("a geometry buffer");
    let (slices, lost) = a_recording_while(|_| {
        let pixels = host_buffer_of(8 * 4 * 8);
        let _left_in =
            unsafe { device.upload_buffer_to_image(pixels.buffer(), &picture, 8, 4) }.unwrap();
        mesh.copy_in_from_host_bytes_on_the_gpu(16, &[7; 300])
            .unwrap();
        let mut recorder = RhiCommandRecorder::new(&device, "between host buffers").unwrap();
        recorder.begin().unwrap();
        let (from, into) = (host_buffer_of(64), host_buffer_of(64));
        recorder
            .record_copy_buffer_to_buffer(&from, &into, 64)
            .unwrap();
        recorder.submit_and_wait().unwrap();
    });
    assert_eq!(lost, 0, "{slices:?}");
    let uploads: Vec<_> = slices
        .iter()
        .filter(|slice| slice.track_name == "graphics card")
        .map(|slice| (slice.name.as_str(), slice.fact("bytes_uploaded")))
        .collect();
    assert_eq!(
        uploads,
        [
            ("texture upload", Some("256")),
            ("copy_in_from_buffer_on_the_gpu", Some("300")),
            ("between host buffers", None),
        ]
    );
}
