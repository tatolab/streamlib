# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which of a drawing's lights cast the shadows the shadow atlas has tiles for, `scene_render_shadows`
drawing them: each light as its record holds it, and how much each counts for in the scene."""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Any, Sequence

import numpy

from . import _native
from .scene_render_dome_suns import LUMINANCE, MOST_DOME_SUNS, DomeSun

#: How many tiles the shadow atlas holds along each side.
SHADOW_ATLAS_TILES = 4
#: The most tiles one drawing's lights take.
MOST_SHADOW_TILES = SHADOW_ATLAS_TILES * SHADOW_ATLAS_TILES

#: The least a light but a distant one counts for in the scene, beside the one that counts for the
#: most, that its shadow is drawn for, each shadow costing every pixel the light reaches. A light
#: that counts for less lights through what stands in its way, too faint to show it.
FAINTEST_SHADOWED_SHARE = 0.05
#: The least of what the brightest light there sends it that a sphere or spot light sends some mesh,
#: that its shadow is drawn for however little it counts for in the scene: a headlight lights only what
#: stands before it, and shining through that shows.
LEAST_SHARE_NEARBY = 0.25
#: The most meshes the lights are measured at, picked evenly from a scene of more: a light moving
#: is measured again every frame.
MOST_MESHES_MEASURED_AT = 1024

#: The light kinds a light record names.
DISTANT, SPHERE, RECT, DISK, DOME = range(5)


@dataclass(frozen=True)
class ShadowedLight:
    """One light as its record holds it, for laying out its shadow."""

    index: int
    kind: int
    intensity: float
    cone_cosine: float
    size: float
    position: "numpy.ndarray"
    facing: "numpy.ndarray"
    #: How soft its shadow's edges are, as a multiple of how soft its size makes them.
    shadow_softness: float = 1.0
    casts_shadow: bool = True

    @property
    def power(self) -> float:
        """How brightly it shines along its axis, up to a constant: a sphere light's record holds
        that, and a rect or disk light's radiance times the area it shines from. A distant light
        outshines every other."""
        radius = max(self.size, 0.01)
        if self.kind == DISTANT:
            return math.inf
        if self.kind == SPHERE:
            return self.intensity
        if self.kind == RECT:
            # The record holds half the square root of its area.
            return self.intensity * 4.0 * radius * radius
        return self.intensity * math.pi * radius * radius

    @property
    def tiles(self) -> int:
        return 6 if self.kind == SPHERE and self.cone_cosine < -1.5 else 1

    @property
    def softness(self) -> float:
        """How wide its shadow is drawn as if it shone from: its radius, or for a distant light
        the tangent of half the angle it is seen across, times its `shadow_softness`."""
        return self.size * self.shadow_softness


def lights_of(textures: Any) -> "list[ShadowedLight]":
    """Every light of `textures` but its dome lights, read from its records."""
    texels = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
    first, count, each = textures.first_light_texel, len(textures.lights), _native.DrawingTextures.TEXELS_PER_LIGHT
    # Read together: a light that moves has every light read again each frame.
    records = texels[first : first + count * each].reshape(count, each, 4).astype(numpy.float64)
    lights = []
    for index, (kind, intensity, cone_cosine, size) in enumerate(records[:, 0].tolist()):
        if round(kind) == DOME:
            continue
        # Below 0 for a light that casts no shadow.
        shadow_softness = float(records[index, 3, 3])
        lights.append(
            ShadowedLight(
                index,
                round(kind),
                intensity,
                cone_cosine,
                size,
                records[index, 2, :3],
                records[index, 3, :3],
                max(shadow_softness, 0.0),
                shadow_softness >= 0.0,
            )
        )
    return lights


def shadow_softness_of_the_dome(textures: Any) -> float:
    """How soft the shadows of the suns of `textures`' environment image are, as a multiple of how
    soft their size makes them, as the dome light lit from it says: below 0 where it casts none."""
    texels = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
    for index in range(len(textures.lights)):
        at = textures.first_light_texel + index * _native.DrawingTextures.TEXELS_PER_LIGHT
        # The one dome its record says is lit from the image.
        if round(float(texels[at, 0])) == DOME and texels[at + 1, 3] > 0.5:
            return float(texels[at + 3, 3])
    return 1.0


def sun_reaching_the_scene(sun: DomeSun, dome_radiance: "Sequence[float]") -> float:
    """How much light `sun` sends onto a surface facing it, its dome's color and intensity
    scaling it, by its brightness, on the scale of a light's power over its distance squared."""
    return float(numpy.dot(sun.irradiance * numpy.asarray(dome_radiance, float), LUMINANCE))


