// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use streamlib_runtime_client_contract::local_api_wire_contract::KindOfARecordedRow;

use super::super::StretchAskedFor;
use super::super::tests::{recordings_saved_in, the_show};
use super::*;

fn readings(at_ns: u64, clock: f64, temperature: f64) -> FinishedEventOfARecording {
    FinishedEventOfARecording::GraphicsCard(Box::new(ReadingsOfTheGraphicsCard {
        at_ns,
        figures: vec![
            (FigureOfTheGraphicsCard::Busy, 88.0),
            (FigureOfTheGraphicsCard::Clock, clock),
            (FigureOfTheGraphicsCard::Temperature, temperature),
        ],
    }))
}

/// Fail-without-fix: a recording says nothing of its card, and one made as the card slowed its
/// clock to cool looks like one of a slower project.
#[test]
fn each_figure_of_the_card_is_a_line_and_the_recording_says_its_clock_and_temperature() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let recorder = recordings.recorder_of_the_project("show");
    let started = recordings
        .start_a_recording_of_the_project(the_show("show"), None, None, |_| None)
        .unwrap();
    let now_ns = MediaClock::now().as_nanos() as u64;
    recorder.hold_for_the_recording(|| readings(now_ns, 1905.0, 70.0));
    recorder.hold_for_the_recording(|| readings(now_ns + 1, 1500.0, 83.0));
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();

    let saved = recordings.saved().unwrap();
    let stretch = saved
        .stretch_of(&started.recording_id, StretchAskedFor::default())
        .unwrap();
    let rows: Vec<_> = stretch
        .rows
        .iter()
        .map(|row| (row.name.as_str(), row.kind, row.under))
        .collect();
    assert_eq!(
        rows[1..],
        [
            ("graphics card", KindOfARecordedRow::GraphicsCard, Some(0)),
            (
                "busy, all programs, %",
                KindOfARecordedRow::FigureOfTheGraphicsCard,
                Some(1)
            ),
            (
                "clock, MHz",
                KindOfARecordedRow::FigureOfTheGraphicsCard,
                Some(1)
            ),
            (
                "temperature, °C",
                KindOfARecordedRow::FigureOfTheGraphicsCard,
                Some(1)
            ),
        ]
    );
    assert_eq!(stretch.line_count, 6);
    let listed = saved.list().unwrap();
    assert_eq!(
        listed.recordings[0].ended.as_ref().unwrap().graphics_card,
        Some(GraphicsCardDuringARecording {
            clock_mhz: Some(LowestAndHighestReading {
                lowest: 1500,
                highest: 1905,
            }),
            temperature_celsius: Some(LowestAndHighestReading {
                lowest: 70,
                highest: 83,
            }),
        })
    );
}

/// Takes a while over each reading, and says when it is let go of.
struct ReadsSlowly {
    began_reading: mpsc::Sender<()>,
    let_go_of: Arc<AtomicBool>,
}

impl ReadsTheGraphicsCard for ReadsSlowly {
    fn read(&mut self) -> Vec<(FigureOfTheGraphicsCard, f64)> {
        self.began_reading.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        Vec::new()
    }
}

impl Drop for ReadsSlowly {
    fn drop(&mut self) {
        self.let_go_of.store(true, Ordering::Release);
    }
}

/// Fail-without-fix: a reading under way as the runtime ends is with a driver whose device is being
/// destroyed.
#[test]
fn nothing_reads_the_card_once_its_recording_has_ended() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let (began_reading, it_began) = mpsc::channel();
    let let_go_of = Arc::new(AtomicBool::new(false));
    let started = recordings
        .start_a_recording_of_the_project(
            the_show("show"),
            Some(Box::new(ReadsSlowly {
                began_reading,
                let_go_of: Arc::clone(&let_go_of),
            })),
            None,
            |_| None,
        )
        .unwrap();
    it_began.recv_timeout(Duration::from_secs(10)).unwrap();
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    assert!(let_go_of.load(Ordering::Acquire));
}

struct OnlyKnowsItsMemory;

impl ReadsTheGraphicsCard for OnlyKnowsItsMemory {
    fn read(&mut self) -> Vec<(FigureOfTheGraphicsCard, f64)> {
        vec![(FigureOfTheGraphicsCard::MemoryOfTheRuntime, 1.5)]
    }
}

#[test]
fn a_card_that_gives_one_figure_has_that_line_alone_from_the_recordings_start() {
    let state_directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().unwrap();
    let recordings = recordings_saved_in(state_directory.path());
    let started = recordings
        .start_a_recording_of_the_project(
            the_show("show"),
            Some(Box::new(OnlyKnowsItsMemory)),
            None,
            |_| None,
        )
        .unwrap();
    let saved = recordings.saved().unwrap();
    let given_up_at = Instant::now() + Duration::from_secs(10);
    while saved.list().unwrap().recordings[0]
        .so_far
        .is_none_or(|so_far| so_far.events.recorded == 0)
    {
        assert!(Instant::now() < given_up_at, "no reading was recorded");
        std::thread::sleep(Duration::from_millis(10));
    }
    recordings
        .stop_the_recording(&started.recording_id)
        .unwrap();
    let stretch = saved
        .stretch_of(&started.recording_id, StretchAskedFor::default())
        .unwrap();
    let names: Vec<_> = stretch.rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        ["The Show", "graphics card", "memory, runtime only, GB"]
    );
    assert_eq!(
        saved.list().unwrap().recordings[0]
            .ended
            .as_ref()
            .unwrap()
            .graphics_card,
        None
    );
}
