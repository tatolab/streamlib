// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::render_score::StillScore;

fn repository_suite() -> ReferenceSuite {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    ReferenceSuite::read(&root.join(DEFAULT_SUITE_MANIFEST)).unwrap()
}

#[test]
fn the_repositorys_suite_credits_every_scene_and_frames_every_fetched_one() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let suite = repository_suite();

    assert!(
        suite.scenes.len() >= 5,
        "the suite holds the virtual set, the MaterialX scene and at least three more scenes"
    );
    for scene in &suite.scenes {
        let credit = &scene.credit;
        for (what, text) in [
            ("title", &credit.title),
            ("notice", &credit.notice),
            ("source", &credit.source),
            ("license", &credit.license),
        ] {
            assert!(!text.trim().is_empty(), "{} has no {what}", scene.name);
        }
        let license = credit.license.to_ascii_lowercase();
        let non_commercial = license.contains("noncommercial")
            || license.contains("non-commercial")
            || license
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| word == "nc");
        assert!(
            !non_commercial,
            "{} is under a non-commercial license: {}",
            scene.name, credit.license
        );
        assert!(
            root.join(&scene.references).is_file(),
            "{}'s reference manifest {} is not in the tree",
            scene.name,
            scene.references
        );
        match &scene.wrap {
            Some(wrap) => {
                assert!(
                    !scene.fetch.is_empty(),
                    "{} is wrapped but fetches nothing",
                    scene.name
                );
                assert!(
                    scene.shots.len() >= 2,
                    "{} has fewer than two shots",
                    scene.name
                );
                if let Some(environment) = wrap
                    .environment
                    .as_ref()
                    .filter(|environment| !environment.in_scene)
                {
                    assert!(
                        root.join(&environment.texture).is_file(),
                        "{}'s environment {} is not in the tree",
                        scene.name,
                        environment.texture
                    );
                }
            }
            None => {
                let in_tree = scene.scene.as_deref().unwrap_or_default();
                assert!(
                    root.join(in_tree).is_file(),
                    "{} is neither fetched nor in the tree at {in_tree:?}",
                    scene.name
                );
            }
        }
    }
}

#[test]
fn a_scene_is_found_by_name_and_an_unknown_name_lists_the_suites() {
    let suite = repository_suite();

    assert_eq!(suite.scene("virtual-set").unwrap().name, "virtual-set");
    let refusal = suite.scene("sponza").unwrap_err().to_string();
    assert!(refusal.contains("virtual-set"), "{refusal}");
}

fn graded_report(frame_times_ms: Option<&[f64]>) -> RenderScoreReport {
    graded_report_on(frame_times_ms, ProjectBeat::DEFAULT)
}

/// A graded report whose run, on `beat`, took `frame_times_ms`.
fn graded_report_on(frame_times_ms: Option<&[f64]>, beat: ProjectBeat) -> RenderScoreReport {
    let still = |shot: &str, against: &str, flip: f64| StillScore {
        shot: shot.to_owned(),
        against: against.to_owned(),
        flip,
        ssim: 0.8,
        lpips: Some(0.2),
    };
    RenderScoreReport {
        reference_set_manifest_sha256: String::new(),
        width: 1280,
        height: 720,
        stills: vec![
            still("board", "cycles", 0.2),
            still("board", "eevee", 0.9),
            still("kings", "cycles", 0.4),
            still("kings", "eevee", 0.9),
        ],
        moving_clip: None,
        frame_times: frame_times_ms.map(|times| FrameTimeSpread::of(times, beat).unwrap()),
        node_timings: Vec::new(),
    }
}

#[test]
fn a_graded_scene_reports_its_means_against_cycles_and_says_when_it_misses_its_beat() {
    let suite = repository_suite();
    let scene = &suite.scenes[0];

    let slow = SuiteRow::graded(scene, &graded_report(Some(&[65.0; 300])));
    let fast = SuiteRow::graded(scene, &graded_report(Some(&[14.0; 300])));

    assert_eq!(slow.outcome, SceneOutcome::Graded);
    assert!((slow.flip_against_cycles.unwrap() - 0.3).abs() < 1e-9);
    assert!((slow.lpips_against_cycles.unwrap() - 0.2).abs() < 1e-9);
    assert_eq!(slow.stills_graded, 4);
    assert_eq!(slow.holds_its_beat, Some(false));
    assert!(
        slow.reason
            .as_deref()
            .unwrap()
            .contains("15.4 fps on screen"),
        "{:?}",
        slow.reason
    );
    assert_eq!(fast.holds_its_beat, Some(true));
    assert_eq!(fast.reason, None);
}

#[test]
fn a_scene_whose_median_frame_fits_but_whose_slow_frames_drag_the_screen_below_its_beat_misses_it()
{
    let suite = repository_suite();
    let half_fast_half_slow: Vec<f64> = [14.0; 150].into_iter().chain([30.0; 150]).collect();

    let row = SuiteRow::graded(&suite.scenes[0], &graded_report(Some(&half_fast_half_slow)));

    assert_eq!(row.frame_times.unwrap().percentiles.median_ms, 14.0);
    assert_eq!(row.holds_its_beat, Some(false));
    assert!(
        row.reason
            .as_deref()
            .unwrap()
            .contains("42.9 fps on screen"),
        "{:?}",
        row.reason
    );
}

