# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The suns a Scene Render pulls out of its dome's image: each bright patch of the image, a
softbox or a lamp or the sun itself, lit as a distant light that casts a soft shadow and a
highlight, so a piece under a studio dome throws its shadow away from the softbox and hides the
softbox's reflection from the floor beside it.

The patches are the image's light above a threshold, `DOME_SUN_THRESHOLD_TIMES_MEAN` times its
mean, grouped where they touch; each one's light above the threshold leaves the image the
color pass's dome light is prefiltered from and becomes a sun, shining from the way its light
comes as wide as the patch is seen, as Blender's EEVEE pulls its world's sun out above a
threshold. The backdrop the camera sees keeps the whole image.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Any

import numpy

#: The most suns pulled out of one image; the light of the rest stays in the dome.
MOST_DOME_SUNS = 4
#: Light this many times the image's mean radiance is a patch's.
DOME_SUN_THRESHOLD_TIMES_MEAN = 4.0
#: The least share of the image's light a patch carries to be lit as a sun.
SMALLEST_DOME_SUN_SHARE = 0.01
#: The widest the grid the patches are found over is, in cells.
WIDEST_PATCH_GRID = 512

#: How a texel's red, green and blue weigh in its brightness.
_LUMINANCE = numpy.array([0.2126, 0.7152, 0.0722])


@dataclass(frozen=True)
class DomeSun:
    """One bright patch of a dome's image: the way to it, a unit direction; the half angle it
    is seen across, in radians; and the light it sends onto a surface facing it, as red, green
    and blue in the image's units, which the dome's color and intensity scale."""

    towards: "numpy.ndarray"
    half_angle: float
    irradiance: "numpy.ndarray"


@dataclass(frozen=True)
class SunsOfAnImage:
    """The suns pulled out of one image, in its own frame, and its texels without their light,
    in the image's format; `None` where no sun was pulled out and the image stays as it is."""

    suns: "tuple[DomeSun, ...]"
    texels_without_the_suns: "bytes | None"


def _directions_of(height: int, width: int) -> "tuple[numpy.ndarray, numpy.ndarray]":
    """Each row's latitude and each column's longitude across a latitude-longitude image laid
    out as OpenEXR lays one: +Y its top row, +Z the middle and +X a quarter of the way across."""
    latitude = (0.5 - (numpy.arange(height) + 0.5) / height) * math.pi
    longitude = (0.5 - (numpy.arange(width) + 0.5) / width) * 2.0 * math.pi
    return latitude, longitude


def _connected(mask: "numpy.ndarray") -> "numpy.ndarray":
    """Each cell of `mask` labelled by the smallest index of the cells it touches through
    others, across and down, wrapping around from the last column to the first; cells outside
    it labelled -1."""
    rows, columns = mask.shape
    outside = rows * columns
    labels = numpy.where(mask, numpy.arange(outside).reshape(rows, columns), outside)
    while True:
        smallest = numpy.minimum(labels, numpy.roll(labels, 1, axis=1))
        smallest = numpy.minimum(smallest, numpy.roll(labels, -1, axis=1))
        smallest[1:] = numpy.minimum(smallest[1:], labels[:-1])
        smallest[:-1] = numpy.minimum(smallest[:-1], labels[1:])
        smallest = numpy.where(mask, smallest, outside)
        # Each cell takes its label's own label, so a long patch settles in few rounds.
        flat = numpy.append(smallest.ravel(), outside)
        smallest = flat[smallest]
        if numpy.array_equal(smallest, labels):
            return numpy.where(mask, labels, -1)
        labels = smallest


