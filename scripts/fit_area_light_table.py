#!/usr/bin/env python3
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
"""Fit the table Scene Render lights a rect or disk light's face with, and write it.

For each of 64 roughnesses and 64 angles the eye sees a surface at, this finds the linearly
transformed cosine closest to the GGX lobe, as Heitz, Dupuy, Hill and Neubelt fit theirs in
"Real-Time Polygonal-Light Shading with Linearly Transformed Cosines" (2016): a cosine taken
through the matrix M = F * ((m11, 0, m13), (0, m22, 0), (0, 0, 1)), F the frame whose z is the
lobe's average direction, fitted by Nelder-Mead to the lobe sampled from both distributions.
Each roughness starts from the fit of the one rougher than it, the roughest from a plain cosine
of its own width. The lobe is the one Cycles shades with: GGX with the height-correlated Smith
masking.

It writes `packages/tatolab-scene/python/tatolab/scene/area_light_table.f16`: a row for each
angle, by `sqrt(1 - cos)` from 0 to 1, a column for each roughness from 0 to 1, each texel the
four entries of M's inverse that are not 0, scaled so its middle entry is 1, as
`(m00, m02, m20, m22)` in 16-bit floats. It takes numpy only, and some minutes:

    python3 scripts/fit_area_light_table.py
"""

import argparse
from pathlib import Path

import numpy

REPOSITORY = Path(__file__).resolve().parents[1]
TABLE = REPOSITORY / "packages" / "tatolab-scene" / "python" / "tatolab" / "scene" / "area_light_table.f16"

#: Texels along each side of the table.
SIDE = 64
#: The narrowest lobe fitted, as the colour pass clamps a surface's alpha.
NARROWEST_ALPHA = 0.002


class Samples:
    """A stratified grid of `count` x `count` pairs of numbers in [0, 1)."""

    def __init__(self, count: int) -> None:
        steps = (numpy.arange(count) + 0.5) / count
        first, second = numpy.meshgrid(steps, steps)
        self.first = first.ravel()
        self.second = second.ravel()
        radius = numpy.sqrt(self.first)
        turn = 2.0 * numpy.pi * self.second
        # The same pairs as directions distributed by a cosine about +Z.
        self.cosine_x = radius * numpy.cos(turn)
        self.cosine_y = radius * numpy.sin(turn)
        self.cosine_z = numpy.sqrt(1.0 - self.first)


def smith_lambda(cosine: numpy.ndarray, alpha_squared: float) -> numpy.ndarray:
    cosine = numpy.clip(cosine, 1e-6, 1.0)
    return (-1.0 + numpy.sqrt(1.0 + alpha_squared * (1.0 - cosine * cosine) / (cosine * cosine))) / 2.0


def ggx(eye, light, alpha: float):
    """The GGX lobe times the light's cosine towards `light` from the eye at `eye`, both in the
    frame whose z is the normal, and the density sampling it by its normals gives `light`."""
    eye_x, eye_z = eye
    light_x, light_y, light_z = light
    alpha_squared = alpha * alpha
    half_x, half_y, half_z = eye_x + light_x, light_y, eye_z + light_z
    half_length = numpy.sqrt(half_x * half_x + half_y * half_y + half_z * half_z)
    normal_half = half_z / half_length
    eye_half = numpy.maximum((eye_x * half_x + eye_z * half_z) / half_length, 1e-7)
    spread = normal_half * normal_half * (alpha_squared - 1.0) + 1.0
    distribution = alpha_squared / (numpy.pi * spread * spread)
    masking = 1.0 / (1.0 + smith_lambda(eye_z, alpha_squared) + smith_lambda(light_z, alpha_squared))
    value = numpy.where(light_z > 0.0, distribution * masking / (4.0 * eye_z), 0.0)
    density = distribution * normal_half / (4.0 * eye_half)
    return value, density