def meshes_measured_at(textures: Any) -> "numpy.ndarray":
    """The middle of each mesh of `textures` and half as far as its box reaches, a row each, at
    most `MOST_MESHES_MEASURED_AT` of them."""
    spheres = numpy.frombuffer(textures.mesh_spheres, dtype="<f4").reshape(-1, 4)
    return spheres[:: max(math.ceil(len(spheres) / MOST_MESHES_MEASURED_AT), 1)].astype(numpy.float64)


def counting_for(
    lights: "Sequence[ShadowedLight]", suns: "Sequence[DomeSun]", dome_radiance: "Sequence[float]", meshes: "numpy.ndarray"
) -> "tuple[list[float], list[float]]":
    """How much each of `lights`, and then each of `suns`, counts for in the scene of `meshes`: the
    light it sends a mesh as a share of what the brightest there sends it, averaged over the
    meshes, so a lamp counts for the room it stands in however wide a sky surrounds it. A light
    is as bright as its power over its distance squared, no nearer than half a mesh's own size.
    A distant light outshines every other, and none is measured beside it. Then the same of the
    mesh each sends the largest share of what the brightest there does."""
    reaching = numpy.zeros((len(lights) + len(suns), len(meshes)))
    near = [at for at, light in enumerate(lights) if light.kind != DISTANT]
    if near:
        # The squares of the distances, from the middle of the lights for their numbers to stay small.
        places = numpy.array([lights[at].position for at in near])
        middle = places.mean(axis=0)
        places, middles = places - middle, meshes[:, :3] - middle
        apart = (places**2).sum(axis=1)[:, None] + (middles**2).sum(axis=1) - 2.0 * places @ middles.T
        no_nearer = numpy.maximum(0.5 * meshes[:, 3], 1e-3) ** 2
        reaching[near] = numpy.array([lights[at].power for at in near])[:, None] / numpy.maximum(apart, no_nearer)
    for number, sun in enumerate(suns):
        reaching[len(lights) + number] = sun_reaching_the_scene(sun, dome_radiance)
    brightest = numpy.maximum(reaching.max(axis=0, initial=0.0), 1e-30)
    of_the_brightest = reaching / brightest
    shares = of_the_brightest.mean(axis=1)
    counts = [math.inf if light.kind == DISTANT else share for light, share in zip(lights, shares, strict=False)] + [
        *shares[len(lights) :]
    ]
    return counts, of_the_brightest.max(axis=1, initial=0.0).tolist()


def casting_shadows(
    lights: "Sequence[ShadowedLight]",
    meshes: "numpy.ndarray",
    suns: "Sequence[DomeSun]" = (),
    dome_radiance: "Sequence[float]" = (0.0, 0.0, 0.0),
    faces_are_traced: bool = False,
) -> "tuple[list[ShadowedLight], list[int]]":
    """The lights, and the dome's suns by their number, that cast a shadow over the scene of
    `meshes`: those that count for the most in it first, while their tiles fit in the atlas, and
    none counting for less than `FAINTEST_SHADOWED_SHARE` of what the one counting for the most
    does, whose shadow cannot show beside it, unless it is a sphere or spot light that sends some mesh
    `LEAST_SHARE_NEARBY` of what the brightest there does. A light whose shadow is turned off casts none and
    takes no tiles. While rays find the shadows of the rect and disk lights, `faces_are_traced`, the
    surfaces read no tile of theirs, so the others' tiles come first."""
    suns = suns[:MOST_DOME_SUNS]
    counts, nearby = counting_for(lights, suns, dome_radiance, meshes)
    candidates: "list[tuple[float, bool, int, int]]" = [
        (count, False, at, light.tiles if light.casts_shadow else 0)
        for at, (light, count) in enumerate(zip(lights, counts, strict=False))
    ]
    candidates += [(count, True, number, 1) for number, count in enumerate(counts[len(lights) :])]
    # A distant light is lit beside the rest, never measured against them.
    most = max((count for count, *_ in candidates if count < math.inf), default=0.0)
    chosen_lights: "list[ShadowedLight]" = []
    chosen_suns: "list[int]" = []
    tiles = 0

    def place_in_line(candidate: "tuple[float, bool, int, int]") -> "tuple[bool, float, bool, int]":
        count, is_sun, at, _ = candidate
        return faces_are_traced and not is_sun and lights[at].kind in (RECT, DISK), -count, is_sun, at

    for count, is_sun, at, needed in sorted(candidates, key=place_in_line):
        shows_nearby = not is_sun and lights[at].kind == SPHERE and nearby[at] >= LEAST_SHARE_NEARBY
        if (count < FAINTEST_SHADOWED_SHARE * most and not shows_nearby) or not needed or tiles + needed > MOST_SHADOW_TILES:
            continue
        if is_sun:
            chosen_suns.append(at)
        else:
            chosen_lights.append(lights[at])
        tiles += needed
    return chosen_lights, chosen_suns
