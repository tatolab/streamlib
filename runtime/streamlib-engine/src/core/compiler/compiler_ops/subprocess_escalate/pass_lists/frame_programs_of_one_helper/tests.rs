// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::gpu_times_an_answer_carries::{GpuTimesOfACompletedTick, carry_the_gpu_times_of};
use super::*;
use crate::iceoryx2::FrameProgramAnsweredGpuTime;

#[test]
fn a_name_a_program_drops_stays_its_own_until_its_textures_are_let_go_of() {
    let programs = FrameProgramsOfOneHelper::default();
    let names = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    programs.note_the_names_held_by(1, names(&["kept", "dropped", "shared"]), |none| {
        assert!(none.is_empty(), "{none:?}");
    });
    programs.note_the_names_held_by(2, names(&["shared"]), |_| {});
    let mut let_go_of = Vec::new();
    programs.note_the_names_held_by(1, names(&["kept", "added"]), |no_longer_named| {
        let_go_of = no_longer_named.to_vec();
        for name in ["kept", "added", "dropped", "shared"] {
            assert!(programs.a_program_holds_textures_under(name), "{name}");
        }
    });
    assert_eq!(let_go_of, ["dropped"]);
    assert!(!programs.a_program_holds_textures_under("dropped"));
    assert!(programs.a_program_holds_textures_under("shared"));
}

/// Every whole tick's time is carried, however many passes the ticks
/// before it ran, and says how many of its passes are left out.
///
/// Fail-without-fix: carry each tick's passes ahead of its whole time, and
/// the first tick's passes leave no room for either whole time.
#[test]
fn an_answer_carries_every_whole_tick_and_counts_the_passes_it_has_no_room_for() {
    let of_a_tick = |tick: u64, passes: u16| GpuTimesOfACompletedTick {
        tick,
        whole_tick: Some(1_000),
        each_pass: (0..passes)
            .filter_map(|pass| FrameProgramAnsweredGpuTime::of_a_pass(tick, pass, 10))
            .collect(),
        not_named: 0,
    };
    let mut answered = FrameProgramTickAnswered::of(1, 1, 3, FrameProgramTickOutcome::Submitted);
    carry_the_gpu_times_of(&[of_a_tick(1, 100), of_a_tick(2, 3)], &mut answered);
    let carried = answered.gpu_times_carried();
    assert_eq!(carried.len(), 64);
    let whole_ticks: Vec<(u64, u32)> = carried
        .iter()
        .filter(|time| time.is_of_the_whole_tick())
        .map(|time| (time.tick, time.passes_left_out))
        .collect();
    assert_eq!(whole_ticks, [(1, 38), (2, 3)]);
    assert_eq!(
        carried[1..63]
            .iter()
            .map(|time| (time.tick, time.pass))
            .collect::<Vec<_>>(),
        (0..62).map(|pass| (1, pass)).collect::<Vec<_>>(),
        "the first tick's passes, in the program's order, as many as fit"
    );
    assert_eq!(answered.gpu_times_lost, 41);

    let more_ticks_than_entries: Vec<_> = (0..70).map(|tick| of_a_tick(tick, 1)).collect();
    carry_the_gpu_times_of(&more_ticks_than_entries, &mut answered);
    assert_eq!(answered.gpu_times_carried().len(), 64);
    assert_eq!(answered.gpu_times_lost, 76, "70 passes and 6 whole ticks");
}
