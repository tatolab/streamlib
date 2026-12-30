// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashSet;

use streamlib_project_repository::ProjectTransactionAuthorKind;

use super::*;
use crate::core::performance_recording::blocks_and_values_of_a_node::HowABlockEnded;
use crate::core::performance_recording::moments_of_a_recording::{
    AuthorOfAMoment, WhatHappenedAtAMoment,
};
use crate::core::performance_recording::recording_read_into_memory::tests::{
    a_block_or_value, a_moment, a_recording_of, a_run, lasting,
};

/// Three runs of the render node, each finding people but the second, and a marker about it.
fn a_show_that_finds_people() -> RecordingInMemory {
    let step =
        |name, at_ns| a_block_or_value(name, None, at_ns, lasting(20, HowABlockEnded::Finished));
    let by = AuthorOfAMoment {
        kind: ProjectTransactionAuthorKind::Person,
        name: "Sam".to_owned(),
    };
    a_recording_of(
        &[
            step("Find People", 110),
            a_run(0, None, 100, 150),
            step("draw", 210),
            a_run(0, None, 200, 250),
            step("Find People", 310),
            a_run(0, None, 300, 350),
            a_moment(260, WhatHappenedAtAMoment::Marker(by), "people walk in"),
        ],
        400,
    )
}

/// The number, name and beginning of the block found of how many.
fn found(words: &str, which: WhichBlockFound) -> (u32, Option<(u32, String, u64)>) {
    let answer = block_named(&a_show_that_finds_people(), words, which).unwrap();
    let block = answer
        .block
        .map(|block| (block.number, block.name, block.began_after_ns));
    (answer.block_count, block)
}

#[test]
fn blocks_are_found_by_some_of_their_name_and_stepped_through_by_when_they_began() {
    use WhichBlockFound::{FromTheMoment, OfTheNumber};
    let first = (1, "Find People".to_owned(), 110);
    let marker = (2, "people walk in".to_owned(), 260);
    let last = (3, "Find People".to_owned(), 310);
    assert_eq!(found("people", OfTheNumber(1)), (3, Some(first.clone())));
    assert_eq!(found("PEOPLE", OfTheNumber(2)), (3, Some(marker.clone())));
    assert_eq!(found(" people ", OfTheNumber(3)), (3, Some(last.clone())));
    assert_eq!(found("people", FromTheMoment(111)), (3, Some(marker)));
    assert_eq!(found("people", FromTheMoment(310)), (3, Some(last)));
    assert_eq!(
        found("people", FromTheMoment(311)),
        (3, Some(first)),
        "none is left, so the first of all"
    );
    assert_eq!(found("camera", FromTheMoment(0)), (0, None));
}

/// Fail-without-fix: two of one moment are answered in no order, so stepping meets one twice and the
/// other never.
#[test]
fn several_of_one_moment_are_each_met_once() {
    let steps: Vec<_> = (0..40)
        .map(|step| {
            let name = format!("draw {step}");
            a_block_or_value(&name, None, 10, lasting(0, HowABlockEnded::Finished))
        })
        .collect();
    let recording = a_recording_of(&steps, 400);
    let met: HashSet<_> = (1..=40)
        .map(|number| {
            let answer = block_named(&recording, "draw", WhichBlockFound::OfTheNumber(number));
            answer.unwrap().block.unwrap().name
        })
        .collect();
    assert_eq!(met.len(), 40);
}

#[test]
fn a_block_found_says_the_node_it_is_of_and_where_it_is() {
    let recording = a_show_that_finds_people();
    let block = block_named(&recording, "draw", WhichBlockFound::FromTheMoment(0))
        .unwrap()
        .block
        .unwrap();
    assert_eq!(block.node.as_deref(), Some("stage/node 0"));
    assert_eq!(recording.rows[block.row as usize].kind, block.kind);
    assert_eq!((block.depth, block.lasted_ns), (0, 20));
}

#[test]
fn no_words_and_a_number_past_those_found_are_refused() {
    let refused = |words, number| {
        block_named(
            &a_show_that_finds_people(),
            words,
            WhichBlockFound::OfTheNumber(number),
        )
        .unwrap_err()
        .to_string()
    };
    assert!(refused(" ", 1).contains("`words` is empty"));
    assert!(refused("people", 4).contains("3 blocks have those words"));
    assert!(refused("people", 0).contains("numbered from 1"));
}
