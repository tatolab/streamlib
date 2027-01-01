// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Two triangles of a unit square in the XY plane facing +Z, three corners each.
struct Square {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    texture_coordinates: Vec<[f32; 2]>,
}

/// The square with `s` along +X and `t` along +Y, or along -Y where `t_runs_up` is false.
fn square(t_runs_up: bool) -> Square {
    let corners = [
        [0.0, 0.0],
        [1.0, 0.0],
        [1.0, 1.0],
        [0.0, 0.0],
        [1.0, 1.0],
        [0.0, 1.0],
    ];
    Square {
        positions: corners.iter().map(|&[x, y]| [x, y, 0.0]).collect(),
        normals: vec![[0.0, 0.0, 1.0]; 6],
        texture_coordinates: corners
            .iter()
            .map(|&[s, t]| [s, if t_runs_up { t } else { 1.0 - t }])
            .collect(),
    }
}

fn tangents_of(square: &Square) -> Arc<[[f32; 4]]> {
    generated_tangents(
        &square.positions,
        &square.normals,
        &square.texture_coordinates,
    )
}

#[test]
fn a_tangent_runs_the_way_s_does_and_its_sign_says_which_way_t_runs() {
    for tangent in tangents_of(&square(true)).iter() {
        assert!(
            (tangent[0] - 1.0).abs() < 1e-5 && tangent[1].abs() < 1e-5 && tangent[2].abs() < 1e-5,
            "{tangent:?}"
        );
        assert_eq!(
            tangent[3], 1.0,
            "t runs along the normal crossed with the tangent, +Y"
        );
    }
    for tangent in tangents_of(&square(false)).iter() {
        assert_eq!(tangent[3], -1.0, "a mirrored t runs the other way");
    }
}

#[test]
fn a_triangle_mapping_no_area_of_its_texture_takes_a_tangent_at_a_right_angle_to_its_normal() {
    // The square turned to face each way.
    let half = std::f32::consts::FRAC_1_SQRT_2;
    for normal in [
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [half, 0.0, half],
    ] {
        let [ax, ay, az, _] = tangent_perpendicular_to(normal);
        let [nx, ny, nz] = normal;
        let along = [ny * az - nz * ay, nz * ax - nx * az, nx * ay - ny * ax];
        let flat = square(true);
        let unmapped = Square {
            positions: flat
                .positions
                .iter()
                .map(|&[x, y, _]| {
                    [
                        x * ax + y * along[0],
                        x * ay + y * along[1],
                        x * az + y * along[2],
                    ]
                })
                .collect(),
            normals: vec![normal; 6],
            texture_coordinates: vec![[0.0, 0.0]; 6],
        };
        for tangent in tangents_of(&unmapped).iter() {
            let [x, y, z, w] = *tangent;
            assert!(
                ((x * x + y * y + z * z).sqrt() - 1.0).abs() < 1e-5,
                "{tangent:?}"
            );
            assert!(
                (x * nx + y * ny + z * nz).abs() < 1e-5,
                "at a right angle to {normal:?}: {tangent:?}"
            );
            assert!(w == 1.0 || w == -1.0);
        }
    }
}

#[test]
fn a_mesh_whose_corners_are_all_at_one_place_takes_tangents_at_a_right_angle_to_its_normals() {
    let mut one_place = square(true);
    one_place.positions = vec![[0.25, 1.0, -3.0]; 6];

    for tangent in tangents_of(&one_place).iter() {
        assert_eq!(*tangent, tangent_perpendicular_to([0.0, 0.0, 1.0]));
    }
}

#[test]
fn authored_tangents_are_kept_though_they_lean_unless_one_says_no_way_along_the_surface() {
    let facing_z = [[0.0, 0.0, 1.0]; 2];
    let along_x = [1.0, 0.0, 0.0, 1.0];
    let leaning = [1.0, 0.0, 1.0, -1.0];

    assert_eq!(
        authored_tangents(&[along_x, leaning], &facing_z).as_deref(),
        Some(&[along_x, leaning][..])
    );
    for no_way_along_it in [
        [0.0, 0.0, 1.0, 1.0],
        [0.02, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.0, 1.0],
        [f32::NAN, 0.0, 0.0, 1.0],
    ] {
        assert_eq!(
            authored_tangents(&[along_x, no_way_along_it], &facing_z),
            None,
            "{no_way_along_it:?}"
        );
    }
}
