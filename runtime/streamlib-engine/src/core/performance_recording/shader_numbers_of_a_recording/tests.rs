// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use super::ShaderNumbersToldSoFar;
use crate::core::performance_recording::{
    GraphicsWorkToCount, PerformanceRecordingsOfThisRuntime, RowOfANodeInRecordings,
};
use crate::vulkan::rhi::NumberToldInAPass;

fn told(name: &str, times: u64, added_up: u64, most: u64) -> NumberToldInAPass {
    NumberToldInAPass {
        name: Arc::from(name),
        times,
        added_up,
        most,
    }
}

/// Fail-without-fix: average the averages of two runs of a pass, and the one with more pixels
/// counts for no more than the other.
#[test]
fn a_number_is_averaged_over_every_time_it_was_told() {
    let mut so_far = ShaderNumbersToldSoFar::default();
    let row = RowOfANodeInRecordings(0);
    for numbers in [
        vec![told("lights", 1, 9, 9), told("rows", 2, 4, 3)],
        vec![told("lights", 5, 10, 4)],
    ] {
        so_far.add_a_pass(row, "material: Road", &numbers);
    }
    so_far.add_a_pass(row, "glass", &[told("lights", 2, 4, 2)]);
    so_far.add_a_pass(
        row,
        "glass",
        &[told("lights", 4, 8_000_000_000, 2_000_000_000)],
    );
    so_far.add_a_pass(row, "told nothing", &[]);
    let recordings = PerformanceRecordingsOfThisRuntime::default();
    let recorder = recordings.recorder_of_the_project("show");
    recorder.row_of_the_node(&"render-1".into(), None, "render");
    let totals: Vec<_> = so_far
        .totals(|row| recorder.node_of_the_row(row))
        .into_iter()
        .map(|total| {
            (
                (total.pass, total.number),
                (
                    total.counted_in_passes,
                    total.told,
                    total.average_in_thousandths,
                    total.most,
                ),
            )
        })
        .collect();
    let named = |pass: &str, number: &str| (pass.to_owned(), number.to_owned());
    assert_eq!(
        totals,
        [
            (
                named("glass", "lights"),
                (2, 6, 1_333_333_334_000, 2_000_000_000)
            ),
            (named("material: Road", "lights"), (2, 6, 3_167, 9)),
            (named("material: Road", "rows"), (1, 2, 2_000, 3)),
        ]
    );
}

#[test]
fn counting_anything_counts_each_pass_too() {
    let counts = |graphics_work, each_mesh, shader_numbers| {
        let asked_for = GraphicsWorkToCount::asked_for(graphics_work, each_mesh, shader_numbers);
        (
            asked_for.each_pass,
            asked_for.each_mesh,
            asked_for.shader_numbers,
        )
    };
    assert_eq!(counts(false, false, false), (false, false, false));
    assert_eq!(counts(true, false, false), (true, false, false));
    assert_eq!(counts(false, true, false), (true, true, false));
    assert_eq!(counts(false, false, true), (true, false, true));
    let all = GraphicsWorkToCount::asked_for(true, true, true);
    assert_eq!(
        all.counted_by_a_card_that(false, true),
        GraphicsWorkToCount::default()
    );
    let no_numbers = GraphicsWorkToCount::asked_for(true, true, false);
    assert_eq!(all.counted_by_a_card_that(true, false), no_numbers);
    assert_eq!(all.counted_by_a_card_that(true, true), all);
}
