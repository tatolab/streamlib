// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfASavedRecording, EventsOfASavedRecording,
};

use super::*;

fn a_recording(recording_id: &str) -> SavedRecordingOnTheWire {
    SavedRecordingOnTheWire {
        recording_id: recording_id.to_owned(),
        name: "Before the fix".to_owned(),
        is_kept: true,
        project_id: "show".to_owned(),
        project_name: "Tour\u{1b}[2J".to_owned(),
        comp_name: "main".to_owned(),
        beat: None,
        runtime_version: "1.2.3".to_owned(),
        graphics_device: None,
        began_at_unix_ms: 1_798_600_000_000,
        path: PathBuf::from("/state/recordings/show-1.pftrace"),
        bytes: 48_213,
        ended: Some(EndOfASavedRecording {
            recorded_for_ms: 5012,
            events: Some(EventsOfASavedRecording {
                recorded: 602,
                lost: 0,
            }),
            because: WhyARecordingEndedOnTheWire::Stopped,
        }),
    }
}

#[test]
fn each_recording_is_a_row_with_its_name_project_time_length_and_size() {
    let under_way = SavedRecordingOnTheWire {
        name: "main".to_owned(),
        is_kept: false,
        bytes: 900,
        ended: None,
        ..a_recording("show-2")
    };
    let interrupted = SavedRecordingOnTheWire {
        ended: Some(EndOfASavedRecording {
            recorded_for_ms: 200,
            events: None,
            because: WhyARecordingEndedOnTheWire::Interrupted,
        }),
        ..a_recording("show-3")
    };
    assert_eq!(
        rendered_recordings(
            &ListRecordingsToolResult {
                recordings: vec![under_way, a_recording("show-1"), interrupted],
                limits: RecordingLimits::default(),
            },
            &TimeZone::UTC
        ),
        "\
NAME            PROJECT  BEGAN                LENGTH  SIZE     STATE              RECORDING
main            Tour[2J  2026-12-30 03:06:40          900 B    recording          show-2
Before the fix  Tour[2J  2026-12-30 03:06:40  5.0 s   48.2 kB  kept               show-1
Before the fix  Tour[2J  2026-12-30 03:06:40  0.2 s   48.2 kB  kept, interrupted  show-3
97.3 kB of the 10.0 GB all may take
"
    );
}

#[test]
fn gigabytes_are_read_as_bytes_and_anything_else_is_refused() {
    assert_eq!(bytes_of_a_gigabytes_argument("2.5"), Ok(2_500_000_000));
    assert_eq!(bytes_of_a_gigabytes_argument("0"), Ok(0));
    for refused in ["-1", "inf", "NaN", "ten"] {
        assert!(bytes_of_a_gigabytes_argument(refused).is_err(), "{refused}");
    }
}
