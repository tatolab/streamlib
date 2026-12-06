// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn an_attachment_no_token_names_is_the_head_centre() {
    assert_eq!(attachment_point(Some("noseBridge")), ATTACHMENTS[1].1);
    assert_eq!(attachment_point(Some("ear")), HEAD_CENTER);
    assert_eq!(attachment_point(None), HEAD_CENTER);
}

#[test]
fn every_attached_point_but_the_head_centre_stands_in_front_of_the_default_occluder() {
    for (token, point) in ATTACHMENTS
        .iter()
        .filter(|(token, _)| *token != "headCenter")
    {
        let reach: f64 = (0..3)
            .map(|axis| ((point[axis] - OCCLUDER_CENTRE[axis]) / HEAD_RADII_DEFAULT[axis]).powi(2))
            .sum();
        assert!(reach > 1.1, "{token} is inside the occluder: {reach}");
    }
}
