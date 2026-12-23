// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::pacing::StressPacing;

const MS: u64 = 1_000_000;

fn frame(node: &str, host_ms: u64, period_ms: f64, gpu_ms: f64) -> FrameRecord {
    FrameRecord {
        node_run_id: node.to_owned(),
        host_ns: host_ms * MS,
        frame_period_ms: Some(period_ms),
        whole_frame_ms: Some(period_ms - 1.0),
        cpu_ms_through_the_submit: Some(2.0),
        cpu_wait_ms: Some(gpu_ms + 0.5),
        blocked_in_its_submission_ms: Some(gpu_ms + 0.5),
        submit_to_answer_ms: Some(gpu_ms + 0.5),
        frames_in_flight: None,
        frame_program_tick: None,
        gpu_ms: Some(gpu_ms),
        gpu_ms_of_the_frames_before_the_latest: Vec::new(),
        submission_split: SubmissionSplit::default(),
        submission: None,
        frame_program_epoch: None,
    }
}

fn window(start_ms: u64, end_ms: u64) -> MeasuredWindow {
    MeasuredWindow::new(start_ms * MS, end_ms * MS).unwrap()
}

#[test]
fn the_window_s_frame_periods_gaps_and_gpu_share_are_measured_per_scene_render() {
    let mut records = vec![frame("A", 50, 900.0, 5.0)];
    for index in 0..100u64 {
        let period = if index % 25 == 0 { 40.0 } else { 16.0 };
        records.push(frame("A", 1_000 + index * 16, period, 8.0));
        records.push(frame("B", 1_000 + index * 16, 16.0, 4.0));
    }
    records.push(frame("A", 5_000, 999.0, 5.0));

    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(1_000, 2_600),
        2,
        StressPacing::Paced,
    )
    .unwrap();

    assert_eq!(measured.scene_renders.len(), 2);
    let a = &measured.scene_renders[0];
    assert_eq!(a.frames, 100, "the records outside the window are left out");
    assert_eq!(a.frame_period.median_ms, 16.0);
    assert_eq!(a.frame_period.worst_ms, 40.0);
    assert_eq!(a.gaps, Some(4), "periods over 1.5 intervals, 24 ms");
    assert_eq!(a.cpu_wait.median_ms, 8.5);
    assert!(a.submission_split.is_empty(), "no record names a part");
    assert_eq!(measured.scene_renders[1].gaps, Some(0));
    let gpu_ms_in_the_window = 100.0 * 8.0 + 100.0 * 4.0;
    assert!((measured.scene_render_gpu_busy_share - gpu_ms_in_the_window / 1_600.0).abs() < 1e-12);
}

/// Unpaced, frames complete two to an answer, so half the records hold two times and half none.
#[test]
fn every_frame_s_gpu_time_counts_when_two_arrive_with_one_record() {
    let records: Vec<FrameRecord> = (0..100u64)
        .map(|index| {
            let holds_two = index % 2 == 1;
            FrameRecord {
                gpu_ms: holds_two.then_some(8.0),
                gpu_ms_of_the_frames_before_the_latest: if holds_two { vec![4.0] } else { vec![] },
                ..frame("A", 1_000 + index * 16, 16.0, 8.0)
            }
        })
        .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(1_000, 2_600),
        1,
        StressPacing::Unpaced,
    )
    .unwrap();

    assert!((measured.scene_render_gpu_busy_share - 50.0 * 12.0 / 1_600.0).abs() < 1e-12);
    assert_eq!(measured.scene_renders[0].gpu_time.median_ms, 4.0);
}

/// A tick dropped or refused writes no record, so it shows only as a number missing between two
/// frames that were drawn, inside the window.
#[test]
fn the_ticks_not_run_and_the_most_in_flight_are_read_from_the_records() {
    let records: Vec<FrameRecord> = [(1, 1), (2, 1), (4, 2), (7, 2), (8, 1)]
        .into_iter()
        .map(|(tick, in_flight)| FrameRecord {
            frame_program_tick: Some(tick),
            frames_in_flight: Some(in_flight),
            ..frame("A", 1_000 + tick * 16, 16.0, 8.0)
        })
        .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(1_000, 1_130),
        1,
        StressPacing::Paced,
    )
    .unwrap();

    let render = &measured.scene_renders[0];
    assert_eq!(render.ticks_not_run, Some(3), "ticks 3, 5 and 6");
    assert_eq!(render.most_frames_in_flight, Some(2));
    let report = measured.report();
    assert!(report.contains("ticks not run         3"), "{report}");
    assert!(report.contains("most frames in flight 2"), "{report}");
}

