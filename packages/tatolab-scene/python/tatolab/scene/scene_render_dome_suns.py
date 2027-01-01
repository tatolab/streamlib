# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The suns a Scene Render pulls out of its dome's image: each bright patch of the image, a
softbox or a lamp or the sun itself, lit as a distant light that casts a soft shadow and a
highlight, so a piece under a studio dome throws its shadow away from the softbox and hides the
softbox's reflection from the floor beside it.

The patches are the image's light above a threshold, `DOME_SUN_THRESHOLD_TIMES_MEAN` times its
mean, grouped where they touch; each one's light above the threshold is a sun, shining from the
way its light comes, as wide as the patch is seen, as Blender's EEVEE pulls its world's sun out
above a threshold. The dome is still prefiltered from the whole image. The suns' light is
prefiltered again into cubes of its own, a sun to each channel, and the color pass and every
MaterialX pass dim each sun's share of the dome's light by its shadow rather than by the ambient
occlusion the rest of the dome takes.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Any

import numpy

#: The most suns pulled out of one image; the light of the rest stays in the dome.
MOST_DOME_SUNS = 2
#: How many channels the image of the suns' light has, one for each sun, the rest left dark.
SUNS_IMAGE_CHANNELS = 4
#: Light this many times the image's mean radiance is a patch's.
DOME_SUN_THRESHOLD_TIMES_MEAN = 4.0
#: The least share of the image's light a patch carries to be lit as a sun.
SMALLEST_DOME_SUN_SHARE = 0.01
#: The widest the grid the patches are found over is, in cells.
WIDEST_PATCH_GRID = 512

#: How a texel's red, green and blue weigh in its brightness.
LUMINANCE = numpy.array([0.2126, 0.7152, 0.0722])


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
    """The suns pulled out of one image, in its own frame, and the texels of an image of their
    light, `SUNS_IMAGE_FORMAT`, each sun's brightness in its own channel; `None` where no sun
    was pulled out."""

    suns: "tuple[DomeSun, ...]"
    suns_texels: "bytes | None"


#: The format of the image of the suns' light: a sun's brightness in each channel.
SUNS_IMAGE_FORMAT = "rgba16_float"


def _directions_of(height: int, width: int) -> "tuple[numpy.ndarray, numpy.ndarray]":
    """Each row's latitude and each column's longitude across a latitude-longitude image laid
    out as OpenEXR lays one: +Y its top row, +Z the middle and +X a quarter of the way across."""
    latitude = (0.5 - (numpy.arange(height) + 0.5) / height) * math.pi
    longitude = (0.5 - (numpy.arange(width) + 0.5) / width) * 2.0 * math.pi
    return latitude, longitude


def _connected(mask: "numpy.ndarray") -> "numpy.ndarray":
    """Each cell of `mask` labeled by the smallest index of the cells it touches through
    others, across and down, wrapping around from the last column to the first; cells outside
    it labeled -1."""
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
    brightest first, in the image's frame, and an image of their light, each sun's brightness
    in its own of `SUNS_IMAGE_CHANNELS` channels."""
    height, width, _ = light.shape
    taken_by_sun = numpy.zeros((height, width, SUNS_IMAGE_CHANNELS))
    latitude, longitude = _directions_of(height, width)
    solid_angle = numpy.cos(latitude)[:, None] * (2.0 * math.pi / width) * (math.pi / height)
    brightness = light @ LUMINANCE
    power = brightness * solid_angle
    whole = float(power.sum())
    if whole <= 0.0:
        return [], taken_by_sun
    threshold = DOME_SUN_THRESHOLD_TIMES_MEAN * whole / (4.0 * math.pi)
    above = brightness > threshold
    if not above.any():
        return [], taken_by_sun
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
    suns = []
    for number, patch in enumerate(brightest):
        in_patch = by_patch == patch
        patch_rows, patch_columns = above_rows[in_patch], above_columns[in_patch]
        towards = (directions[in_patch] * excess[in_patch, None]).sum(axis=0)
        towards /= numpy.linalg.norm(towards)
        taken = light[patch_rows, patch_columns] * (1.0 - kept_share[patch_rows, patch_columns])[:, None]
        irradiance = (taken * solid_angle[patch_rows, 0][:, None]).sum(axis=0)
        seen_across = float(solid_angle[patch_rows, 0].sum())
        half_angle = math.acos(max(1.0 - seen_across / (2.0 * math.pi), -1.0))
        suns.append(DomeSun(towards, half_angle, irradiance))
        taken_by_sun[patch_rows, patch_columns, number] = taken @ LUMINANCE
    return suns, taken_by_sun


def may_hold_suns(environment: Any) -> bool:
    """Whether the image of `environment`, as `DrawingTextures.environment` names it, may hold suns:
    an 8-bit image's brightest texels are clipped at white, so its light all stays in the dome."""
    return environment is not None and environment[3] == "rgba16_float"


def suns_of(environment: Any, texels: bytes) -> SunsOfAnImage:
    """The suns pulled out of `environment`'s image, as `DrawingTextures.environment` names it,
    from its `texels`."""
    _, width, height, _, _ = environment
    if not may_hold_suns(environment):
        return SunsOfAnImage((), None)
    rgba = numpy.frombuffer(texels, dtype=numpy.float16).reshape(height, width, 4)
    suns, taken_by_sun = suns_of_an_image(rgba[..., :3].astype(numpy.float64))
    if not suns:
        return SunsOfAnImage((), None)
    return SunsOfAnImage(tuple(suns), taken_by_sun.astype(numpy.float16).tobytes())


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
        """The suns of `textures`' environment image in its own frame, and the image of their
        light."""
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


