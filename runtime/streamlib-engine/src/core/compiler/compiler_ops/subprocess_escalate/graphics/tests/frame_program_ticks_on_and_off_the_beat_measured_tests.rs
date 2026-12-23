// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How long a helper waits from sending a tick's delta to reading its
//! answer, with several GPU nodes ticking at 60 Hz, each over its own
//! channel: off the beat, each tick runs on its own worker; on the beat, the
//! project clock's compile point runs the depth's ticks together. Each tick
//! draws eight times into a target it hands off at its submit, and a tick
//! that does not run fails the measurement.
//!
//! Run with `cargo nextest run -p streamlib-engine --features
//! streamlib-engine/hardware-tests --lib --run-ignored only --no-capture -E
//! 'test(a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured)'`.

use std::time::{Duration, Instant};

use super::frame_programs_on_the_beat_compiled_at_one_point_tests::{
    MemberOnTheBeat, ProjectWithNodesOnTheBeat, WhatAMemberDraws,
};
use super::retained_frame_program_under_test::{GREEN, a_delta_of, with_the_color};
use crate::core::compiler::compiler_ops::subprocess_bridge::{
    LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER, the_helpers_side_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::iceoryx2::{FrameProgramTickOutcome, FrameProgramTickRefusal};

const TARGET_SIDE: u32 = 512;
const DRAWS_IN_EACH_PROGRAM: usize = 8;
const MEMBERS_AT_ONE_DEPTH: usize = 3;
/// How many of a member's ticks its kernel's descriptor ring holds the draws
/// of, so a tick never waits for a slot an earlier one still draws through.
const TICKS_THE_RING_HOLDS: usize = 2;
const TICKS_EACH_MEMBER_SENDS: u32 = 240;
const TICKS_LEFT_OUT_WHILE_WARMING_UP: usize = 20;
const ONE_TICK_AT_60_HZ: Duration = Duration::from_micros(16_667);
const ROUNDS: usize = 2;

/// What each member draws each tick: eight draws into its own target, which
/// hands each tick off at its submit, through a kernel whose ring holds the
/// draws of every member's ticks in flight, as the kernel may be shared.
fn what_each_member_draws() -> WhatAMemberDraws {
    WhatAMemberDraws {
        target_side: TARGET_SIDE,
        draws_each_tick: DRAWS_IN_EACH_PROGRAM,
        slots_of_its_kernel_ring: u32::try_from(
            DRAWS_IN_EACH_PROGRAM * MEMBERS_AT_ONE_DEPTH * TICKS_THE_RING_HOLDS,
        )
        .expect("the ring's slots fit a u32"),
        target_handed_off_at_its_submit: true,
    }
}

/// Every member's measured ticks: each wait for its answer, sorted, and how
/// many were answered at their submit and how many once they completed.
struct TicksMeasured {
    sorted_waits: Vec<Duration>,
    submitted: usize,
    completed: usize,
}

/// Every member's ticks, after warming up; a tick that did not run, warming
/// up or not, fails the measurement, naming its member, its tick and its
/// answer.
fn each_helpers_wait_for_its_answers(members_on_the_beat: bool) -> TicksMeasured {
    let node_run_ids: Vec<String> = (0..MEMBERS_AT_ONE_DEPTH)
        .map(|member| format!("member-{member}"))
        .collect();
    let every_member_at_depth_zero: Vec<(&str, u32)> = node_run_ids
        .iter()
        .map(|node_run_id| (node_run_id.as_str(), 0))
        .collect();
    let on_the_beat: &[(&str, u32)] = if members_on_the_beat {
        &every_member_at_depth_zero
    } else {
        &[]
    };
    let project = ProjectWithNodesOnTheBeat::running_free(on_the_beat);
    let members: Vec<MemberOnTheBeat> = node_run_ids
        .iter()
        .map(|node_run_id| {
            MemberOnTheBeat::drawing(node_run_id, &project, what_each_member_draws())
        })
        .collect();
    let first_tick_at = Instant::now() + Duration::from_millis(50);
    let helpers: Vec<_> = members
        .iter()
        .map(|member| {
            let channel = member.channel.clone();
            let mut delta = *a_delta_of(&member.retained, 1);
            with_the_color(&mut delta, &member.retained, 0, GREEN);
            std::thread::spawn(move || {
                let channel = the_helpers_side_of(channel);
                let mut answers = Vec::new();
                for tick in 1..=TICKS_EACH_MEMBER_SENDS {
                    let due = first_tick_at + ONE_TICK_AT_60_HZ * tick;
                    if let Some(until_due) = due.checked_duration_since(Instant::now()) {
                        std::thread::sleep(until_due);
                    }
                    let sent_at = Instant::now();
                    let answered = channel
                        .send_a_delta_and_wait_for_its_answer(
                            |sent| {
                                *sent = delta;
                                sent.tick = u64::from(tick);
                                sent.name_the_beat_tick(Some(i64::from(tick)));
                            },
                            LONGEST_A_TICK_WAITS_FOR_ITS_ANSWER,
                        )
                        .expect("every tick is answered");
                    answers.push(TickAnswer {
                        tick,
                        waited: sent_at.elapsed(),
                        outcome: answered.outcome(),
                        refusal: answered.refusal(),
                    });
                }
                answers
            })
        })
        .collect();
    let mut measured = TicksMeasured {
        sorted_waits: Vec::new(),
        submitted: 0,
        completed: 0,
    };
    for (helper, node_run_id) in helpers.into_iter().zip(&node_run_ids) {
        let answers = helper.join().expect("a helper thread panicked");
        for (sent, answer) in answers.into_iter().enumerate() {
            let counted = match answer.outcome {
                Some(FrameProgramTickOutcome::Submitted) => &mut measured.submitted,
                Some(FrameProgramTickOutcome::Completed) => &mut measured.completed,
                not_run => panic!(
                    "{node_run_id}'s tick {} did not run, so its wait times no GPU work: \
                     answered {not_run:?}, refused as {:?}",
                    answer.tick, answer.refusal,
                ),
            };
            if sent >= TICKS_LEFT_OUT_WHILE_WARMING_UP {
                *counted += 1;
                measured.sorted_waits.push(answer.waited);
            }
        }
    }
    measured.sorted_waits.sort();
    measured
}

/// What a helper read of one tick's answer, and how long it waited for it.
struct TickAnswer {
    tick: u32,
    waited: Duration,
    outcome: Option<FrameProgramTickOutcome>,
    refusal: Option<FrameProgramTickRefusal>,
}

fn microseconds_at(sorted_waits: &[Duration], quantile: f64) -> u128 {
    let index = ((sorted_waits.len() - 1) as f64 * quantile) as usize;
    sorted_waits[index].as_micros()
}

#[test]
#[ignore = "a measurement: prints each helper's wait for its tick answer; run it by name"]
fn a_helpers_wait_for_its_tick_answer_on_and_off_the_beat_is_measured() {
    let device_name = a_gpu().device().inner.name();
    for round in 0..ROUNDS {
        for members_on_the_beat in [false, true] {
            let measured = each_helpers_wait_for_its_answers(members_on_the_beat);
            let waits = &measured.sorted_waits;
            eprintln!(
                "device={device_name} round={round} members_on_the_beat={members_on_the_beat} \
                 samples={} submitted={} completed={} median_us={} p95_us={} p99_us={} \
                 max_us={}",
                waits.len(),
                measured.submitted,
                measured.completed,
                microseconds_at(waits, 0.5),
                microseconds_at(waits, 0.95),
                microseconds_at(waits, 0.99),
                microseconds_at(waits, 1.0),
            );
        }
    }
}