def ggx_directions(eye, alpha: float, samples: Samples):
    """Directions sampled from the GGX lobe of the eye at `eye`, by its normals."""
    eye_x, eye_z = eye
    turn = 2.0 * numpy.pi * samples.first
    tangent_squared = alpha * alpha * samples.second / (1.0 - samples.second)
    normal_z = 1.0 / numpy.sqrt(1.0 + tangent_squared)
    normal_sine = numpy.sqrt(numpy.maximum(0.0, 1.0 - normal_z * normal_z))
    normal_x, normal_y = normal_sine * numpy.cos(turn), normal_sine * numpy.sin(turn)
    along = eye_x * normal_x + eye_z * normal_z
    return 2.0 * normal_x * along - eye_x, 2.0 * normal_y * along + 0.0 * eye_x, 2.0 * normal_z * along - eye_z


def transform(frame, parameters):
    """M's entries `(a, b, c, d, m22)` for M = ((a, 0, b), (0, m22, 0), (c, 0, d)), and the
    determinant of its xz block, for each frame and `(m11, m22, m13)`."""
    frame_x, frame_z = frame
    m11, m22, m13 = parameters[:, 0:1], parameters[:, 1:2], parameters[:, 2:3]
    a = frame_z * m11
    b = frame_z * m13 + frame_x
    c = -frame_x * m11
    d = -frame_x * m13 + frame_z
    return a, b, c, d, m22, a * d - b * c


def misfit(frame, parameters, eye, alpha, albedo, lobe_samples, samples: Samples):
    """How far each transformed cosine of `parameters` is from the lobe, sampled from each."""
    a, b, c, d, m22, determinant = transform(frame, parameters)
    jacobian = numpy.abs(1.0 / (determinant * m22))

    def cosine_value(x, y, z):
        original_x = (d * x - b * z) / determinant
        original_y = y / m22
        original_z = (-c * x + a * z) / determinant
        length = numpy.sqrt(original_x**2 + original_y**2 + original_z**2)
        return albedo * numpy.maximum(original_z / length, 0.0) / numpy.pi * jacobian / length**3

    x = a * samples.cosine_x + b * samples.cosine_z
    y = m22 * samples.cosine_y + 0.0 * a
    z = c * samples.cosine_x + d * samples.cosine_z
    length = numpy.sqrt(x * x + y * y + z * z)
    x, y, z = x / length, y / length, z / length
    lobe_value, lobe_density = ggx(eye, (x, y, z), alpha)
    with numpy.errstate(all="ignore"):
        fitted = cosine_value(x, y, z)
        from_the_cosine = numpy.abs(lobe_value - fitted) ** 3 / (fitted / albedo + lobe_density)
        directions, values, densities = lobe_samples
        fitted = cosine_value(*directions)
        from_the_lobe = numpy.abs(values - fitted) ** 3 / (fitted / albedo + densities)
        total = numpy.nanmean(from_the_cosine, -1) + numpy.nanmean(from_the_lobe, -1)
    refused = (parameters[:, 0] <= 1e-5) | (parameters[:, 1] <= 1e-5) | ~numpy.isfinite(total)
    return numpy.where(refused, 1e30, total)


