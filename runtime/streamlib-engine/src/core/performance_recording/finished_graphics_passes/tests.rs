// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;
use std::sync::Arc;

use streamlib_runtime_client_contract::local_api_wire_contract::{
    StopRecordingToolResult, WorkOfAGraphicsPass,
};
use uuid::Uuid;

use super::{
    QueueARecordedPassRanOn, ReadsTheGraphicsWorkItTimedForARecording, SubmissionForARun,
    WhenGraphicsPassesRan, WhetherTheCardTimesASubmission,
};
use crate::core::context::{ProjectClock, ProjectClockSpec};
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::PerformanceRecordingsOfThisRuntime;
use crate::core::performance_recording::tests::{
    SliceOfAFile, recordings_saved_in, slices_of_the_file_at, the_show,
};
use std::time::Duration;

const A_MILLISECOND_NS: u64 = 1_000_000;

/// The passes `named`, the first beginning `began_after_ms` after `epoch_ns` and each finishing the
/// milliseconds stated with it after the one before.
fn passes_that_ran<'names>(
    queue: QueueARecordedPassRanOn,
    epoch_ns: u64,
    began_after_ms: u64,
    named: &[(&'names str, u64)],
) -> WhenGraphicsPassesRan<'names> {
    let mut at_ns = epoch_ns + began_after_ms * A_MILLISECOND_NS;
    let mut started_then_finished_at_ns = vec![at_ns];
    for (_, lasts_ms) in named {
        at_ns += lasts_ms * A_MILLISECOND_NS;
        started_then_finished_at_ns.push(at_ns);
    }
    WhenGraphicsPassesRan {
        queue,
        names: named.iter().map(|(name, _)| (*name).into()).collect(),
        what_each_draws: Vec::new(),
        started_then_finished_at_ns,
        clocks_off_by_at_most_ns: 1_500,
        work_counted: Vec::new(),
        meshes_counted: Vec::new(),
        numbers_told: Vec::new(),
    }
}

/// A recording saved by `recordings` of a node "render" that ran once, on tick 7, and submitted
/// `submissions` in it, each made of the moment the recording was under way.
fn a_recording_of_a_node_submitting(
    recordings: &PerformanceRecordingsOfThisRuntime,
    submissions: impl FnOnce(u64) -> Vec<WhenGraphicsPassesRan<'static>>,
) -> StopRecordingToolResult {
    let recorder = recordings.recorder_of_the_project("show");
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    recorder.tell_the_helpers_reading(&project_clock);
    let row = recorder.row_of_the_node(&"render-1".into(), Some(Uuid::new_v4()), "render");
    assert!(
        recorder
            .run_graphics_work_is_for("render-1", Some(7))
            .is_some_and(|run| !run.is_recorded()),
        "a project not recorded keeps no pass"
    );
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let now_ns = MediaClock::now().as_nanos() as u64;
    recorder.record_a_run_of_the_node(Some(row), &project_clock, || ());
    let its_run = recorder
        .run_graphics_work_is_for("render-1", Some(7))
        .expect("the project is recorded");
    for ran in submissions(now_ns) {
        its_run
            .clone()
            .about_to_submit()
            .submitted(WhetherTheCardTimesASubmission::ItDoes)
            .record_its_passes(&ran);
    }
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap()
}

fn on_the_track<'slices>(
    slices: &'slices [SliceOfAFile],
    name: &str,
) -> Vec<&'slices SliceOfAFile> {
    slices
        .iter()
        .filter(|slice| slice.track_name == name)
        .collect()
}

