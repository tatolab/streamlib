// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::stress_benchmark::measurement::{FrameProgramEpochs, SceneRenderMeasurement};
use crate::stress_benchmark::pacing::StressPacing;

fn spread(median_ms: f64, p99_ms: f64) -> Spread {
    Spread {
        median_ms,
        p99_ms,
        worst_ms: p99_ms + 1.0,
    }
}

fn scene_render(
    scene_render: usize,
    frame_program: Option<FrameProgramEpochs>,
) -> SceneRenderMeasurement {
    SceneRenderMeasurement {
        scene_render,
        frames: 624,
        frame_period: spread(16.02, 17.18),
        gaps: Some(1),
        gap_threshold_ms: Some(24.0),
        cpu_wait: spread(6.26, 6.41),
        cpu_through_the_submit: spread(0.5, 5.3),
        whole_frame: spread(10.33, 12.0),
        cpu_off_the_wait: spread(4.07, 5.6),
        gpu_time: spread(6.18, 6.3),
        cpu_wait_over_gpu_time: Some(6.26 / 6.18),
        frame_program,
        submission_split: Vec::new(),
    }
}

fn measured(
    stress_project: &str,
    scene_renders: Vec<SceneRenderMeasurement>,
) -> StressProjectMeasurement {
    StressProjectMeasurement {
        stress_project: stress_project.to_owned(),
        pacing: StressPacing::Paced,
        device: Some("NVIDIA GeForce RTX 3090".to_owned()),
        measured_seconds: 10.0,
        scene_renders,
        scene_render_gpu_busy_share: 0.386,
        frames_in_flight: 1,
        inference_overlap: Vec::new(),
        gpu_shared_with: Vec::new(),
    }
}

fn results() -> StressBenchmarkResults {
    let mut results = StressBenchmarkResults::new(MeasuredOn {
        commit: Some("79078b172".to_owned()),
        uncommitted_changes: false,
        build_profile: Some(RuntimeUnitBuildProfile::Release),
        device: Some("NVIDIA GeForce RTX 3090".to_owned()),
        driver: Some("580.95.05".to_owned()),
    });
    results.stress_projects.insert(
        "virtual-set-1080p".to_owned(),
        StressProjectOutcome::Measured(measured(
            "virtual-set-1080p",
            vec![scene_render(
                1,
                Some(FrameProgramEpochs {
                    first_epoch: 2,
                    last_epoch: 2,
                    rises: 0,
                    frames: 624,
                }),
            )],
        )),
    );
    results.stress_projects.insert(
        "two-scene-renders".to_owned(),
        StressProjectOutcome::Measured(measured(
            "two-scene-renders",
            vec![scene_render(1, None), scene_render(2, None)],
        )),
    );
    results.stress_projects.insert(
        "virtual-set-4k".to_owned(),
        StressProjectOutcome::Failed {
            why: "a node cannot start before every Scene Render draws: scene_render: ImportError"
                .to_owned(),
        },
    );
    results
}

/// Mental-revert: the layout the committed baseline has, an array of measurements each keyed
/// by its Scene Renders' run ids, names no commit, profile or driver to compare like with like.
#[test]
fn the_results_record_what_they_were_measured_on_and_key_each_stress_project_by_name() {
    let written: serde_json::Value = serde_json::to_value(results()).unwrap();
    assert_eq!(written["schema_version"], 3);
    assert_eq!(written["commit"], "79078b172");
    assert_eq!(written["uncommitted_changes"], false);
    assert_eq!(written["build_profile"], "release");
    assert_eq!(written["driver"], "580.95.05");
    assert_eq!(written["device"], "NVIDIA GeForce RTX 3090");
    let two = &written["stress_projects"]["two-scene-renders"];
    assert_eq!(two["outcome"], "measured");
    assert_eq!(two["scene_renders"][1]["scene_render"], 2);
    assert_eq!(
        written["stress_projects"]["virtual-set-4k"],
        serde_json::json!({
            "outcome": "failed",
            "why": "a node cannot start before every Scene Render draws: scene_render: ImportError",
        })
    );
    assert_eq!(results().failed(), ["virtual-set-4k"]);
}