def suns_of_an_image(light: "numpy.ndarray") -> "tuple[list[DomeSun], numpy.ndarray]":
    """The suns of `light`, a latitude-longitude image's linear red, green and blue, the
    brightest first, in the image's frame, and the image without their light."""
    height, width, _ = light.shape
    latitude, longitude = _directions_of(height, width)
    solid_angle = numpy.cos(latitude)[:, None] * (2.0 * math.pi / width) * (math.pi / height)
    brightness = light @ _LUMINANCE
    power = brightness * solid_angle
    whole = float(power.sum())
    if whole <= 0.0:
        return [], light
    threshold = DOME_SUN_THRESHOLD_TIMES_MEAN * whole / (4.0 * math.pi)
    above = brightness > threshold
    if not above.any():
        return [], light
    # Found over a coarser grid, each cell bright where any of its texels is.
    step = max(math.ceil(width / WIDEST_PATCH_GRID), 1)
    rows, columns = math.ceil(height / step), math.ceil(width / step)
    padded = numpy.zeros((rows * step, columns * step), bool)
    padded[:height, :width] = above
    cells = _connected(padded.reshape(rows, step, columns, step).any(axis=(1, 3)))
    patch_of = numpy.repeat(numpy.repeat(cells, step, axis=0), step, axis=1)[:height, :width]
    patch_of = numpy.where(above, patch_of, -1)
    # What a texel above the threshold keeps, its color as it was.
    kept_share = numpy.where(above, threshold / numpy.maximum(brightness, 1e-30), 1.0)
    above_rows, above_columns = numpy.nonzero(above)
    labels = patch_of[above_rows, above_columns]
    excess = power[above_rows, above_columns] * (1.0 - kept_share[above_rows, above_columns])
    found, by_patch = numpy.unique(labels, return_inverse=True)
    excess_by_patch = numpy.bincount(by_patch, weights=excess, minlength=len(found))
    brightest = [
        patch
        for patch in numpy.argsort(-excess_by_patch, kind="stable")[:MOST_DOME_SUNS]
        if excess_by_patch[patch] >= SMALLEST_DOME_SUN_SHARE * whole
    ]
    cos_latitude = numpy.cos(latitude[above_rows])
    directions = numpy.stack(
        [
            cos_latitude * numpy.sin(longitude[above_columns]),
            numpy.sin(latitude[above_rows]),
            cos_latitude * numpy.cos(longitude[above_columns]),
        ],
        axis=1,
    )
    without = light.copy()
    suns = []
    for patch in brightest:
        in_patch = by_patch == patch
        patch_rows, patch_columns = above_rows[in_patch], above_columns[in_patch]
        towards = (directions[in_patch] * excess[in_patch, None]).sum(axis=0)
        towards /= numpy.linalg.norm(towards)
        taken = light[patch_rows, patch_columns] * (1.0 - kept_share[patch_rows, patch_columns])[:, None]
        irradiance = (taken * solid_angle[patch_rows, 0][:, None]).sum(axis=0)
        seen_across = float(solid_angle[patch_rows, 0].sum())
        half_angle = math.acos(max(1.0 - seen_across / (2.0 * math.pi), -1.0))
        suns.append(DomeSun(towards, half_angle, irradiance))
        without[patch_rows, patch_columns] -= taken
    return suns, without


def suns_of(environment: Any, texels: bytes) -> SunsOfAnImage:
    """The suns pulled out of `environment`'s image, as `DrawingTextures.environment` names it,
    from its `texels`. An 8-bit image's brightest texels are clipped at white, so its light all
    stays in the dome."""
    _, width, height, texture_format, _ = environment
    if texture_format != "rgba16_float":
        return SunsOfAnImage((), None)
    rgba = numpy.frombuffer(texels, dtype=numpy.float16).reshape(height, width, 4)
    suns, without = suns_of_an_image(rgba[..., :3].astype(numpy.float64))
    if not suns:
        return SunsOfAnImage((), None)
    out = rgba.copy()
    out[..., :3] = numpy.maximum(without, 0.0).astype(numpy.float16)
    return SunsOfAnImage(tuple(suns), out.tobytes())


def turned_into_the_stage(sun: DomeSun, into_the_image: "list[float]") -> DomeSun:
    """`sun` with the way to it in the stage's space, from the image's frame that
    `into_the_image`, nine numbers row by row, takes a stage direction into."""
    towards = numpy.linalg.solve(numpy.array(into_the_image, float).reshape(3, 3), sun.towards)
    return DomeSun(towards / numpy.linalg.norm(towards), sun.half_angle, sun.irradiance)