#[test]
fn each_pass_is_a_slice_on_its_queues_track_with_the_tick_that_submitted_it() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = a_recording_of_a_node_submitting(&recordings, |now_ns| {
        vec![
            passes_that_ran(
                QueueARecordedPassRanOn::Graphics,
                now_ns,
                1,
                &[("shadows", 2), ("lighting", 5)],
            ),
            passes_that_ran(
                QueueARecordedPassRanOn::Compute,
                now_ns,
                1,
                &[("particles", 3)],
            ),
        ]
    });

    let slices = slices_of_the_file_at(&saved.path);
    let on_the_card = on_the_track(&slices, "graphics card");
    assert_eq!(
        on_the_card
            .iter()
            .map(|pass| (pass.name.as_str(), pass.lasts_ns))
            .collect::<Vec<_>>(),
        [
            ("shadows", 2 * A_MILLISECOND_NS),
            ("lighting", 5 * A_MILLISECOND_NS)
        ]
    );
    assert_eq!(on_the_card[0].under_the_track.as_deref(), Some("render"));
    let on_the_compute_queue = on_the_track(&slices, "graphics card, compute queue");
    assert_eq!(on_the_compute_queue.len(), 1);
    for pass in on_the_card.iter().chain(&on_the_compute_queue) {
        assert_eq!(pass.fact("tick"), Some("7"), "{pass:?}");
        assert_eq!(pass.fact("tick_counts"), Some("beat"), "{pass:?}");
    }
    assert_eq!(
        slices
            .last()
            .unwrap()
            .fact("graphics_clock_off_by_at_most_ns"),
        Some("1500")
    );
}

#[test]
fn a_pass_begins_no_earlier_than_the_one_before_it_on_the_track_finished() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = a_recording_of_a_node_submitting(&recordings, |now_ns| {
        [1, 3]
            .map(|began_after_ms| {
                passes_that_ran(
                    QueueARecordedPassRanOn::Graphics,
                    now_ns,
                    began_after_ms,
                    &[("lighting", 4)],
                )
            })
            .to_vec()
    });
    let slices = slices_of_the_file_at(&saved.path);
    let passes: Vec<_> = on_the_track(&slices, "graphics card")
        .iter()
        .map(|pass| (pass.lasts_ns, pass.fact("moved_by_at_most_ns")))
        .collect();
    assert_eq!(
        passes,
        [
            (4 * A_MILLISECOND_NS, None),
            (2 * A_MILLISECOND_NS, Some("2000000"))
        ]
    );
}

#[test]
fn a_submission_read_after_a_later_one_keeps_its_own_time() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = a_recording_of_a_node_submitting(&recordings, |now_ns| {
        [("later", 10, 4), ("earlier", 1, 5), ("overlapping", 7, 9)]
            .map(|(name, began_after_ms, lasts_ms)| {
                passes_that_ran(
                    QueueARecordedPassRanOn::Graphics,
                    now_ns,
                    began_after_ms,
                    &[(name, lasts_ms)],
                )
            })
            .to_vec()
    });
    let slices = slices_of_the_file_at(&saved.path);
    let lasted: Vec<_> = on_the_track(&slices, "graphics card")
        .iter()
        .map(|pass| (pass.name.as_str(), pass.lasts_ns))
        .collect();
    assert_eq!(
        lasted,
        [
            ("later", 4 * A_MILLISECOND_NS),
            ("earlier", 5 * A_MILLISECOND_NS),
            ("overlapping", 3 * A_MILLISECOND_NS - 1)
        ]
    );
}

#[test]
fn a_recording_that_ends_waits_for_the_last_passes_and_counts_lost_those_that_never_come() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render-1".into(), None, "render");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let now_ns = MediaClock::now().as_nanos() as u64;
    let its_run = recorder
        .run_graphics_work_is_for("render-1", None)
        .expect("the project is recorded");
    let submission = || its_run.clone().about_to_submit();
    let read_late = submission().submitted(WhetherTheCardTimesASubmission::ItDoes);
    let read_after_the_end = submission().submitted(WhetherTheCardTimesASubmission::ItDoes);
    drop(submission().submitted(WhetherTheCardTimesASubmission::ItDoes));
    drop(submission().submitted(WhetherTheCardTimesASubmission::ThereIsNothingToTime));
    drop(submission());
    let saved = std::thread::scope(|scope| {
        scope.spawn(|| {
            while recorder.a_recording_is_under_way() {
                std::thread::yield_now();
            }
            read_late.record_its_passes(&passes_that_ran(
                QueueARecordedPassRanOn::Graphics,
                now_ns,
                1,
                &[("lighting", 2)],
            ));
        });
        recordings
            .stop_the_recording(&started.recording_id)
            .unwrap()
    });
    drop(read_after_the_end);
    assert_eq!(
        (saved.events_recorded, saved.events_lost),
        (1, 2),
        "lost: the one that failed and the one still running, not those with nothing to read"
    );
    assert!(
        !its_run.about_to_submit().made_for.is_recorded(),
        "one made after the end is none of the recording"
    );
}