/// The unpaced run's frames a second sit beside the paced run's row, so the table shows how
/// fast the engine draws, not only that it keeps its pace.
///
/// Mental-revert: without the unpaced column, every paced scene reads 16 ms and its headroom is
/// hidden.
#[test]
fn the_markdown_summary_has_a_row_for_each_scene_render_and_names_each_failure() {
    let mut results = results();
    let mut unpaced = measured("virtual-set-1080p", vec![scene_render(1, None)]);
    unpaced.pacing = StressPacing::Unpaced;
    unpaced.scene_renders[0].frames = 716;
    unpaced.measured_seconds = 5.0;
    results.unpaced.insert(
        "virtual-set-1080p".to_owned(),
        StressProjectOutcome::Measured(unpaced),
    );
    let summary = results.markdown_summary(&[]);
    assert!(summary.contains("79078b172"), "{summary}");
    assert!(summary.contains("release"), "{summary}");
    assert!(summary.contains("580.95.05"), "{summary}");
    let rows: Vec<&str> = summary
        .lines()
        .filter(|line| line.starts_with("| ") && !line.starts_with("| stress project"))
        .collect();
    assert_eq!(
        rows,
        [
            "| two-scene-renders | 1 | 624 | 16.02 / 17.18 | 6.26 / 6.41 | 1.013 | 10.33 | 4.07 | 6.18 | 1 | 39% | – | – |",
            "| two-scene-renders | 2 | 624 | 16.02 / 17.18 | 6.26 / 6.41 | 1.013 | 10.33 | 4.07 | 6.18 | 1 | 39% | – | – |",
            "| virtual-set-1080p | 1 | 624 | 16.02 / 17.18 | 6.26 / 6.41 | 1.013 | 10.33 | 4.07 | 6.18 | 1 | 39% | 2 → 2, 0 rises | 143.2 |",
        ],
        "{summary}"
    );
    assert!(
        summary.contains("**virtual-set-4k** failed")
            && summary.contains("a node cannot start before every Scene Render draws"),
        "{summary}"
    );
}

#[test]
fn a_build_of_a_debug_unit_is_called_out_in_the_summary() {
    let mut results = results();
    results.measured_on.build_profile = Some(RuntimeUnitBuildProfile::Debug);
    let summary = results.markdown_summary(&[]);
    assert!(summary.contains("not comparable"), "{summary}");
    results.measured_on.build_profile = None;
    assert!(results.markdown_summary(&[]).contains("not comparable"));
}

#[test]
fn the_driver_version_is_the_first_gpu_s_that_nvidia_smi_prints() {
    assert_eq!(
        driver_version_in("580.95.05\n580.95.05\n").as_deref(),
        Some("580.95.05")
    );
    assert_eq!(driver_version_in("\n"), None);
    assert_eq!(driver_version_in(""), None);
}

/// A failure's chain can quote a whole traceback; a comment past 65,536 characters is refused.
///
/// Mental-revert: quoting why whole lets one failed stress project's log refuse the comment.
#[test]
fn a_failure_s_why_is_cut_to_its_end() {
    let long_lines: String = (1..=100)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    let cut = the_end_of(long_lines.trim_end());
    assert!(cut.starts_with('…'), "{cut}");
    assert_eq!(cut.lines().count(), FAILURE_LINES_SHOWN);
    assert!(cut.ends_with("line 100"), "{cut}");
    assert!(!cut.contains("line 80\n"), "{cut}");

    let one_long_line = format!("{}the error", "é".repeat(10_000));
    let cut = the_end_of(&one_long_line);
    assert_eq!(cut.chars().count(), FAILURE_CHARACTERS_SHOWN + 1);
    assert!(cut.starts_with('…') && cut.ends_with("the error"), "{cut}");

    assert_eq!(the_end_of("short"), "short");
}

#[test]
fn the_summary_is_cut_below_a_comment_s_limit_naming_where_the_rest_is() {
    let mut results = results();
    for index in 0..40 {
        results.stress_projects.insert(
            format!("failed-{index}"),
            StressProjectOutcome::Failed {
                why: "x".repeat(10_000),
            },
        );
    }
    let summary = results.markdown_summary(&[]);
    assert!(
        summary.chars().count() <= SUMMARY_CHARACTERS_AT_MOST,
        "{}",
        summary.chars().count()
    );
    assert!(
        summary.contains("the stress-benchmark artifact"),
        "{}",
        &summary[summary.len() - 300..]
    );
    let short = results_summary_of_a_short_run();
    assert!(!short.contains("the stress-benchmark artifact"), "{short}");
}

fn results_summary_of_a_short_run() -> String {
    results().markdown_summary(&[])
}

/// Mental-revert: a cut that lands inside a failure's text block leaves the block open, and the
/// pointer to the artifact renders as part of the quoted failure.
#[test]
fn a_summary_cut_inside_a_text_block_closes_the_block_before_naming_where_the_rest_is() {
    let mut results = results();
    for index in 0..40 {
        results.stress_projects.insert(
            format!("failed-{index}"),
            StressProjectOutcome::Failed {
                why: "x".repeat(10_000),
            },
        );
    }
    let summary = results.markdown_summary(&[]);
    let (kept, pointer) = summary
        .rsplit_once("\n\n… The summary is cut here")
        .expect("the summary is cut");
    assert!(
        pointer.contains("the stress-benchmark artifact"),
        "{pointer}"
    );
    let fences = kept.lines().filter(|line| line.starts_with("```")).count();
    assert_eq!(fences % 2, 0, "{}", &kept[kept.len() - 200..]);
    assert!(
        kept.ends_with("x\n```"),
        "the cut lands inside a block, which is closed: {}",
        &kept[kept.len() - 200..]
    );
    assert!(summary.chars().count() <= SUMMARY_CHARACTERS_AT_MOST);
}

