// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the graphics card did in each pass of a tick, in a recording that counts it.

use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::a_retained_program_s_imported_storage_buffer_tests::{
    DOUBLE_THE_POINTS_SLANG, ELEMENTS, a_dispatch, a_doubled_tensor,
};
use super::retained_frame_program_under_test::{
    GREEN, a_compute_kernel, a_copy, a_delta_of, a_draw, a_draw_pass, a_fixed_square, a_program,
    a_registered_texture, a_surface, recordings_and_the_helper_of,
};
use crate::core::performance_recording::WhatARecordingIsOf;
use crate::core::performance_recording::tests::{SliceOfAFile, slices_of_the_file_at, the_show};
use crate::vulkan::rhi::naming_whose_work_this_thread_submits;

const NODE: &str = "counted_pass_node";
const SIDE: u32 = 64;
const INSTANCES: u32 = 3;

/// The names of every count, as the file states them.
const COUNTS: [&str; 10] = [
    "draws",
    "instances",
    "picture_width",
    "picture_height",
    "vertices",
    "triangles",
    "triangles_after_clipping",
    "pixel_shader_runs",
    "workgroups",
    "compute_shader_runs",
];

/// The passes a recording holds of a tick that draws one triangle over the whole of a picture
/// [`INSTANCES`] times, copies the picture and doubles [`ELEMENTS`] numbers, recorded with
/// `counts_graphics_work`; `None` on a card that does not count, or does not tell when a pass ran.
fn passes_recorded(counts_graphics_work: bool) -> Option<Vec<SliceOfAFile>> {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (recordings, helper, _project_clock) = recordings_and_the_helper_of(NODE, directory.path());
    let host = helper.sandbox.host_inner();
    if !host.device().inner.counts_the_work_of_passes()
        || !super::the_card_tells_when_a_pass_ran(&helper.sandbox)
    {
        println!("Skipping - this card does not count, or does not tell when a pass ran");
        return None;
    }
    let _drawn = a_registered_texture(&helper.sandbox, "counted-drawn", SIDE);
    let _copied = a_registered_texture(&helper.sandbox, "counted-copied", SIDE);
    let _points = a_doubled_tensor(&helper, "counted-points");
    let _doubled = a_doubled_tensor(&helper, "counted-doubled");
    let mut draw = a_draw(&helper.paint, 0, None, Some(GREEN), a_fixed_square(SIDE));
    draw.draw.instance_count = INSTANCES;
    let double = a_compute_kernel(&helper, DOUBLE_THE_POINTS_SLANG);
    let kept = helper.declare_ok(a_program(
        "counted passes",
        [
            "counted-drawn",
            "counted-copied",
            "counted-points",
            "counted-doubled",
        ]
        .map(a_surface)
        .to_vec(),
        vec![
            a_draw_pass(draw),
            a_copy(0, 1, None),
            a_dispatch(&double, &[("source_points", 2), ("doubled_points", 3)]),
        ],
        Vec::new(),
    ));
    let started = recordings
        .start_a_recording_of_the_project(
            WhatARecordingIsOf {
                counts_graphics_work,
                ..the_show("show")
            },
            None,
            None,
            |_| None,
        )
        .expect("a recording starts");
    naming_whose_work_this_thread_submits(
        host.recorder_of_its_project(),
        || vec![(NODE.to_owned(), Some(1))],
        || helper.tick_ran(&a_delta_of(&kept, 1)),
    );
    read_until_no_list_runs(&helper);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .expect("the recording is saved");
    let mut slices = slices_of_the_file_at(&saved.path);
    assert_eq!(
        slices.last().unwrap().fact("counts_graphics_work"),
        Some(if counts_graphics_work { "1" } else { "0" })
    );
    slices.retain(|slice| slice.track_name.starts_with("graphics card"));
    Some(slices)
}

/// Each count of the pass, by its name.
fn counts_of(pass: &SliceOfAFile) -> Vec<(&'static str, u64)> {
    COUNTS
        .into_iter()
        .filter_map(|name| Some((name, pass.fact(name)?.parse().unwrap())))
        .collect()
}

#[test]
fn a_pass_says_what_it_was_given_and_what_the_card_counted_in_it() {
    let Some(passes) = passes_recorded(true) else {
        return;
    };
    let counted: Vec<_> = passes
        .iter()
        .map(counts_of)
        .filter(|counts| !counts.is_empty())
        .collect();
    let [drawn, computed] = &counted[..] else {
        panic!("the draw and the dispatch are counted, and the copy is not: {passes:?}");
    };
    let instances = u64::from(INSTANCES);
    assert_eq!(
        drawn[..6],
        [
            ("draws", 1),
            ("instances", instances),
            ("picture_width", SIDE.into()),
            ("picture_height", SIDE.into()),
            ("vertices", 3 * instances),
            ("triangles", instances),
        ]
    );
    // A card may cut a triangle across the picture's edge into more than one, or leave it whole.
    assert_eq!(drawn[6].0, "triangles_after_clipping");
    assert!(
        (instances..=instances * 5).contains(&drawn[6].1),
        "{drawn:?}"
    );
    // It may run the shader a little past the triangle's edge.
    let pixels = u64::from(SIDE * SIDE) * instances;
    assert_eq!(drawn[7].0, "pixel_shader_runs");
    assert!((pixels..=pixels * 5 / 4).contains(&drawn[7].1), "{drawn:?}");
    assert_eq!(drawn.len(), 8);
    assert_eq!(
        computed[..],
        [("workgroups", 1), ("compute_shader_runs", ELEMENTS as u64)]
    );
}

#[test]
fn a_recording_not_asked_to_count_holds_no_count() {
    let Some(passes) = passes_recorded(false) else {
        return;
    };
    assert!(!passes.is_empty());
    assert!(
        passes.iter().all(|pass| counts_of(pass).is_empty()),
        "{passes:?}"
    );
}