#[test]
fn each_part_of_the_submissions_the_records_name_is_spread_in_the_parts_order() {
    let records: Vec<FrameRecord> = (0..10u64)
        .map(|index| FrameRecord {
            submission_split: SubmissionSplit {
                wire_ms: Some(1.0 + index as f64 / 10.0),
                pass_building_ms: Some(2.5),
                ..SubmissionSplit::default()
            },
            ..frame("A", 10 + index * 16, 16.0, 8.0)
        })
        .collect();

    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 170),
        1,
        StressPacing::Paced,
    )
    .unwrap();

    let parts: Vec<(&str, f64)> = measured.scene_renders[0]
        .submission_split
        .iter()
        .map(|part| (part.part, part.spread.worst_ms))
        .collect();
    assert_eq!(parts, [("pass building", 2.5), ("wire and hand-off", 1.9)]);
    assert!(
        measured
            .report()
            .contains("      wire and hand-off   1.40 / 1.90 / 1.90"),
        "{}",
        measured.report()
    );
}

#[test]
fn a_part_holding_a_time_that_is_no_time_refuses_the_measurement_by_name() {
    let records = [FrameRecord {
        submission_split: SubmissionSplit {
            wire_ms: Some(-1.0),
            ..SubmissionSplit::default()
        },
        ..frame("A", 10, 16.0, 8.0)
    }];
    let refusal = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 20),
        1,
        StressPacing::Paced,
    )
    .unwrap_err();
    assert!(
        format!("{refusal:#}").contains("wire and hand-off"),
        "{refusal:#}"
    );
}

#[test]
fn a_scene_render_that_stopped_drawing_before_the_window_ended_has_a_gap_to_its_end() {
    let records: Vec<FrameRecord> = (0..10)
        .map(|index| frame("A", 10 + index * 16, 16.0, 8.0))
        .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 500),
        1,
        StressPacing::Paced,
    )
    .unwrap();
    let a = &measured.scene_renders[0];
    assert_eq!(
        a.gaps,
        Some(1),
        "its last frame at 154 ms leaves 346 ms to the window's end"
    );
    assert_eq!(a.frame_period.worst_ms, 346.0);
}

#[test]
fn a_scene_render_that_drew_nothing_in_the_window_is_refused_by_count() {
    let records = vec![frame("A", 10, 16.0, 8.0), frame("A", 26, 16.0, 8.0)];
    let refusal = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 100),
        2,
        StressPacing::Paced,
    )
    .unwrap_err()
    .to_string();
    assert!(
        refusal.contains("1 of the project's 2 Scene Render(s)"),
        "{refusal}"
    );
}

#[test]
fn each_frame_s_line_has_a_column_for_every_heading() {
    let with_a_split = FrameRecord {
        submission_split: SubmissionSplit {
            recording_ms: Some(0.375),
            ..SubmissionSplit::default()
        },
        gpu_ms_of_the_frames_before_the_latest: vec![7.5],
        ..frame("A", 10, 16.0, 8.0)
    };
    let table = each_frame_table(&[&with_a_split]);
    let lines: Vec<&str> = table.lines().collect();
    let headings: Vec<&str> = lines[0].split('\t').collect();
    let columns: Vec<&str> = lines[1].split('\t').collect();
    assert_eq!(headings.len(), columns.len());
    assert_eq!(headings[0], "scene render");
    assert_eq!(*headings.last().unwrap(), "GPU times arrived");
    assert_eq!(
        *columns.last().unwrap(),
        "7.500 8.000",
        "both frames that arrived with this one"
    );
    let recording = headings
        .iter()
        .position(|heading| *heading == "recording")
        .unwrap();
    assert_eq!(columns[recording], "0.375");
    let wire = headings
        .iter()
        .position(|heading| *heading == "wire and hand-off")
        .unwrap();
    assert_eq!(
        columns[wire], "",
        "a part the record leaves out is left blank"
    );
}