#[test]
fn a_recording_with_no_pass_states_nothing_of_the_cards_clock() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = a_recording_of_a_node_submitting(&recordings, |_| Vec::new());
    let slices = slices_of_the_file_at(&saved.path);
    assert_eq!(on_the_track(&slices, "render").len(), 1);
    assert_eq!(on_the_track(&slices, "graphics card").len(), 0);
    assert_eq!(
        slices
            .last()
            .unwrap()
            .fact("graphics_clock_off_by_at_most_ns"),
        None
    );
}

#[test]
fn a_pass_the_card_tells_no_time_of_its_own_joins_the_one_before_it() {
    let bars = passes_that_ran(
        QueueARecordedPassRanOn::Graphics,
        0,
        1,
        &[("shadows", 2), ("lighting", 0), ("glow", 1)],
    )
    .as_bars();
    assert_eq!(
        bars.iter()
            .map(|bar| (bar.name.as_str(), bar.began_at_ns, bar.elapsed_ns))
            .collect::<Vec<_>>(),
        [
            ("shadows, lighting", A_MILLISECOND_NS, 2 * A_MILLISECOND_NS),
            ("glow", 3 * A_MILLISECOND_NS, A_MILLISECOND_NS)
        ]
    );
}

#[test]
#[ignore = "reads a recording with Perfetto's trace_processor_shell, which TATOLAB_TRACE_PROCESSOR_SHELL names"]
fn a_pass_is_under_its_node_in_perfettos_reader_and_is_no_run_of_it() {
    let trace_processor =
        PathBuf::from(std::env::var_os("TATOLAB_TRACE_PROCESSOR_SHELL").expect("names a program"));
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = PerformanceRecordingsOfThisRuntime::default();
    recordings
        .save_each_in(state_directory.path().to_path_buf(), Ok(trace_processor))
        .unwrap();
    let recording = a_recording_of_a_node_submitting(&recordings, |now_ns| {
        vec![passes_that_ran(
            QueueARecordedPassRanOn::Graphics,
            now_ns,
            1,
            &[("shadows", 2), ("lighting", 5)],
        )]
    })
    .recording_id;
    let saved = recordings.saved().unwrap();
    assert_eq!(
        saved
            .runs_recorded(&recording, None, None, None)
            .unwrap()
            .runs
            .len(),
        1
    );
    let passes = saved
        .query(
            &recording,
            "SELECT slice.name, node_track.name FROM slice \
             JOIN track ON slice.track_id = track.id \
             JOIN track AS node_track ON track.parent_id = node_track.id \
             WHERE track.name = 'graphics card' ORDER BY slice.ts",
            None,
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(passes.rows).unwrap(),
        serde_json::json!([["shadows", "render"], ["lighting", "render"]])
    );
}

/// A device that is handed `submission` only after it was first asked to read what it timed.
struct HandedASubmissionAsTheRecordingEnds {
    submission: parking_lot::Mutex<Option<SubmissionForARun>>,
    was_asked: std::sync::atomic::AtomicBool,
}

