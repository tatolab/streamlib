// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// How far out `point` is on the default head occluder, in the canonical face's centimetres:
/// less than 1 inside it, 1 on its surface.
fn reach(point: [f64; 3]) -> f64 {
    let scaled: [f64; 3] = std::array::from_fn(|axis| {
        ((point[axis] - OCCLUDER_CENTRE[axis]) / HEAD_RADII_DEFAULT[axis]).abs()
    });
    let level = (scaled[0].powf(OCCLUDER_SQUARENESS) + scaled[2].powf(OCCLUDER_SQUARENESS))
        .powf(2.0 / OCCLUDER_SQUARENESS);
    level + scaled[1].powi(2)
}

/// Whether the default head occluder stands between `point` and a camera 50 cm in front of the
/// head, the head turned `degrees` from it towards its left.
fn hidden_from_a_camera_turned(point: [f64; 3], degrees: f64) -> bool {
    let turn = degrees.to_radians();
    let camera = [50.0 * turn.sin(), HEAD_CENTER[1], 50.0 * turn.cos()];
    (1..400).any(|step| {
        let along = f64::from(step) / 400.0;
        reach(std::array::from_fn(|axis| {
            point[axis] + along * (camera[axis] - point[axis])
        })) < 1.0
    })
}

/// A pair of glasses' right arm, as the canonical face wears it on its temple, from the hinge
/// back over the ear, in its centimetres.
fn the_right_arm() -> impl Iterator<Item = [f64; 3]> {
    (0..=20).map(|step| {
        let back = f64::from(step) / 20.0;
        [-7.8, 3.9 - 0.6 * back, 0.5 - 5.5 * back]
    })
}

#[test]
fn an_attachment_no_token_names_is_the_head_centre() {
    assert_eq!(attachment_point(Some("noseBridge")), ATTACHMENTS[1].1);
    assert_eq!(attachment_point(Some("ear")), HEAD_CENTER);
    assert_eq!(attachment_point(None), HEAD_CENTER);
}

#[test]
fn every_attached_point_but_the_head_centre_and_the_temples_stand_outside_the_default_occluder() {
    // The canonical face's widest points, at its temples, level with the eyes.
    let temples = [
        ("left temple", [7.743095, 2.364999, -2.005167]),
        ("right temple", [-7.743095, 2.364999, -2.005167]),
    ];
    for (token, point) in ATTACHMENTS
        .iter()
        .copied()
        .filter(|(token, _)| *token != "headCenter")
        .chain(temples)
    {
        // The eyes come closest: the occluder's front passes a millimetre and a half behind them.
        assert!(
            reach(point) > 1.0,
            "{token} is inside the occluder: {}",
            reach(point)
        );
    }
}

#[test]
fn the_occluders_corners_lie_on_its_surface() {
    let (positions, normals) = head_occluder_corners(OCCLUDER_CENTRE, HEAD_RADII_DEFAULT);
    for (position, normal) in positions.iter().zip(&normals) {
        let point = position.map(f64::from);
        assert!(
            (reach(point) - 1.0).abs() < 1e-4,
            "{point:?} reaches {}",
            reach(point)
        );
        // The normal points out: a step along it leaves the occluder.
        let stepped: [f64; 3] =
            std::array::from_fn(|axis| point[axis] + 0.1 * f64::from(normal[axis]));
        assert!(
            reach(stepped) > reach(point),
            "{point:?} has an inward normal {normal:?}"
        );
    }
}

#[test]
fn the_far_arm_hides_behind_the_head_from_the_temple_back_with_the_head_turned() {
    let behind_the_temple: Vec<_> = the_right_arm().filter(|point| point[2] < 1.0).collect();
    for degrees in [45.0, 60.0] {
        for point in &behind_the_temple {
            assert!(
                hidden_from_a_camera_turned(*point, degrees),
                "{point:?} shows with the head turned {degrees}°"
            );
        }
    }
}

#[test]
fn the_near_arm_stays_outside_the_occluder() {
    for point in the_right_arm() {
        let near = [-point[0], point[1], point[2]];
        assert!(reach(near) > 1.0, "{near:?} is inside the occluder");
    }
}