def nelder_mead(misfit_of, start, steps, iterations: int):
    """The parameters Nelder-Mead finds, for each row of `start` at once."""
    rows, count = start.shape
    simplex = numpy.repeat(start[:, None, :], count + 1, 1).copy()
    for index in range(count):
        simplex[:, index + 1, index] += steps[:, index]
    values = numpy.stack([misfit_of(simplex[:, corner]) for corner in range(count + 1)], 1)
    for _ in range(iterations):
        order = numpy.argsort(values, 1)
        simplex = numpy.take_along_axis(simplex, order[..., None], 1)
        values = numpy.take_along_axis(values, order, 1)
        centre = simplex[:, :count].mean(1)
        worst = simplex[:, count]
        reflected = 2.0 * centre - worst
        reflected_value = misfit_of(reflected)
        expanded = 3.0 * centre - 2.0 * worst
        expanded_value = misfit_of(expanded)
        contracted = 0.5 * (centre + worst)
        contracted_value = misfit_of(contracted)
        replacement = worst.copy()
        replacement_value = values[:, count].copy()
        expand = (reflected_value < values[:, 0]) & (expanded_value < reflected_value)
        reflect = ~expand & (reflected_value < values[:, count - 1])
        contract = ~expand & ~reflect & (contracted_value < values[:, count])
        for taken, point, value in (
            (expand, expanded, expanded_value),
            (reflect, reflected, reflected_value),
            (contract, contracted, contracted_value),
        ):
            replacement[taken] = point[taken]
            replacement_value[taken] = value[taken]
        simplex[:, count] = replacement
        values[:, count] = replacement_value
        shrink = ~expand & ~reflect & ~contract
        if shrink.any():
            best = simplex[shrink, :1]
            simplex[shrink] = best + 0.5 * (simplex[shrink] - best)
            for corner in range(1, count + 1):
                values[shrink, corner] = misfit_of(simplex[:, corner])[shrink]
    best = numpy.argmin(values, 1)
    return simplex[numpy.arange(rows), best]


def fitted_table(sample_count: int, iterations: int) -> numpy.ndarray:
    """The table, indexed by angle row, roughness column and entry."""
    samples = Samples(sample_count)
    table = numpy.zeros((SIDE, SIDE, 4))
    along = numpy.arange(SIDE) / (SIDE - 1)
    cosine = numpy.clip(1.0 - along * along, 1e-4, 1.0)
    eye = (numpy.sqrt(1.0 - cosine * cosine)[:, None], cosine[:, None])
    previous = None
    for column in range(SIDE - 1, -1, -1):
        roughness = column / (SIDE - 1)
        alpha = max(roughness * roughness, NARROWEST_ALPHA)
        directions = ggx_directions(eye, alpha, samples)
        values, densities = ggx(eye, directions, alpha)
        weights = numpy.where(densities > 0.0, values / numpy.maximum(densities, 1e-30), 0.0)
        albedo = weights.mean(-1, keepdims=True)
        average_x = (weights * directions[0]).mean(-1)
        average_z = (weights * directions[2]).mean(-1)
        length = numpy.sqrt(average_x**2 + average_z**2)
        frame = ((average_x / length)[:, None], (average_z / length)[:, None])
        start = numpy.tile([alpha, alpha, 0.0], (SIDE, 1)) if previous is None else previous.copy()
        steps = numpy.concatenate(
            [numpy.maximum(numpy.abs(start[:, :2]) * 0.1, 1e-3), numpy.full((SIDE, 1), 0.05 * max(alpha, 0.02))],
            1,
        )
        previous = nelder_mead(
            lambda parameters: misfit(
                frame, parameters, eye, alpha, albedo, (directions, values, densities), samples
            ),
            start,
            steps,
            iterations,
        )
        a, b, c, d, m22, determinant = transform(frame, previous)
        # The inverse ((d, 0, -b), (0, 1 / m22, 0), (-c, 0, a)) / determinant, times m22.
        table[:, column] = numpy.concatenate([d, -b, -c, a], 1) / determinant * m22
        print(f"roughness {roughness:.3f} fitted", flush=True)
    return table


def main() -> None:
    parser = argparse.ArgumentParser(description="Fit the table Scene Render lights a rect or disk light's face with.")
    parser.add_argument("--samples", type=int, default=32, help="samples along each side of the grid")
    parser.add_argument("--iterations", type=int, default=300, help="Nelder-Mead iterations a fit")
    parser.add_argument("--output", type=Path, default=TABLE)
    arguments = parser.parse_args()
    table = fitted_table(arguments.samples, arguments.iterations)
    table.astype("<f2").tofile(arguments.output)


if __name__ == "__main__":
    main()
