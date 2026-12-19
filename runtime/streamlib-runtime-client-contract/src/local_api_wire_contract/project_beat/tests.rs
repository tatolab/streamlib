// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const NTSC: ProjectBeat = match ProjectBeat::new(60_000, 1_001) {
    Some(beat) => beat,
    None => panic!("60000/1001 is a beat"),
};

#[test]
fn a_beat_names_neither_zero_frames_nor_zero_seconds() {
    assert_eq!(ProjectBeat::new(0, 1), None);
    assert_eq!(ProjectBeat::new(60, 0), None);
    assert_eq!(ProjectBeat::default(), ProjectBeat::new(60, 1).unwrap());
}

#[test]
fn a_tick_falls_at_its_exact_moment_rounded_up_to_a_nanosecond() {
    let sixty = ProjectBeat::DEFAULT;
    assert_eq!(sixty.pace_ns_of_tick(0), 0);
    assert_eq!(sixty.pace_ns_of_tick(1), 16_666_667);
    assert_eq!(sixty.pace_ns_of_tick(3), 50_000_000);
    assert_eq!(sixty.pace_ns_of_tick(60), 1_000_000_000);
    assert_eq!(sixty.pace_ns_of_tick(-1), -16_666_666);
}

#[test]
fn a_beat_never_drifts_from_its_rate_however_long_it_runs() {
    // Ten minutes and an hour of 60000/1001: a tick is never more than a
    // nanosecond off its exact moment, where summed rounded periods would be
    // off by the rounding times the ticks.
    for minutes in [10_i64, 60] {
        let ticks = minutes * 60 * 60_000 / 1_001;
        let exact_ns = i128::from(ticks) * 1_000_000_000 * 1_001 / 60_000;
        let placed_ns = i128::from(NTSC.pace_ns_of_tick(ticks));
        assert!(
            (0..=1).contains(&(placed_ns - exact_ns)),
            "after {minutes} minutes tick {ticks} fell at {placed_ns}, its exact moment at {exact_ns}"
        );
        let summed_ns = i128::from(ticks) * i128::from(NTSC.period_ns_rounded());
        assert_ne!(summed_ns, placed_ns, "the test must tell the two apart");
    }
}

#[test]
fn the_tick_at_a_moment_is_the_last_one_fallen_by_it() {
    let sixty = ProjectBeat::DEFAULT;
    assert_eq!(sixty.tick_at(0).index, 0);
    assert_eq!(sixty.tick_at(16_666_666).index, 0);
    assert_eq!(sixty.tick_at(16_666_667).index, 1);
    assert_eq!(sixty.tick_at(16_666_667).pace_ns, 16_666_667);
    assert_eq!(sixty.tick_at(-1).index, -1);
    for index in [-5_i64, 0, 1, 59, 60, 1_000_003] {
        for beat in [sixty, NTSC] {
            let at = beat.pace_ns_of_tick(index);
            assert_eq!(
                beat.tick_at(at).index,
                index,
                "{beat:?} tick {index} at {at}"
            );
            assert_eq!(
                beat.tick_at(at - 1).index,
                index - 1,
                "{beat:?} just before tick {index}"
            );
        }
    }
}

#[test]
fn a_run_inside_its_tick_is_followed_by_the_next_tick() {
    let sixty = ProjectBeat::DEFAULT;
    let ran = sixty.tick_at(0);
    assert_eq!(
        sixty.tick_after(ran, 5_000_000),
        (sixty.tick_at(16_666_667), 0)
    );
}

#[test]
fn a_run_ending_exactly_on_the_next_tick_skips_nothing() {
    let sixty = ProjectBeat::DEFAULT;
    let ran = sixty.tick_at(0);
    assert_eq!(
        AnchoredProjectBeat::from(sixty).tick_after(ran, 16_666_667),
        (sixty.tick_at(16_666_667), 0)
    );
}

#[test]
fn a_run_past_ticks_skips_them_and_never_catches_up() {
    let sixty = ProjectBeat::DEFAULT;
    let ran = sixty.tick_at(0);
    // The run ended inside tick 3: ticks 1 and 2 are skipped, and tick 3,
    // already fallen, runs next.
    let (next, skipped) = AnchoredProjectBeat::from(sixty).tick_after(ran, 55_000_000);
    assert_eq!(next.index, 3);
    assert_eq!(skipped, 2);
    assert!(next.pace_ns <= 55_000_000, "the next tick is due at once");
}