/// Scene Render draws once on each tick of the 60/1 beat, so a scene whose every frame fits a
/// tick holds its beat exactly, and one whose frames now and then run past a tick misses it.
///
/// Mental-revert: on a 16 ms interval, frames of 16.5 ms now and then still read as holding it.
#[test]
fn a_scene_holds_its_beat_only_while_every_frame_fits_a_tick_of_it() {
    let suite = repository_suite();
    let every_frame_fits: Vec<f64> = [15.0; 300].to_vec();
    let some_frames_run_past: Vec<f64> = [15.0; 270].into_iter().chain([20.0; 30]).collect();

    let fits = SuiteRow::graded(&suite.scenes[0], &graded_report(Some(&every_frame_fits)));
    let runs_past = SuiteRow::graded(
        &suite.scenes[0],
        &graded_report(Some(&some_frames_run_past)),
    );

    assert_eq!(fits.holds_its_beat, Some(true));
    assert_eq!(runs_past.holds_its_beat, Some(false));
}

/// A run on a 30/1 beat whose every frame fits a tick of it holds its beat, though it never
/// reaches 60 fps; one whose frames take longer than that tick misses it, and says the beat.
///
/// Fail-without-fix: graded against 60 fps, the run that holds its 30/1 beat reads as below it.
#[test]
fn a_run_on_a_slower_beat_that_holds_it_is_graded_as_holding_its_beat() {
    let suite = repository_suite();
    let thirty_a_second = ProjectBeat::new(30, 1).unwrap();

    let holds = SuiteRow::graded(
        &suite.scenes[0],
        &graded_report_on(Some(&[25.0; 300]), thirty_a_second),
    );
    let misses = SuiteRow::graded(
        &suite.scenes[0],
        &graded_report_on(Some(&[40.0; 300]), thirty_a_second),
    );

    assert_eq!(holds.holds_its_beat, Some(true));
    assert_eq!(holds.reason, None);
    assert_eq!(misses.holds_its_beat, Some(false));
    assert!(
        misses
            .reason
            .as_deref()
            .unwrap()
            .starts_with("below its beat of 30.0 fps: 25.0 fps on screen"),
        "{:?}",
        misses.reason
    );
}

#[test]
fn the_suite_summary_keeps_a_refused_scene_with_its_reason() {
    let suite = repository_suite();
    let rows = vec![
        SuiteRow::graded(&suite.scenes[0], &graded_report(Some(&[14.0; 300]))),
        SuiteRow::without_grades(
            &suite.scenes[1],
            SceneOutcome::Refused,
            "the scene has 2829226 triangles, more than the 2000000 the Scene Render draws",
        ),
    ];

    let summary = suite_summary(&rows);

    assert!(summary.contains("graded"), "{summary}");
    assert!(summary.contains("refused"), "{summary}");
    assert!(summary.contains("2829226 triangles"), "{summary}");
    assert!(summary.contains(&suite.scenes[1].name), "{summary}");
}

/// A capture whose `beat.txt` names no beat is that scene's failure alone: the scene reads as
/// not graded, with the reason, and the suite goes on to the scenes after it and writes its
/// report.
///
/// Fail-without-fix: the bad beat ends the whole suite with an error, later scenes ungraded and
/// no `suite.json` written.
#[test]
fn a_capture_naming_no_beat_leaves_its_scene_not_graded_and_the_suite_goes_on() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let suite = repository_suite();
    let captures = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let reference_cache = tempfile::tempdir().unwrap();
    let first_scene_captures = captures.path().join(&suite.scenes[0].name);
    std::fs::create_dir_all(&first_scene_captures).unwrap();
    std::fs::write(first_scene_captures.join("beat.txt"), "0/1").unwrap();
    let second_scene_captures = captures.path().join(&suite.scenes[1].name);
    std::fs::create_dir_all(&second_scene_captures).unwrap();
    std::fs::write(
        second_scene_captures.join("refused.txt"),
        "the scene draws too many triangles",
    )
    .unwrap();

    let rows = grade_the_suite(
        &root,
        &root.join(DEFAULT_SUITE_MANIFEST),
        captures.path(),
        out.path(),
        reference_cache.path(),
        true,
        ProjectBeat::DEFAULT,
    )
    .expect("one scene's bad beat does not end the suite");

    assert_eq!(rows.len(), suite.scenes.len());
    assert_eq!(rows[0].outcome, SceneOutcome::NotGraded);
    assert!(
        rows[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("reading the beat in"),
        "{:?}",
        rows[0].reason
    );
    assert_eq!(rows[1].outcome, SceneOutcome::Refused);
    assert!(out.path().join("suite.json").is_file());
}

/// On a 144/1 beat, a run whose every frame fits its tick holds its beat over any number of
/// frames, though the tick it ends on lands on a whole nanosecond rounded up from the exact
/// time; a run a frame a second slower misses it.
///
/// Fail-without-fix: over 300 frames, the nanosecond the last tick rounds up by puts the mean
/// past the period, and the run that fits every tick reads as missing its beat.
#[test]
fn a_run_that_fits_every_tick_holds_its_beat_through_the_rounding_of_its_last_tick() {
    let suite = repository_suite();
    let a_hundred_forty_four_a_second = ProjectBeat::new(144, 1).unwrap();

    for frame_count in [288, 300, 301, 1000] {
        let holds = SuiteRow::graded(
            &suite.scenes[0],
            &graded_report_on(Some(&vec![1.0; frame_count]), a_hundred_forty_four_a_second),
        );
        assert_eq!(
            holds.holds_its_beat,
            Some(true),
            "{frame_count} frames of 1 ms: {:?}",
            holds.frame_times
        );
    }
    let a_frame_a_second_slower: Vec<f64> = [1.0; 143].into_iter().chain([7.5]).collect();
    let misses = SuiteRow::graded(
        &suite.scenes[0],
        &graded_report_on(
            Some(&a_frame_a_second_slower),
            a_hundred_forty_four_a_second,
        ),
    );
    assert_eq!(misses.holds_its_beat, Some(false));
}