class DomeSuns:
    """The suns of the image a drawing's dome lights it from, pulled out once for each image."""

    def __init__(self) -> None:
        self._image: Any = None
        self._of_the_image = SunsOfAnImage((), None)

    def of_the_image(self, textures: Any) -> SunsOfAnImage:
        """The suns of `textures`' environment image in its own frame, and its texels without
        them."""
        environment = textures.environment
        image = None if environment is None else environment[:4]
        if image != self._image:
            self._of_the_image = (
                SunsOfAnImage((), None) if environment is None else suns_of(environment, textures.environment_texels())
            )
            self._image = image
        return self._of_the_image

    def in_the_stage(self, textures: Any) -> "list[DomeSun]":
        """The suns of `textures`' environment image, turned as its dome is."""
        environment = textures.environment
        if environment is None:
            return []
        return [turned_into_the_stage(sun, environment[4]) for sun in self.of_the_image(textures).suns]


#: The color pass's lighting by the dome's suns, inserted after its own lighting functions, with
#: the shadow views' binding in place of `THE_SHADOW_VIEWS_BINDING`.
DOME_SUN_READ_SLANG = """
// The light reflected towards the eye from a dome sun seen across a cone about `l`, its half
// angle's cosine and sine given, sending `irradiance` onto a surface facing it: scattered as
// from its middle, and reflected from the way in the cone nearest the mirror direction, the
// GGX lobe widened by the cone and scaled to keep its energy, as Karis lights a light of a
// size ("Real Shading in Unreal Engine 4", 2013).
float3 dome_sun_reflected(float3 n, float3 v, float3 l, float cos_half, float sin_half,
                          float3 irradiance, float3 diffuse, float3 f0, float alpha) {
    float n_dot_l = dot(n, l);
    if (n_dot_l <= -sin_half) return float3(0.0, 0.0, 0.0);
    float n_dot_v = max(dot(n, v), 1e-4);
    float3 mirrored = reflect(-v, n);
    float mirrored_dot_l = dot(mirrored, l);
    float3 seen = mirrored;
    float3 across = mirrored - l * mirrored_dot_l;
    if (mirrored_dot_l < cos_half && dot(across, across) > 1e-8) {
        seen = normalize(l * cos_half + normalize(across) * sin_half);
    }
    float n_dot_seen = dot(n, seen);
    float3 specular = float3(0.0, 0.0, 0.0);
    if (n_dot_seen > 0.0) {
        float3 h = normalize(seen + v);
        float widened = saturate(alpha + 0.5 * sin_half / max(cos_half, 1e-4));
        specular = fresnel_schlick(dot(h, v), f0) * distribution_ggx(max(dot(n, h), 0.0), alpha)
                 * (alpha * alpha) / (widened * widened)
                 * visibility_smith(n_dot_v, n_dot_seen, alpha) * n_dot_seen;
    }
    float3 scattered = (1.0 - fresnel_schlick(dot(normalize(l + v), v), f0)) * diffuse / PI
                     * saturate(n_dot_l);
    return (scattered + specular) * irradiance;
}

// The light the suns pulled out of the dome's image send, the dome's `radiance` scaling them:
// each dimmed by its shadow, or by the dome's `occlusion` where it has no tile of the atlas.
float3 dome_suns_reflected(float3 world, float3 surface_normal, float3 n, float3 v,
                           float3 radiance, float3 diffuse, float3 f0, float alpha,
                           float occlusion) {
    float3 light = float3(0.0, 0.0, 0.0);
    for (uint sun = 0u; sun < MOST_DOME_SUNS; sun++) {
        uint entry_texel = dome_sun_entry(sun);
        float4 entry = texel_of(THE_SHADOW_VIEWS_BINDING, entry_texel);
        if (entry.w < 0.5) break;
        float4 towards = texel_of(THE_SHADOW_VIEWS_BINDING, entry_texel + 1u);
        float4 irradiance = texel_of(THE_SHADOW_VIEWS_BINDING, entry_texel + 2u);
        float3 l = towards.xyz;
        float3 sent = radiance * irradiance.rgb;
        if (dot(n, l) <= -irradiance.w || !any(sent > 0.0)) continue;
        sent *= entry.x < 0.0 ? occlusion
                              : shadow_reaching(entry_texel, world, surface_normal, l, world);
        light += dome_sun_reflected(n, v, l, towards.w, irradiance.w, sent, diffuse, f0, alpha);
    }
    return light;
}
"""