/// Two Scene Renders keep their places from run to run, though each run gives their nodes new
/// run ids.
///
/// Mental-revert: keyed by run id, the renders of two runs sort by random ids and a baseline's
/// first Scene Render is compared with either of the next run's.
#[test]
fn scene_renders_are_placed_by_the_order_they_first_drew_never_by_run_id() {
    let mut records = vec![frame("Pzzz", 5, 16.0, 6.0), frame("Paaa", 7, 16.0, 9.0)];
    for index in 1..10u64 {
        records.push(frame("Pzzz", 5 + index * 16, 16.0, 6.0));
        records.push(frame("Paaa", 7 + index * 16, 16.0, 9.0));
    }
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 170),
        2,
        StressPacing::Paced,
    )
    .unwrap();
    let placed: Vec<(usize, f64)> = measured
        .scene_renders
        .iter()
        .map(|render| (render.scene_render, render.gpu_time.median_ms))
        .collect();
    assert_eq!(placed, [(1, 6.0), (2, 9.0)]);
    let written = serde_json::to_string(&measured).unwrap();
    assert!(
        !written.contains("Pzzz") && !written.contains("node_run_id"),
        "{written}"
    );
}

#[test]
fn the_cpu_wait_over_the_gpu_time_is_the_ratio_of_their_medians() {
    let records: Vec<FrameRecord> = (0..10u64)
        .map(|index| frame("A", 10 + index * 16, 16.0, 8.0))
        .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 170),
        1,
        StressPacing::Paced,
    )
    .unwrap();
    assert_eq!(
        measured.scene_renders[0].cpu_wait_over_gpu_time,
        Some(8.5 / 8.0)
    );
}

#[test]
fn the_frame_program_s_rises_are_counted_over_the_frames_naming_an_epoch() {
    let epochs = [
        None,
        Some(1),
        Some(1),
        Some(2),
        Some(2),
        Some(2),
        Some(4),
        Some(4),
    ];
    let records: Vec<FrameRecord> = epochs
        .iter()
        .enumerate()
        .map(|(index, epoch)| FrameRecord {
            frame_program_epoch: *epoch,
            ..frame("A", 10 + index as u64 * 16, 16.0, 8.0)
        })
        .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 170),
        1,
        StressPacing::Paced,
    )
    .unwrap();
    assert_eq!(
        measured.scene_renders[0].frame_program,
        Some(FrameProgramEpochs {
            first_epoch: 1,
            last_epoch: 4,
            rises: 2,
            frames: 7,
        })
    );
    let without_epochs: Vec<FrameRecord> = (0..10u64)
        .map(|index| frame("A", 10 + index * 16, 16.0, 8.0))
        .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &without_epochs,
        &[],
        &window(0, 170),
        1,
        StressPacing::Paced,
    )
    .unwrap();
    assert_eq!(measured.scene_renders[0].frame_program, None);
}

/// The place of each Scene Render is the order it first drew in over the whole run, whatever
/// window the warm-up leaves.
///
/// Mental-revert: placed by the window's frames alone, a window opening between B's and A's
/// frames numbers B first, though A drew first.
#[test]
fn scene_renders_are_placed_by_their_first_frame_of_the_run_not_of_the_window() {
    let mut records = Vec::new();
    for index in 0..20u64 {
        records.push(frame("Pbbb", 1 + index * 16, 16.0, 6.0));
        records.push(frame("Paaa", 5 + index * 16, 16.0, 9.0));
    }
    for window_start_ms in [97, 101] {
        let measured = StressProjectMeasurement::of(
            "a stress",
            None,
            &records,
            &[],
            &window(window_start_ms, 300),
            2,
            StressPacing::Paced,
        )
        .unwrap();
        let placed: Vec<(usize, f64)> = measured
            .scene_renders
            .iter()
            .map(|render| (render.scene_render, render.gpu_time.median_ms))
            .collect();
        assert_eq!(
            placed,
            [(1, 6.0), (2, 9.0)],
            "a window from {window_start_ms} ms"
        );
    }
}