#[test]
fn a_clock_set_back_never_runs_a_tick_twice() {
    let sixty = ProjectBeat::DEFAULT;
    let ran = sixty.tick_at(50_000_000);
    let (next, skipped) = AnchoredProjectBeat::from(sixty).tick_after(ran, 0);
    assert_eq!(next.index, ran.index + 1);
    assert_eq!(skipped, 0);
}

#[test]
fn the_rounded_period_reads_the_rate() {
    assert_eq!(ProjectBeat::DEFAULT.period_ns_rounded(), 16_666_667);
    assert_eq!(NTSC.period_ns_rounded(), 16_683_333);
    assert_eq!(
        ProjectBeat::new(144, 1).unwrap().period_ns_rounded(),
        6_944_444
    );
}

#[test]
fn a_beat_is_written_as_its_frames_and_seconds_and_read_back() {
    let written = serde_json::to_value(NTSC).unwrap();
    assert_eq!(
        written,
        serde_json::json!({"frames": 60_000, "per_seconds": 1_001})
    );
    assert_eq!(
        serde_json::from_value::<ProjectBeat>(written).unwrap(),
        NTSC
    );
}

#[test]
fn a_beat_naming_a_zero_or_an_unknown_key_is_refused() {
    for refused in [
        serde_json::json!({"frames": 0, "per_seconds": 1}),
        serde_json::json!({"frames": 60, "per_seconds": 0}),
        serde_json::json!({"frames": 60, "per_seconds": 1, "fps": 60}),
        serde_json::json!({"frames": 60}),
    ] {
        assert!(
            serde_json::from_value::<ProjectBeat>(refused.clone()).is_err(),
            "{refused} was read as a beat"
        );
    }
}

#[test]
fn a_real_clock_reads_its_beat_and_writes_it_only_when_it_is_not_60() {
    use super::super::ProjectClockSpec;

    let bare: ProjectClockSpec =
        serde_json::from_value(serde_json::json!({"mode": "real"})).unwrap();
    assert_eq!(bare, ProjectClockSpec::real());
    assert_eq!(
        serde_json::to_value(&bare).unwrap(),
        serde_json::json!({"mode": "real"})
    );

    let ntsc_document = serde_json::json!({
        "mode": "real",
        "beat": {"frames": 60_000, "per_seconds": 1_001},
    });
    let ntsc: ProjectClockSpec = serde_json::from_value(ntsc_document.clone()).unwrap();
    assert_eq!(ntsc, ProjectClockSpec::real_at(NTSC));
    assert_eq!(serde_json::to_value(&ntsc).unwrap(), ntsc_document);
}

#[test]
fn a_beat_counted_from_pace_time_zero_ticks_as_the_beat_itself() {
    let anchored = super::AnchoredProjectBeat::from(NTSC);
    for pace_ns in [0, 1, 16_683_349, 16_683_350, 3_600_000_000_000] {
        assert_eq!(anchored.tick_at(pace_ns), NTSC.tick_at(pace_ns));
    }
    for index in [0, 1, 59_940, 215_784] {
        assert_eq!(anchored.pace_ns_of_tick(index), NTSC.pace_ns_of_tick(index));
    }
}

#[test]
fn a_beat_counted_from_an_anchor_starts_at_its_tick_and_keeps_the_rate_after_it() {
    let anchored = super::AnchoredProjectBeat {
        beat: ProjectBeat::DEFAULT,
        anchor: super::ProjectBeatAnchor {
            tick_index: 1_000,
            pace_ns: 5_000_000_123,
        },
    };
    assert_eq!(anchored.tick_at(5_000_000_123).index, 1_000);
    assert_eq!(anchored.tick_at(5_000_000_122).index, 999);
    assert_eq!(anchored.pace_ns_of_tick(1_000), 5_000_000_123);
    assert_eq!(anchored.pace_ns_of_tick(1_060), 6_000_000_123);
    assert_eq!(anchored.tick_at(6_000_000_123).index, 1_060);
    let (next, skipped) = anchored.tick_after(anchored.tick_at(5_000_000_123), 5_050_000_123);
    assert_eq!((next.index, skipped), (1_003, 2));
}