impl ReadsTheGraphicsWorkItTimedForARecording for HandedASubmissionAsTheRecordingEnds {
    fn read_what_completes_within(&self, _at_most: Duration) {
        if self
            .was_asked
            .swap(true, std::sync::atomic::Ordering::Relaxed)
            && let Some(submission) = self.submission.lock().take()
        {
            submission.record_its_passes(&passes_that_ran(
                QueueARecordedPassRanOn::Graphics,
                MediaClock::now().as_nanos() as u64,
                0,
                &[("texture upload", 1)],
            ));
        }
    }
}

/// Fail-without-fix: a submission handed to the card as the recording ends is counted lost though
/// it finished at once.
#[test]
fn a_submission_made_as_the_recording_ends_is_read_once_the_card_has_it() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render-1".into(), None, "render");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let device = Arc::new(HandedASubmissionAsTheRecordingEnds {
        submission: parking_lot::Mutex::default(),
        was_asked: false.into(),
    });
    let submission = recorder
        .run_graphics_work_is_for("render-1", None)
        .unwrap()
        .about_to_submit_timed_by(&Arc::downgrade(&device))
        .unwrap()
        .submitted(WhetherTheCardTimesASubmission::ItDoes);
    *device.submission.lock() = Some(submission);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert_eq!((saved.events_recorded, saved.events_lost), (1, 0));
}

#[test]
fn passes_the_card_timed_as_one_did_the_work_of_both() {
    let work = |triangles, picture_width| WorkOfAGraphicsPass {
        draws: Some(1),
        triangles: Some(triangles),
        picture_width: Some(picture_width),
        ..WorkOfAGraphicsPass::default()
    };
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let saved = a_recording_of_a_node_submitting(&recordings, |now_ns| {
        let mut ran = passes_that_ran(
            QueueARecordedPassRanOn::Graphics,
            now_ns,
            1,
            &[
                ("sky", 2),
                ("lighting", 0),
                ("bloom", 3),
                ("glare", 0),
                ("grain", 0),
            ],
        );
        ran.work_counted = [(2, 64), (5, 64), (1, 64), (1, 32), (1, 64)]
            .map(|(triangles, picture_width)| work(triangles, picture_width))
            .to_vec();
        vec![ran]
    });
    let slices = slices_of_the_file_at(&saved.path);
    let counted: Vec<_> = on_the_track(&slices, "graphics card")
        .iter()
        .map(|pass| {
            (
                pass.name.as_str(),
                pass.fact("triangles"),
                pass.fact("picture_width"),
            )
        })
        .collect();
    assert_eq!(
        counted,
        [
            ("sky, lighting", Some("7"), Some("64")),
            ("bloom, glare, grain", Some("3"), None),
        ]
    );
}

/// What the work of `one` and of `other` say of the structure they traced rays through, taken as one.
fn placed_in_the_structure_of_both(
    one: &WorkOfAGraphicsPass,
    other: &WorkOfAGraphicsPass,
) -> Option<u64> {
    let both = super::work_of_both(one, other);
    assert_eq!(both, super::work_of_both(other, one));
    both.structure_placings
}

#[test]
fn passes_taken_as_one_say_what_they_traced_through_only_where_it_is_the_same() {
    let traced_through = |structure_placings| WorkOfAGraphicsPass {
        rays_traced: Some(64),
        structure_placings,
        ..WorkOfAGraphicsPass::default()
    };
    let [one, other] = [Some(3), Some(4)].map(traced_through);
    assert_eq!(placed_in_the_structure_of_both(&one, &one), Some(3));
    assert_eq!(placed_in_the_structure_of_both(&one, &other), None);
    assert_eq!(
        placed_in_the_structure_of_both(&one, &traced_through(None)),
        None
    );
    let traced_none = WorkOfAGraphicsPass::default();
    assert_eq!(placed_in_the_structure_of_both(&one, &traced_none), Some(3));
}

#[test]
fn passes_the_card_timed_as_one_drew_what_both_did_whatever_it_is_called() {
    assert_eq!(
        &*super::both_arrays_as_one(r#"["a]"]"#, r#"["[b","c"]"#),
        r#"["a]","[b","c"]"#
    );
}
