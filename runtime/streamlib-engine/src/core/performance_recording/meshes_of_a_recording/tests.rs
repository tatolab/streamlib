// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::WorkOfAGraphicsPass;
use uuid::Uuid;

use super::{GraphicsWorkToCount, MeshesCountedSoFar};
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::tests::{recordings_saved_in, the_show};
use crate::core::performance_recording::{
    PerformanceRecordingsOfThisRuntime, QueueARecordedPassRanOn, RowOfANodeInRecordings,
    WhatARecordingIsOf, WhenGraphicsPassesRan, WhetherTheCardTimesASubmission,
};
use crate::core::test_support::a_temporary_directory_at_owner_only_mode;
use crate::vulkan::rhi::MeshCountedInAPass;

fn counted(name: Option<&str>, triangles: u64, pixel_shader_runs: u64) -> MeshCountedInAPass {
    MeshCountedInAPass {
        name: name.map(Arc::from),
        work: WorkOfAGraphicsPass {
            instances: Some(3),
            triangles: Some(triangles),
            triangles_after_clipping: Some(triangles / 2),
            pixel_shader_runs: Some(pixel_shader_runs),
            ..Default::default()
        },
    }
}

/// Fail-without-fix: order by the quotient where the shader never ran, or put a pass in which it
/// ran for nothing after the others, and the meshes drawn for nothing are not first.
#[test]
fn the_meshes_drawn_with_the_most_triangles_for_the_fewest_pixels_are_first() {
    let mut so_far = MeshesCountedSoFar::default();
    let row = RowOfANodeInRecordings(0);
    so_far.add_a_pass(
        row,
        "hidden copies",
        &[counted(Some("Road"), 9_000, 0), counted(Some("Sign"), 9, 0)],
    );
    so_far.add_a_pass(
        row,
        "materials",
        &[
            counted(Some("Road"), 100, 1_000),
            counted(Some("Nothing"), 0, 0),
            counted(Some("Hidden sign"), 10, 0),
            counted(Some("Hidden crowd"), 500, 0),
            counted(Some("Far lamp"), 100, 10),
            counted(None, 2, 4_000),
        ],
    );
    let recordings = PerformanceRecordingsOfThisRuntime::default();
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render-1".into(), None, "render");
    let in_order: Vec<_> = so_far
        .totals(|row| recorder.node_of_the_row(row))
        .into_iter()
        .map(|total| (total.pass, total.mesh))
        .collect();
    let expected = [
        ("hidden copies", Some("Road")),
        ("materials", Some("Hidden crowd")),
        ("materials", Some("Hidden sign")),
        ("hidden copies", Some("Sign")),
        ("materials", Some("Far lamp")),
        ("materials", Some("Road")),
        ("materials", None),
        ("materials", Some("Nothing")),
    ];
    assert_eq!(
        in_order,
        expected.map(|(pass, mesh)| (pass.to_owned(), mesh.map(str::to_owned)))
    );
}

/// The id of a recording that `counts_each_mesh`, of a node whose pass "materials" ran twice.
fn a_recording_of_a_pass_that_ran_twice(
    recordings: &PerformanceRecordingsOfThisRuntime,
    counts_each_mesh: bool,
) -> String {
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render-1".into(), Some(Uuid::nil()), "render");
    let what_it_is_of = WhatARecordingIsOf {
        counts_graphics_work: true,
        counts_each_mesh,
        ..the_show("show")
    };
    let started = recordings
        .start_a_recording_of_the_project(what_it_is_of, None, None, |_| None)
        .unwrap();
    assert_eq!(started.counts_each_mesh, counts_each_mesh);
    assert_eq!(recorder.a_recording_counts_each_mesh(), counts_each_mesh);
    let began_at_ns = MediaClock::now().as_nanos() as u64;
    for _ in 0..2 {
        recorder
            .run_graphics_work_is_for("render-1", None)
            .unwrap()
            .about_to_submit()
            .submitted(WhetherTheCardTimesASubmission::ItDoes)
            .record_its_passes(&WhenGraphicsPassesRan {
                queue: QueueARecordedPassRanOn::Graphics,
                names: vec!["materials".into()],
                what_each_draws: Vec::new(),
                started_then_finished_at_ns: vec![began_at_ns, began_at_ns + 1_000_000],
                clocks_off_by_at_most_ns: 0,
                work_counted: Vec::new(),
                meshes_counted: vec![vec![
                    counted(Some("Road"), 100, 1_000),
                    counted(Some("Sign"), 10, 0),
                ]],
            });
    }
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert!(!recorder.a_recording_counts_each_mesh());
    started.recording_id
}

#[test]
fn a_recording_that_counts_each_mesh_answers_them_added_up_and_deletes_them_with_it() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(directory.path());
    let id = a_recording_of_a_pass_that_ran_twice(&recordings, true);
    let saved = recordings.saved().unwrap();
    let meshes_of = |node: Option<&str>, pass: Option<&str>, at_most| {
        let answered = saved.totals_of_meshes(&id, node, pass, at_most).unwrap();
        let counts = answered.meshes.iter().map(|total| {
            assert_eq!(total.node, "render");
            (
                total.mesh.clone().unwrap(),
                total.counted_in_passes,
                total.instances,
                total.triangles,
                total.triangles_after_clipping,
                total.pixel_shader_runs,
            )
        });
        (counts.collect::<Vec<_>>(), answered.more)
    };
    let sign = ("Sign".to_owned(), 2, 3, 20, 10, 0);
    let road = ("Road".to_owned(), 2, 3, 200, 100, 2_000);
    let both = vec![sign.clone(), road];
    assert_eq!(meshes_of(None, None, None), (both.clone(), false));
    assert_eq!(meshes_of(None, None, Some(1)), (vec![sign], true));
    let its_id = Uuid::nil().to_string();
    assert_eq!(
        meshes_of(Some(&its_id), Some("materials"), None),
        (both, false)
    );
    assert_eq!(meshes_of(Some("sky"), None, None), (vec![], false));
    assert_eq!(meshes_of(None, Some("shadows"), None), (vec![], false));

    saved.delete(&id).unwrap();
    let left: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(&id))
        .collect();
    assert_eq!(left, Vec::<std::ffi::OsString>::new());
}

#[test]
fn a_recording_not_asked_to_count_each_mesh_says_so() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(directory.path());
    let id = a_recording_of_a_pass_that_ran_twice(&recordings, false);
    let saved = recordings.saved().unwrap();
    let refusal = saved.totals_of_meshes(&id, None, None, None).unwrap_err();
    assert!(refusal.to_string().contains("count_each_mesh"), "{refusal}");
}

#[test]
fn counting_each_mesh_counts_each_pass_too() {
    let asked_for = GraphicsWorkToCount::asked_for;
    assert_eq!(asked_for(false, false), GraphicsWorkToCount::Nothing);
    assert_eq!(asked_for(true, false), GraphicsWorkToCount::EachPass);
    assert_eq!(asked_for(false, true), GraphicsWorkToCount::EachPassAndMesh);
}
