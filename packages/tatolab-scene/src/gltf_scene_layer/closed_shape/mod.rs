// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether a mesh encloses a space, as a ball does and a sheet does not.

use std::collections::HashMap;

/// Whether the triangles `indices` of `points` enclose a space: each edge is run along as often
/// one way as the other, points at one place counted as one, and the space is not flat.
pub(super) fn encloses_a_space(points: &[[f32; 3]], indices: &[u32]) -> bool {
    let place = |index: u32| {
        // Adding zero makes a negative zero the positive one, so both are one place.
        points[index as usize].map(|coordinate| (coordinate + 0.0).to_bits())
    };
    let mut numbered = HashMap::new();
    let mut runs: HashMap<(usize, usize), i32> = HashMap::new();
    let mut volume = 0.0_f64;
    let origin = points.first().copied().unwrap_or_default();
    let mut widest = 0.0_f64;
    for &[a, b, c] in indices.as_chunks::<3>().0 {
        let corners = [a, b, c].map(|index| {
            let next = numbered.len();
            *numbered.entry(place(index)).or_insert(next)
        });
        for (from, to) in [(0, 1), (1, 2), (2, 0)] {
            let (from, to) = (corners[from], corners[to]);
            // One way counts up and the other down, so an edge run both ways comes to none.
            if from < to {
                *runs.entry((from, to)).or_default() += 1;
            } else if to < from {
                *runs.entry((to, from)).or_default() -= 1;
            }
        }
        let [p, q, r] = [a, b, c].map(|index| {
            let point = points[index as usize];
            [0, 1, 2].map(|axis| f64::from(point[axis]) - f64::from(origin[axis]))
        });
        for coordinate in p.iter().chain(&q).chain(&r) {
            widest = widest.max(coordinate.abs());
        }
        volume += (p[0] * (q[1] * r[2] - q[2] * r[1])
            + p[1] * (q[2] * r[0] - q[0] * r[2])
            + p[2] * (q[0] * r[1] - q[1] * r[0]))
            / 6.0;
    }
    runs.values().all(|&run| run == 0) && volume.abs() > 1e-9 * widest.powi(3)
}

#[cfg(test)]
mod tests;
