// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::TexturePlacement;

fn assert_near(read: [f32; 2], expected: [f32; 2]) {
    assert!(
        (0..2).all(|axis| (read[axis] - expected[axis]).abs() < 1e-6),
        "{read:?} is not {expected:?}"
    );
}

#[test]
fn a_transform_scales_then_turns_then_moves() {
    let placement = TexturePlacement::of_a_transform(90.0, [2.0, 3.0], [0.5, 0.25]);

    assert_near(placement.of([1.0, 0.0]), [0.5, 2.25]);
    assert_near(placement.of([0.0, 1.0]), [-2.5, 0.25]);
}

#[test]
fn a_transform_of_a_transform_is_made_after_it() {
    let first = TexturePlacement::of_a_transform(0.0, [2.0, 1.0], [1.0, 0.0]);
    let then = TexturePlacement::of_a_transform(90.0, [1.0, 1.0], [0.0, 0.5]);

    let both = then.after(&first);

    let st = [0.25, 0.75];
    assert_near(both.of(st), then.of(first.of(st)));
}