#: The least share of the dome's light a sun's shadow is read for: below it, the dome's ambient
#: occlusion stands for its shadow, a difference too small to show.
SMALLEST_VISIBLE_SUN_SHARE = 0.02
#: The bindings of the cubes of the suns' light, prefiltered as the dome's are, a sun to each
#: channel.
SUNS_SPECULAR_BINDING = "dome_suns_specular"
SUNS_IRRADIANCE_BINDING = "dome_suns_irradiance"

_DOME_SUNS_READ_SLANG = f"""
// Whether the dome's image may hold suns.
static const bool THE_DOME_HOLDS_SUNS = true;
static const float SMALLEST_VISIBLE_SUN_SHARE = {SMALLEST_VISIBLE_SUN_SHARE};
[[vk::binding(THE_SUNS_SPECULAR_BINDING_NUMBER, 0)]] SamplerCube {SUNS_SPECULAR_BINDING};
[[vk::binding(THE_SUNS_IRRADIANCE_BINDING_NUMBER, 0)]] SamplerCube {SUNS_IRRADIANCE_BINDING};

// The point the dome lights, its surface's own normal, and how much of each sun's light reaches
// it, below 0 until its shadow is read, by a spiral turned for the point's pixel.
static float3 dome_lit_point;
static float3 dome_lit_normal;
static float2 dome_lit_spiral_turn;
static float4 dome_suns_lit = float4(-1.0, -1.0, -1.0, -1.0);
// The most of a sun's light that what lies close around the point lets through. The occlusion of the
// dome may also be of what hides the sky farther off, which the sun's own shadow tells.
static float dome_suns_let_through = 1.0;

// Light the point `world`, whose surface's own normal is `surface_normal`, drawn at `pixel`, from
// here on. A stage calls it before it reads the dome's light.
void dome_light_reaches(float3 world, float3 surface_normal, float2 pixel) {{
    dome_lit_point = world;
    dome_lit_normal = surface_normal;
    dome_lit_spiral_turn = spiral_turn_at(pixel);
}}

// `dome`, light read from one of the dome's cubes, dimmed by `occlusion`. The share `suns` holds of it,
// each sun's brightness read the same way from the suns' own cube, is dimmed by the sun's shadow
// instead, and by no less than what lies close around the point, too near for the shadow's texels to
// tell apart. A sun without a tile of the shadow atlas keeps the dome's occlusion; so does one whose
// share, so dimmed, is too small to show, which spares its shadow's reading.
float3 dome_light_past_its_shadows(float3 dome, float4 suns, float occlusion) {{
    float3 brightness = float3(0.2126, 0.7152, 0.0722);
    float least = SMALLEST_VISIBLE_SUN_SHARE * dot(dome, brightness);
    float3 light = dome * occlusion;
    float sun_occlusion = max(occlusion, dome_suns_let_through);
    for (uint sun = 0u; sun < MOST_DOME_SUNS; sun++) {{
        if (suns[sun] * sun_occlusion <= least) continue;
        uint entry_texel = dome_sun_entry(sun);
        float4 entry = texel_of(THE_SHADOW_VIEWS_BINDING, entry_texel);
        // No tile, or no such sun.
        if (entry.x < 0.0 || entry.w < 0.5) continue;
        if (dome_suns_lit[sun] < 0.0) {{
            float3 towards = texel_of(THE_SHADOW_VIEWS_BINDING, entry_texel + 1u).xyz;
            spiral_turn = dome_lit_spiral_turn;
            dome_suns_lit[sun] = shadow_reaching_of(true, entry_texel, dome_lit_point, dome_lit_normal,
                                                    towards, dome_lit_point);
        }}
        float3 irradiance = texel_of(THE_SHADOW_VIEWS_BINDING, entry_texel + 2u).rgb;
        float3 share = min(suns[sun] * irradiance / max(dot(irradiance, brightness), 1e-12), dome);
        light += share * (min(dome_suns_lit[sun], sun_occlusion) - occlusion);
    }}
    return max(light, 0.0);
}}

// The light of the prefiltered `dome` around `direction` at `level`, as much of it as reaches
// the point past what blocks it, `occlusion` the share of the dome's own that does.
float3 dome_reflection_reaching(SamplerCube dome, float3 direction, float level, float occlusion) {{
    if (!THE_DOME_HOLDS_SUNS) return dome.SampleLevel(direction, level).rgb * occlusion;
    return dome_light_past_its_shadows(dome.SampleLevel(direction, level).rgb,
                                       {SUNS_SPECULAR_BINDING}.SampleLevel(direction, level), occlusion);
}}

// The light the dome sends over the hemisphere about `n`, from its `dome` irradiance, as
// `dome_reflection_reaching` reads its reflection.
float3 dome_irradiance_reaching(SamplerCube dome, float3 n, float occlusion) {{
    if (!THE_DOME_HOLDS_SUNS) return dome.SampleLevel(n, 0.0).rgb * occlusion;
    return dome_light_past_its_shadows(dome.SampleLevel(n, 0.0).rgb,
                                       {SUNS_IRRADIANCE_BINDING}.SampleLevel(n, 0.0), occlusion);
}}
"""


def dome_suns_read_slang(first_binding_number: int, shadow_views_binding: str) -> str:
    """The reading of the dome's light in its suns' shadows, inserted after the shadows' own: the
    suns' cubes bound at `first_binding_number` and the one after, and their entries read from
    the shadow views bound as `shadow_views_binding`."""
    return (
        _DOME_SUNS_READ_SLANG.replace("THE_SUNS_SPECULAR_BINDING_NUMBER", str(first_binding_number))
        .replace("THE_SUNS_IRRADIANCE_BINDING_NUMBER", str(first_binding_number + 1))
        .replace("THE_SHADOW_VIEWS_BINDING", shadow_views_binding)
    )