/// Mental-revert: gaps counted past a fixed 24 ms call every frame of an unpaced run slower
/// than that a gap.
#[test]
fn an_unpaced_run_counts_no_gaps_and_a_paced_run_counts_them_past_its_pacing_s_threshold() {
    let records: Vec<FrameRecord> = (0..10u64)
        .map(|index| frame("A", 10 + index * 30, 30.0, 8.0))
        .collect();
    let measured_at = |pacing| {
        StressProjectMeasurement::of("a stress", None, &records, &[], &window(0, 300), 1, pacing)
            .unwrap()
    };
    let paced = measured_at(StressPacing::Paced);
    assert_eq!(paced.pacing, StressPacing::Paced);
    assert_eq!(paced.scene_renders[0].gaps, Some(10));
    assert_eq!(paced.scene_renders[0].gap_threshold_ms, Some(25.0));
    let unpaced = measured_at(StressPacing::Unpaced);
    assert_eq!(unpaced.pacing, StressPacing::Unpaced);
    assert_eq!(unpaced.scene_renders[0].gaps, None);
    assert_eq!(unpaced.scene_renders[0].gap_threshold_ms, None);
    assert!(unpaced.report().contains("gaps   –") || !unpaced.report().contains("gaps over"));
}

/// The CPU's own time on a frame is the frame less what its submission blocked on the GPU, taken
/// frame by frame, so a slower CPU shows even while the GPU time hides it in the whole frame.
///
/// Mental-revert: taken as the difference of the medians, a frame whose wait shrank as its CPU
/// time grew reads as unchanged. Guessed as the least of the time to the answer and of every wait
/// counted, the last frame's own 3 ms are taken for a wait.
#[test]
fn the_cpu_off_the_wait_is_each_frame_s_whole_frame_less_what_its_submission_blocked() {
    // Whole frame, what its submission blocked, submit to answer, every wait counted.
    let records: Vec<FrameRecord> = [
        // Its submission waited 6 ms, and 3 ms were waited elsewhere.
        (10.0, 6.0, 6.0, 9.0),
        (12.0, 2.0, 2.0, 5.0),
        // Answered without waiting, so the 3 ms are the CPU's own, beside 5 ms waited elsewhere.
        (11.0, 0.0, 3.0, 5.0),
    ]
    .iter()
    .enumerate()
    .map(
        |(index, (whole_frame_ms, blocked_ms, submit_to_answer_ms, cpu_wait_ms))| FrameRecord {
            whole_frame_ms: Some(*whole_frame_ms),
            blocked_in_its_submission_ms: Some(*blocked_ms),
            submit_to_answer_ms: Some(*submit_to_answer_ms),
            cpu_wait_ms: Some(*cpu_wait_ms),
            ..frame("A", 10 + index as u64 * 16, 16.0, 6.0)
        },
    )
    .collect();
    let measured = StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 60),
        1,
        StressPacing::Paced,
    )
    .unwrap();
    let off_the_wait = measured.scene_renders[0].cpu_off_the_wait.unwrap();
    assert_eq!(
        (off_the_wait.median_ms, off_the_wait.worst_ms),
        (10.0, 11.0)
    );
}

/// The one Scene Render of a window of three frames, each `as_recorded` changes it.
fn measured_as_recorded(
    as_recorded: impl Fn(FrameRecord) -> FrameRecord,
) -> Result<SceneRenderMeasurement> {
    let records: Vec<FrameRecord> = (0..3)
        .map(|index| as_recorded(frame("A", 10 + index * 16, 16.0, 6.0)))
        .collect();
    Ok(StressProjectMeasurement::of(
        "a stress",
        None,
        &records,
        &[],
        &window(0, 60),
        1,
        StressPacing::Paced,
    )?
    .scene_renders
    .remove(0))
}

/// A version whose records time each frame's submission and not every wait on the GPU is refused
/// as too old, by what its records lack.
///
/// Mental-revert: it is refused for a CPU wait of no values, as though it drew nothing, or its
/// submission's wait is read as every wait.
#[test]
fn a_version_whose_records_do_not_count_every_wait_is_refused_as_too_old() {
    let refused = measured_as_recorded(|frame| FrameRecord {
        cpu_wait_ms: None,
        blocked_in_its_submission_ms: None,
        ..frame
    })
    .unwrap_err()
    .to_string();
    assert!(refused.contains("too old"), "{refused}");
    assert!(refused.contains("host_waits_on_gpu_work_ms"), "{refused}");
}

/// A version whose records do not time a submission's own wait is measured without its CPU time
/// off the wait, never with a guessed one.
#[test]
fn a_version_that_does_not_time_a_submission_s_wait_has_no_cpu_time_off_the_wait() {
    let measured = measured_as_recorded(|frame| FrameRecord {
        blocked_in_its_submission_ms: None,
        ..frame
    })
    .unwrap();
    assert_eq!(measured.cpu_off_the_wait, None);
    assert_eq!(measured.cpu_wait.median_ms, 6.5);
}
