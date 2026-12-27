// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Whether a mesh encloses a space, as a ball does and a sheet does not.

use std::collections::HashMap;

/// How far apart two points of a mesh are still one place, as a share of the mesh's widest side:
/// where a surface closes on itself, its first and last points often differ by a rounding.
const ONE_PLACE: f64 = 1e-6;

/// Whether the triangles `indices` of `points` enclose a space: each edge is run along as often
/// one way as the other, points at one place counted as one, and the space is not flat.
pub(super) fn encloses_a_space(points: &[[f32; 3]], indices: &[u32]) -> bool {
    let mut places = Places::of(points);
    let mut runs: HashMap<(usize, usize), i32> = HashMap::new();
    let mut volume = 0.0_f64;
    let origin = points.first().copied().unwrap_or_default();
    for &[a, b, c] in indices.as_chunks::<3>().0 {
        let corners = [a, b, c].map(|index| places.number_of(points[index as usize]));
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
        volume += (p[0] * (q[1] * r[2] - q[2] * r[1])
            + p[1] * (q[2] * r[0] - q[0] * r[2])
            + p[2] * (q[0] * r[1] - q[1] * r[0]))
            / 6.0;
    }
    runs.values().all(|&run| run == 0) && volume.abs() > 1e-9 * places.widest.powi(3)
}

/// The places a mesh's points are at, each numbered as it is first met.
struct Places {
    widest: f64,
    /// The places met, by the cell of a grid as wide as [`ONE_PLACE`] each is in.
    by_cell: HashMap<[i64; 3], Vec<([f64; 3], usize)>>,
    count: usize,
}

impl Places {
    fn of(points: &[[f32; 3]]) -> Self {
        let widest = (0..3)
            .map(|axis| {
                let along = points.iter().map(|point| f64::from(point[axis]));
                along.clone().fold(f64::MIN, f64::max) - along.fold(f64::MAX, f64::min)
            })
            .fold(0.0, f64::max);
        Self {
            widest,
            by_cell: HashMap::new(),
            count: 0,
        }
    }

    /// The number of the place `point` is at: that of a point already met near enough, else a
    /// new one.
    fn number_of(&mut self, point: [f32; 3]) -> usize {
        let near = (self.widest * ONE_PLACE).max(f64::MIN_POSITIVE);
        let point = point.map(f64::from);
        let cell = point.map(|coordinate| (coordinate / near).floor() as i64);
        let is_near = |met: &[f64; 3]| (0..3).all(|axis| (met[axis] - point[axis]).abs() <= near);
        // Its own cell first, which holds almost every point met before.
        for step in [0_i64, -1, 1] {
            for (y, z) in [0_i64, -1, 1]
                .into_iter()
                .flat_map(|y| [0_i64, -1, 1].map(|z| (y, z)))
            {
                let beside = [
                    cell[0].saturating_add(step),
                    cell[1].saturating_add(y),
                    cell[2].saturating_add(z),
                ];
                let met = self.by_cell.get(&beside).into_iter().flatten();
                if let Some((_, number)) = met.into_iter().find(|(met, _)| is_near(met)) {
                    return *number;
                }
            }
        }
        let number = self.count;
        self.count += 1;
        self.by_cell.entry(cell).or_default().push((point, number));
        number
    }
}

#[cfg(test)]
mod tests;