/// A failure's text quoting a fence line stays inside its block: the block's fence is longer
/// than any run of backticks the text holds.
///
/// Mental-revert: under a fixed three-backtick fence, a line of three backticks in the text
/// closes the block, and the rest of the comment renders inside the block the template's
/// closing fence opens.
#[test]
fn a_failure_quoting_a_fence_line_stays_inside_its_block() {
    let mut results = results();
    results.stress_projects.insert(
        "virtual-set-4k".to_owned(),
        StressProjectOutcome::Failed {
            why: "RuntimeError: before\n```\nafter ``````".to_owned(),
        },
    );
    let summary = results.markdown_summary(&[]);
    let lines: Vec<&str> = summary.lines().collect();
    let before = lines
        .iter()
        .position(|line| line.contains("RuntimeError: before"))
        .unwrap();
    let opening = lines[before - 1];
    assert_eq!(opening, "```````text", "{summary}");
    assert_eq!(lines[before + 1], "```");
    assert_eq!(lines[before + 2], "after ``````");
    assert_eq!(lines[before + 3], "```````", "{summary}");
}

/// Mental-revert: closing a cut block with three backticks leaves a longer fence open.
#[test]
fn a_summary_cut_inside_a_long_fenced_block_closes_it_with_its_own_fence() {
    let mut results = results();
    for index in 0..40 {
        results.stress_projects.insert(
            format!("failed-{index}"),
            StressProjectOutcome::Failed {
                why: format!("{}\n```", "x".repeat(10_000)),
            },
        );
    }
    let summary = results.markdown_summary(&[]);
    let (kept, _) = summary
        .rsplit_once("\n\n… The summary is cut here")
        .expect("the summary is cut");
    assert!(kept.ends_with("x\n````"), "{}", &kept[kept.len() - 200..]);
}

/// Mental-revert: a measurement on a shared GPU reads as the engine's own speed.
#[test]
fn a_stress_project_measured_on_a_shared_gpu_is_named_under_the_table() {
    let mut results = results();
    if let Some(StressProjectOutcome::Measured(measurement)) =
        results.stress_projects.get_mut("virtual-set-1080p")
    {
        measurement.gpu_shared_with = vec!["chrome (pid 7) at 31% GPU utilization".to_owned()];
    }
    let summary = results.markdown_summary(&[]);
    assert!(
        summary.contains(
            "- virtual-set-1080p was measured on a GPU shared with chrome (pid 7) at 31% GPU utilization."
        ),
        "{summary}"
    );
}

/// A stress project's unpaced run that failed says why under the table, as its column only
/// shows a dash.
///
/// Mental-revert: an unpaced failure leaves a dash and no reason anywhere in the summary.
#[test]
fn an_unpaced_run_that_failed_is_named_with_why_under_the_table() {
    let mut results = results();
    results.unpaced.insert(
        "virtual-set-1080p".to_owned(),
        StressProjectOutcome::Failed {
            why: "0 of 1 Scene Render(s) drew within 120s\nthe end of the log".to_owned(),
        },
    );
    let summary = results.markdown_summary(&[]);
    assert!(
        summary.contains(
            "- virtual-set-1080p's unpaced run failed: 0 of 1 Scene Render(s) drew within 120s"
        ),
        "{summary}"
    );
}

/// A paced run after a stress project's first that failed fails the run as the first would,
/// gate or no gate, and its why is under the table.
///
/// Mental-revert: only each stress project's first run is read, so `--runs 3` with a failed
/// second run exits as a success.
#[test]
fn a_later_paced_run_that_failed_fails_the_run_and_is_named() {
    let mut results = results();
    results.stress_projects.remove("virtual-set-4k");
    assert!(results.failed().is_empty());
    results.more_runs.insert(
        "virtual-set-1080p".to_owned(),
        vec![
            StressProjectOutcome::Measured(measured(
                "virtual-set-1080p",
                vec![scene_render(1, None)],
            )),
            StressProjectOutcome::Failed {
                why: "the project failed while it was measured".to_owned(),
            },
        ],
    );
    assert_eq!(results.failed(), ["virtual-set-1080p"]);
    let summary = results.markdown_summary(&[]);
    assert!(
        summary.contains("- **virtual-set-1080p** run 3 failed; the end of why:"),
        "{summary}"
    );
}
