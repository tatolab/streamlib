# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shadows Scene Render's lights cast: each shadowed light's view of the scene drawn into
tiles of one shadow atlas, read by the surfaces with soft edges that widen with distance from
the caster.

Every light casts a shadow, the most powerful first, while the atlas has tiles for them: a
distant light takes one tile, looking along it over the whole scene; a spot light one, as wide as
its cone; a rect or disk light one, `FACING_LIGHT_FIELD_OF_VIEW_DEGREES` wide about the way it
faces; and a sphere light without a cone six, one for each face of a cube around it. The rest
light without a shadow, as does a light whose `inputs:shadow:enable` is false.

The views are laid out from the drawing alone, never from the camera, so a moving camera sees
the same shadows, and the atlas is drawn again only when a new drawing is taken up: when a light
or something in its view changed. Every tile is drawn by one instanced draw, each instance
landing in its own tile.

Camera cards cast into a second, coarser atlas of the same tiles instead, drawn every frame,
since their videos change every frame: each card shadow's caster, a copy of its card cut out by
its mask and pushed into relief by its depth picture, as each tile's view sees it. A light's
shadow over a surface is what the two atlases leave of it.

The suns pulled out of the dome's image (`scene_render_dome_suns`) cast their shadows as distant
lights do, from the tiles the lights leave; a sun left without one is dimmed by the ambient
occlusion as the rest of the dome is.

The edges follow percentage-closer soft shadows (Fernando, "Percentage-Closer Soft Shadows",
NVIDIA 2005), as Filament's and EEVEE's soft shadows do: a blocker search finds how far the
caster is from the light, which sets the width of the filter over the atlas.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from typing import TYPE_CHECKING, Any, Sequence

import numpy

from tatolab.sdk import log

from . import _native
from .scene_render_dome_suns import LUMINANCE, MOST_DOME_SUNS, DomeSun, DomeSuns
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE, TexelsCopiedInOnTheGpu
from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, FramePass

if TYPE_CHECKING:
    from .scene_render_shadow_tiles import TilesInTurns

#: The scene's `flags`: which frame of the anti-aliasing's jitter this one is, in the three
#: bits from this one up; 0 where the picture is not anti-aliased.
JITTER_PHASE_SHIFT = 5
#: How many texels wide and high each tile of the shadow atlas is.
SHADOW_TILE_SIZE = 1024
#: How many tiles the shadow atlas holds along each side.
SHADOW_ATLAS_TILES = 4
SHADOW_ATLAS_SIZE = SHADOW_TILE_SIZE * SHADOW_ATLAS_TILES
#: The most tiles one drawing's lights take.
MOST_SHADOW_TILES = SHADOW_ATLAS_TILES * SHADOW_ATLAS_TILES

#: Each texel of the atlas holds `1 / (1 + d)`, `d` the depth along the light's view of the
#: nearest caster, so a texel nothing was drawn into, cleared to 0, is as far as can be.
SHADOW_ATLAS_FORMAT = "r32_float"
SHADOW_VIEWS_FORMAT = "rgba32_float"
SHADOW_DEPTH_ATTACHMENT_FORMAT = "depth32_float"
SHADOW_DEPTH_ATTACHMENT_USAGE = ["depth_attachment"]

#: The least a light but a distant one counts for in the scene, beside the one that counts for the
#: most, that its shadow is drawn for, each shadow costing every pixel the light reaches. A light
#: that counts for less lights through what stands in its way, too faint to show it.
FAINTEST_SHADOWED_SHARE = 0.05
#: The most meshes the lights are measured at, picked evenly from a scene of more: a light moving
#: is measured again every frame.
MOST_MESHES_MEASURED_AT = 1024

#: The bindings the shadow pass and the surfaces read the views and the atlas through.
SHADOW_VIEWS_BINDING = "shadow_views"
SHADOW_ATLAS_BINDING = "shadow_atlas"

#: The card shadow atlas: the tiles of the shadow atlas again, coarser, holding only the shadows
#: camera cards cast, drawn each frame as their videos change. Each texel holds the nearest
#: card's `1 / (1 + d)` and the strength of its shadow; one nothing was drawn into holds 0.
CARD_SHADOW_TILE_SIZE = 512
CARD_SHADOW_ATLAS_SIZE = CARD_SHADOW_TILE_SIZE * SHADOW_ATLAS_TILES
CARD_SHADOW_ATLAS_FORMAT = "rg16_float"
CARD_SHADOW_ATLAS_BINDING = "card_shadow_atlas"
#: The atlas's sampler: its depths are read as they are, and compared before they are weighed,
#: which also keeps it readable where a 32-bit float texture cannot be filtered.
SHADOW_ATLAS_SAMPLER = {"filter": "nearest"}

#: How many texels one tile's view takes after the lights' entries: the four rows taking a point
#: to the tile's clip space, the row taking it to its depth along the view, then how many of the
#: tile's texture coordinates a unit of the scene spans at unit depth (at any depth, for an
#: orthographic view) and whether the view is a perspective one.
TEXELS_PER_SHADOW_TILE = 6
#: How many texels each of the dome's suns takes after the lights' entries: its entry, as a
#: light's, with 1 in its last place; the way to it; and the light it sends onto a surface
#: facing it.
TEXELS_PER_DOME_SUN = 3
#: How many texels after the lights' entries the first tile's view lies.
FIRST_TILE_AFTER_THE_LIGHTS = MOST_DOME_SUNS * TEXELS_PER_DOME_SUN

#: The light kinds a light record names.
DISTANT, SPHERE, RECT, DISK, DOME = range(5)
#: How wide the one view of a rect or disk light is about the way it faces, where the atlas has no
#: tiles left for `VIEWS_OF_A_HALF`. What it lights farther to its sides has no shadow then.
FACING_LIGHT_FIELD_OF_VIEW_DEGREES = 120.0
#: How many views see the whole half a rect or disk light shines into: one the way it faces, and
#: one to each side.
VIEWS_OF_A_HALF = 5
#: How wide each view of a light seen through several is: a little past a cube's face, so a soft
#: edge read near a face's border stays inside its tile.
CUBE_FACE_FIELD_OF_VIEW_DEGREES = math.degrees(2.0 * math.atan(1.1))
#: What such a view's rows scale the way to its sides by.
FOCAL_OF_A_CUBE_FACE = 1.0 / 1.1
#: The widest a spot light's view is; a cone wider than this lights past it without a shadow.
WIDEST_SPOT_FIELD_OF_VIEW_DEGREES = 150.0
#: The narrowest, which a spot whose cone closes to nothing is seen through.
NARROWEST_SPOT_FIELD_OF_VIEW_DEGREES = 1.0
#: The nearest a perspective view draws, in the scene's units.
NEAREST_SHADOW_DEPTH = 0.01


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
    lights = []
    for index in range(len(textures.lights)):
        at = textures.first_light_texel + index * _native.DrawingTextures.TEXELS_PER_LIGHT
        kind, intensity, cone_cosine, size = (float(value) for value in texels[at])
        if round(kind) == DOME:
            continue
        # Below 0 for a light that casts no shadow.
        shadow_softness = float(texels[at + 3, 3])
        lights.append(
            ShadowedLight(
                index,
                round(kind),
                intensity,
                cone_cosine,
                size,
                texels[at + 2, :3].astype(numpy.float64),
                texels[at + 3, :3].astype(numpy.float64),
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
) -> "list[float]":
    """How much each of `lights`, and then each of `suns`, counts for in the scene of `meshes`: the
    light it sends a mesh as a share of what the brightest there sends it, averaged over the
    meshes, so a lamp counts for the room it stands in however wide a sky surrounds it. A light
    is as bright as its power over its distance squared, no nearer than half a mesh's own size.
    A distant light outshines every other, and none is measured beside it."""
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
    shares = (reaching / brightest).mean(axis=1)
    return [math.inf if light.kind == DISTANT else share for light, share in zip(lights, shares, strict=False)] + [
        *shares[len(lights) :]
    ]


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
    does, whose shadow cannot show beside it. A light whose shadow is turned off casts none and
    takes no tiles. While rays find the shadows of the rect and disk lights, `faces_are_traced`, the
    surfaces read no tile of theirs, so the others' tiles come first."""
    suns = suns[:MOST_DOME_SUNS]
    counts = counting_for(lights, suns, dome_radiance, meshes)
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
        if count < FAINTEST_SHADOWED_SHARE * most or not needed or tiles + needed > MOST_SHADOW_TILES:
            continue
        if is_sun:
            chosen_suns.append(at)
        else:
            chosen_lights.append(lights[at])
        tiles += needed
    return chosen_lights, chosen_suns


def views_of_each(lights: "Sequence[ShadowedLight]", tiles_left: int) -> "list[int]":
    """How many views each of `lights`, which cast a shadow, is seen through: its `tiles`, or
    `VIEWS_OF_A_HALF` for as many of the first rect and disk lights as `tiles_left` holds."""
    views = []
    for light in lights:
        more = VIEWS_OF_A_HALF - light.tiles if light.kind in (RECT, DISK) else 0
        if more > tiles_left:
            more = 0
        tiles_left -= more
        views.append(light.tiles + more)
    return views


def places_of(holders: "Sequence[tuple[Any, int]]", held_before: "Sequence[Any]") -> "list[int]":
    """The first tile of each of `holders`, each beside how many it takes one after another: where it
    was in `held_before`, as `ShadowViews.held_by` tells it, and the first that are free for any
    other; every one in line where that leaves no room."""
    places: "list[int | None]" = [None] * len(holders)
    taken = [False] * MOST_SHADOW_TILES
    for at, (holder, views) in enumerate(holders):
        first = next((tile for tile, held in enumerate(held_before) if held == (*holder, 0, views)), None)
        if first is not None:
            places[at] = first
            taken[first : first + views] = [True] * views
    for at, (_, views) in enumerate(holders):
        if places[at] is not None:
            continue
        free = (first for first in range(MOST_SHADOW_TILES - views + 1) if not any(taken[first : first + views]))
        first = next(free, None)
        if first is None:
            in_line = numpy.cumsum([0, *(views for _, views in holders)])
            return in_line[: len(holders)].tolist()
        places[at] = first
        taken[first : first + views] = [True] * views
    return [place for place in places if place is not None]


def _axes_facing(forward: "numpy.ndarray") -> "tuple[numpy.ndarray, numpy.ndarray]":
    """A right and an up axis square to `forward` and to each other."""
    helper = numpy.array([0.0, 1.0, 0.0]) if abs(forward[1]) < 0.9 else numpy.array([0.0, 0.0, 1.0])
    right = numpy.cross(forward, helper)
    right /= numpy.linalg.norm(right)
    return right, numpy.cross(right, forward)


def _row(axis: "numpy.ndarray", origin: "numpy.ndarray", scale: float = 1.0) -> "list[float]":
    """The row taking a point `p` to `scale * axis . (p - origin)`."""
    return [*(axis * scale), -scale * float(axis @ origin)]


def perspective_tile(
    position: "numpy.ndarray",
    forward: "numpy.ndarray",
    field_of_view_degrees: float,
    bounds: "tuple[numpy.ndarray, float]",
    right: "numpy.ndarray | None" = None,
) -> "list[list[float]]":
    """The texels of a view from `position` along `forward`, `field_of_view_degrees` wide and
    reaching over the sphere `bounds`, its center and radius. Its tile's sides lie along `right`,
    square to `forward`, where it is given."""
    forward = forward / numpy.linalg.norm(forward)
    if right is None:
        right, up = _axes_facing(forward)
    else:
        up = numpy.cross(right, forward)
    focal = 1.0 / math.tan(math.radians(field_of_view_degrees) / 2.0)
    center, radius = bounds
    # The bounds' depths along the view, which a point off its axis lies nearer at than its
    # distance.
    ahead = float(forward @ (center - position))
    far = max(ahead + radius, NEAREST_SHADOW_DEPTH * 2.0)
    near = max(ahead - radius, NEAREST_SHADOW_DEPTH)
    if near >= far:
        near = NEAREST_SHADOW_DEPTH
    depth = _row(forward, position)
    # Vulkan's clip z runs 0 at near to 1 at far, divided by w, the depth.
    z = [value * far / (far - near) for value in depth]
    z[3] -= far * near / (far - near)
    return [
        _row(right, position, focal),
        _row(up, position, focal),
        z,
        depth,
        depth,
        [focal / 2.0, 1.0, near, 0.0],
    ]


def orthographic_tile(forward: "numpy.ndarray", bounds: "tuple[numpy.ndarray, float]") -> "list[list[float]]":
    """The texels of a view along `forward` over the whole sphere `bounds`, its center and
    radius, as a distant light sees the scene."""
    forward = forward / numpy.linalg.norm(forward)
    right, up = _axes_facing(forward)
    center, radius = bounds
    radius = max(radius, 1e-3)
    eye = center - forward * radius
    depth = _row(forward, eye)
    return [
        _row(right, center, 1.0 / radius),
        _row(up, center, 1.0 / radius),
        [value / (2.0 * radius) for value in depth],
        [0.0, 0.0, 0.0, 1.0],
        depth,
        [1.0 / (2.0 * radius), 0.0, 0.0, 0.0],
    ]


#: The ways a sphere light's six views look, in the order the surfaces pick them by: +X,
#: -X, +Y, -Y, +Z, -Z.
CUBE_FACES = [numpy.array(axis, float) for axis in ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1))]


class TilesHeld:
    """The views of the lights last laid out, each worked out again only for a light that moved."""

    def __init__(self) -> None:
        self._held: "dict[int, tuple[Any, list[list[list[float]]]]]" = {}

    def of(self, light: ShadowedLight, bounds: "tuple[numpy.ndarray, float]", views: int) -> "list[list[list[float]]]":
        """`tiles_of` these."""
        center, radius = bounds
        told = (
            light.kind, light.cone_cosine, light.position.tobytes(), light.facing.tobytes(), center.tobytes(), radius, views,
        )
        held = self._held.get(light.index)
        if held is None or held[0] != told:
            held = self._held[light.index] = (told, tiles_of(light, bounds, views))
        return held[1]


def tiles_of(light: ShadowedLight, bounds: "tuple[numpy.ndarray, float]", views: int) -> "list[list[list[float]]]":
    """The `views` views `light`'s tiles hold, each as its texels."""
    if light.kind == DISTANT:
        return [orthographic_tile(light.facing, bounds)]
    if views == VIEWS_OF_A_HALF:
        forward = light.facing / numpy.linalg.norm(light.facing)
        right, up = _axes_facing(forward)
        # In the order the color pass picks them by, each turned as the cube is, whose faces they
        # are: a tile turned otherwise misses its face's corners.
        return [
            perspective_tile(light.position, way, CUBE_FACE_FIELD_OF_VIEW_DEGREES, bounds, across)
            for way, across in ((forward, right), (right, up), (-right, up), (up, right), (-up, right))
        ]
    if views == 6:
        return [perspective_tile(light.position, face, CUBE_FACE_FIELD_OF_VIEW_DEGREES, bounds) for face in CUBE_FACES]
    if light.kind == SPHERE:
        cone = math.degrees(math.acos(min(max(light.cone_cosine, -1.0), 1.0)))
        wide = min(max(2.0 * cone * 1.1, NARROWEST_SPOT_FIELD_OF_VIEW_DEGREES), WIDEST_SPOT_FIELD_OF_VIEW_DEGREES)
        return [perspective_tile(light.position, light.facing, wide, bounds)]
    return [perspective_tile(light.position, light.facing, FACING_LIGHT_FIELD_OF_VIEW_DEGREES, bounds)]


@dataclass(frozen=True)
class ShadowViews:
    """The shadow views texture's texels, `DATA_TEXTURE_WIDTH` to a row, and how many tiles of
    the atlas they lay out.

    Its first texel for each light of the drawing, by its index, holds the first of its tiles,
    or -1 for a light without a shadow, how many tiles it takes, and its softness. The dome's
    suns' `TEXELS_PER_DOME_SUN` texels follow, `MOST_DOME_SUNS` of them, zero for a sun the
    dome has not. Each tile's `TEXELS_PER_SHADOW_TILE` texels follow, tile by tile; tile `t`
    lies at column `t % SHADOW_ATLAS_TILES` and row `t // SHADOW_ATLAS_TILES` of the atlas."""

    texels: "numpy.ndarray"
    rows: int
    tiles: int
    #: What each tile is a view of, `None` for one left empty, which a light keeps while it is drawn.
    held_by: "tuple[Any, ...]" = ()
    #: How many lights it holds an entry for.
    lights: int = 0


def shadow_views_of(
    textures: Any,
    suns: "Sequence[DomeSun]" = (),
    casting: bool = True,
    faces_are_traced: bool = False,
    held_before: "tuple[Any, ...]" = (),
    tiles_held: "TilesHeld | None" = None,
) -> ShadowViews:
    """The views of `textures`' shadowed lights and of the suns of its dome, `suns`, which share
    the atlas's tiles by how much each counts for in the scene; with `casting` false, every light
    and sun without a shadow. While the shadows of the rect and disk lights, `faces_are_traced`, are
    found by rays, those of the others come first, and each keeps the tiles it had in `held_before`.
    `tiles_held` holds the views of the lights laid out before."""
    entries = numpy.zeros((len(textures.lights), 4), numpy.float32)
    entries[:, 0] = -1.0
    sun_texels = numpy.zeros((FIRST_TILE_AFTER_THE_LIGHTS, 4), numpy.float32)
    bounds = textures.bounds
    sphere: Any = None
    chosen_lights: "list[ShadowedLight]" = []
    chosen_suns: "list[int]" = []
    dome_softness = shadow_softness_of_the_dome(textures) if suns else 1.0
    if casting and bounds is not None:
        lowest, highest = (numpy.array(corner, float) for corner in bounds)
        sphere = ((lowest + highest) / 2.0, float(numpy.linalg.norm(highest - lowest)) / 2.0)
        dome_radiance = textures.environment_radiance or (0.0, 0.0, 0.0)
        chosen_lights, chosen_suns = casting_shadows(
            lights_of(textures), meshes_measured_at(textures), suns if dome_softness >= 0.0 else (), dome_radiance,
            faces_are_traced,
        )
    tiles_left = MOST_SHADOW_TILES - len(chosen_suns) - sum(light.tiles for light in chosen_lights)
    views_of_the_lights = views_of_each(chosen_lights, tiles_left)
    holders: "list[tuple[Any, int]]" = [
        *(((light.kind, light.index), views) for light, views in zip(chosen_lights, views_of_the_lights, strict=True)),
        *(((None, number), 1) for number in sorted(chosen_suns)),
    ]
    places = places_of(holders, held_before if faces_are_traced else ())
    tiles = max((place + views for (_, views), place in zip(holders, places)), default=0)
    tile_texels = numpy.zeros((tiles, TEXELS_PER_SHADOW_TILE, 4), numpy.float32)
    held_by: "list[Any]" = [None] * tiles
    for (holder, views), place in zip(holders, places):
        held_by[place : place + views] = [(*holder, view, views) for view in range(views)]
    for light, views, place in zip(chosen_lights, views_of_the_lights, places):
        entries[light.index] = (place, views, light.softness, 0.0)
        tile_texels[place : place + views] = (tiles_held or TilesHeld()).of(light, sphere, views)
    of_the_suns = dict(zip(sorted(chosen_suns), places[len(chosen_lights) :]))
    for number, sun in enumerate(suns[:MOST_DOME_SUNS]):
        at = number * TEXELS_PER_DOME_SUN
        softness = math.tan(sun.half_angle) * max(dome_softness, 0.0)
        if number in of_the_suns:
            sun_texels[at] = (of_the_suns[number], 1.0, softness, 1.0)
            tile_texels[of_the_suns[number]] = orthographic_tile(-sun.towards, sphere)
        else:
            sun_texels[at] = (-1.0, 0.0, softness, 1.0)
        sun_texels[at + 1, :3] = sun.towards
        sun_texels[at + 2, :3] = sun.irradiance
    width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
    texels = numpy.concatenate([entries, sun_texels, tile_texels.reshape(-1, 4)])
    # As many as every tile takes, so the texture stays as lights come to cast and stop.
    rows = max(math.ceil((len(entries) + len(sun_texels) + MOST_SHADOW_TILES * TEXELS_PER_SHADOW_TILE) / width), 1)
    padded = numpy.zeros((rows * width, 4), numpy.float32)
    padded[: len(texels)] = texels
    return ShadowViews(padded, rows, tiles, tuple(held_by), len(entries))


class Shadows:
    """The shadow pass's kernel, the views texture, and the atlas with the depth attachment it
    is drawn against, held while each drawing's shadows are drawn: whole after each change, or a few
    tiles a frame as `TilesInTurns` says."""

    #: The enable flag that runs the shadow pass, in the frame after a change was taken up.
    FLAG = "shadows"
    #: The enable flag that runs the passes drawing the copies' shadows over the scene's, in the
    #: frame after either changed.
    COPIES_FLAG = "copies' shadows"

    def __init__(self, kernel: Any, suns: DomeSuns, in_turns: "TilesInTurns") -> None:
        self.kernel = kernel
        #: The tiles as they are drawn a few a frame, while `draws_in_turns` says they are.
        self.in_turns, self.draws_in_turns = in_turns, False
        self._suns = suns
        self._views: Any = None
        self._views_filled_through = TexelsCopiedInOnTheGpu()
        self._views_hold: "bytes | None" = None
        self._tiles_held = TilesHeld()
        # The views of the drawing taken up last.
        self._laid_out = ShadowViews(numpy.zeros((0, 4), numpy.float32), 0, 0)
        self._atlas: Any = None
        self._depth_attachment: Any = None
        #: The atlas the surfaces read while the scene holds an instanced object: the scene's
        #: shadows with its copies' over them, as `CopiesShadows` draws it.
        self.with_copies: Any = None
        self._nothing_cast: Any = None
        self.tiles = 0
        # Whether the atlas must be drawn again for the drawing taken up last.
        self.stale = False
        #: Whether the copies' shadows must be drawn again for copies placed anew.
        self.copies_stale = False
        # Whether the lights cast shadows, which the node's setting says, and whether they did in
        # the drawing taken up last.
        self.casting = True
        self._casting_as_taken_up = True
        self._warned = False
        # Whether the drawing taken up last holds an instanced object.
        self._holds_copies = False

    @property
    def must_be_taken_up_again(self) -> bool:
        """Whether `casting` was turned since a drawing was taken up last."""
        return self.casting != self._casting_as_taken_up

    def take_up(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """Lay out the shadows of `textures`' lights and of its dome's suns, to be drawn by the
        next frame's `pass_if_stale`, and hand back what the surfaces bind for them. A GPU
        refusing the atlas lights the scene without shadows, warning once. While `casting` is off
        none casts one, and `taken_up` lets go of the atlas."""
        views = self._views_of(textures)
        if views.tiles and self._atlas is None:
            try:
                self._depth_attachment = gpu.acquire_texture(
                    SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE, SHADOW_DEPTH_ATTACHMENT_FORMAT, SHADOW_DEPTH_ATTACHMENT_USAGE
                )
                self._atlas = self._an_atlas(gpu)
            except RuntimeError as refusal:
                if self._depth_attachment is not None:
                    self._depth_attachment.close()
                    self._depth_attachment = None
                if not self._warned:
                    self._warned = True
                    log.warning(f"Scene Render lights its scene without shadows: {refusal}")
                views = shadow_views_of(textures, self._suns.in_the_stage(textures), casting=False)
        self._holds_copies = any(corner_count for _, _, corner_count in textures.instanced)
        if self._holds_copies and views.tiles and self.with_copies is None:
            try:
                self.with_copies = self._an_atlas(gpu)
            except RuntimeError as refusal:
                if not self._warned:
                    self._warned = True
                    log.warning(f"Scene Render draws its copies without their shadows: {refusal}")
        read_from_the_atlas = self.casting and self._atlas is not None
        if not read_from_the_atlas and self._nothing_cast is None:
            # Never read: every light's entry says it casts no shadow.
            self._nothing_cast = gpu.acquire_texture(
                1, 1, SHADOW_ATLAS_FORMAT, DRAWN_AND_READ_USAGE, stays_in_the_node=True
            )
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        if self._views is None or self._views.height != views.rows:
            # Filled before the views held are let go, so a fill refused or dropped leaves the
            # surfaces reading the views it was handed last.
            replacement = gpu.acquire_texture(
                width, views.rows, SHADOW_VIEWS_FORMAT, COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True
            )
            try:
                self._views_filled_through.fill(gpu, replacement, views.texels.tobytes(), numpy.float32)
            except BaseException:
                replacement.close()
                raise
            if self._views is not None:
                self._views.close()
            self._views, self._views_hold = replacement, views.texels.tobytes()
            self.in_turns.forget_what_is_drawn()
        elif not self.draws_in_turns:
            self._fill_the_views(gpu, views.texels)
        self._held_as_laid_out(views)
        return {
            SHADOW_VIEWS_BINDING: self._views,
            SHADOW_ATLAS_BINDING: self._read_by_the_surfaces if read_from_the_atlas else self._nothing_cast,
        }

    def draw_in_turns(self, gpu: Any, textures: Any, meshes: Any, faces_are_traced: bool) -> None:
        """Draw this frame the tiles of `textures`, the drawing taken up last, whose turn it is, its
        `meshes` telling what each sees, while rays find the shadows of its rect and disk lights,
        `faces_are_traced`; and the whole atlas after a change else, as where it holds instanced
        objects, whose shadows are drawn over the whole."""
        in_turns = faces_are_traced and self.casting and self._atlas is not None and not self._holds_copies
        if in_turns != self.draws_in_turns:
            self.draws_in_turns = in_turns
            self.in_turns.forget_what_is_drawn()
            self._held_as_laid_out(self._views_of(textures))
            self._fill_the_views(gpu, self._laid_out.texels)
        if not in_turns:
            return
        see_through = [(first, count) for first, count, _ in textures.see_through]
        whole = min((first for first, _ in see_through), default=0), sum(count for _, count in see_through)
        self.in_turns.choose(gpu, meshes, whole, max(textures.corner_count, 3))
        texels = self._laid_out.texels.copy()
        texels[self._first_of_the_tiles :][: self.tiles * TEXELS_PER_SHADOW_TILE] = self.in_turns.views().reshape(-1, 4)
        self._fill_the_views(gpu, texels)

    def _views_of(self, textures: Any) -> ShadowViews:
        suns = self._suns.in_the_stage(textures)
        if not self.draws_in_turns:
            return shadow_views_of(textures, suns, casting=self.casting)
        return shadow_views_of(textures, suns, self.casting, True, self._laid_out.held_by, self._tiles_held)

    def _held_as_laid_out(self, views: ShadowViews) -> None:
        self._laid_out, self.tiles, self.stale = views, views.tiles, views.tiles > 0
        if self.draws_in_turns:
            tiles = views.texels[self._first_of_the_tiles :][: views.tiles * TEXELS_PER_SHADOW_TILE]
            self.in_turns.lay_out(
                tiles.reshape(-1, TEXELS_PER_SHADOW_TILE, 4),
                views.held_by,
                numpy.array([held is not None and held[0] in (RECT, DISK) for held in views.held_by], bool),
            )

    @property
    def _first_of_the_tiles(self) -> int:
        return self._laid_out.lights + FIRST_TILE_AFTER_THE_LIGHTS

    def _fill_the_views(self, gpu: Any, texels: "numpy.ndarray") -> None:
        written = texels.tobytes()
        if written != self._views_hold:
            # Not known until the copy is submitted, so one that fails is made again.
            self._views_hold = None
            self._views_filled_through.fill(gpu, self._views, written, numpy.float32)
            self._views_hold = written

    @property
    def of_the_scene(self) -> Any:
        """The atlas of the scene's own shadows, `None` while it is not held."""
        return self._atlas

    @property
    def views(self) -> Any:
        """The texture of each tile's view."""
        return self._views

    @property
    def _read_by_the_surfaces(self) -> Any:
        return self.with_copies if self._holds_copies and self.with_copies is not None else self._atlas

    @staticmethod
    def _an_atlas(gpu: Any) -> Any:
        return gpu.acquire_texture(
            SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE, SHADOW_ATLAS_FORMAT, DRAWN_AND_READ_USAGE, stays_in_the_node=True
        )

    def taken_up(self) -> None:
        """The surfaces bind what `take_up` handed back from now on, so an atlas no longer read
        is let go of."""
        self._casting_as_taken_up = self.casting
        if not self.casting:
            self._let_go_of_the_atlas()
        elif not self._holds_copies and self.with_copies is not None:
            self.with_copies.close()
            self.with_copies = None

    def left_as_taken_up(self) -> None:
        """What `casting` was turned to was refused for the drawing drawn: it is not tried again
        until it is turned once more, or another drawing is taken up."""
        self._casting_as_taken_up = self.casting

    def pass_while_stale(self, draw_arguments: "dict[str, Any]", constants: Any) -> "list[FramePass]":
        """The shadow pass drawing every tile of the drawing taken up last, run while the flag
        `FLAG` is on, which is while `stale` holds, in the frame after a change was taken up, or a
        pass for each tile while they are drawn in turns; none while no light casts a shadow into the
        atlas. `drawn` marks it drawn once its frame ran."""
        if not self.tiles or self._atlas is None:
            return []
        # Only what its shaders read: the compiler leaves out what they never reach, as the
        # masks of the camera cards its fragment stage drops, and the kernel refuses the rest.
        read = set(self.kernel.binding_names)
        bindings = {
            name: surface
            for name, surface in {**draw_arguments["bindings"], SHADOW_VIEWS_BINDING: self._views}.items()
            if name in read
        }
        arguments = {
            **draw_arguments,
            "bindings": bindings,
            "color_targets": [self._atlas],
            "extent": (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE),
            "push_constants": constants,
            "depth_target": self._depth_attachment,
        }
        if self.draws_in_turns:
            return self.in_turns.passes(self.kernel, arguments)
        return [FramePass("shadows", self.kernel, {**arguments, "instance_count": self.tiles}, self.FLAG)]

    @property
    def enabled(self) -> "dict[str, bool]":
        """Whether each flag a pass of the shadows names is on this frame."""
        flags = {self.COPIES_FLAG: self.the_copies_must_be_drawn}
        return {**flags, **self.in_turns.enabled} if self.draws_in_turns else {**flags, self.FLAG: self.stale}

    @property
    def the_copies_must_be_drawn(self) -> bool:
        """Whether the atlas with the copies' shadows holds what the scene or its copies cast no
        longer."""
        return self.stale or self.copies_stale

    def drawn(self) -> None:
        self.stale = self.copies_stale = False
        self.in_turns.drawn()

    def _let_go_of_the_atlas(self) -> None:
        for texture in (self._atlas, self._depth_attachment, self.with_copies):
            if texture is not None:
                texture.close()
        self._atlas = self._depth_attachment = self.with_copies = None


#: The surfaces' reading of the shadows, inserted after the slang every stage shares, with
#: its bindings' numbers in place of `THE_SHADOW_VIEWS_BINDING_NUMBER` and
#: `THE_SHADOW_ATLAS_BINDING_NUMBER`.
SHADOW_READ_SLANG = f"""
[[vk::binding(THE_SHADOW_VIEWS_BINDING_NUMBER, 0)]] Sampler2D {SHADOW_VIEWS_BINDING};
[[vk::binding(THE_SHADOW_ATLAS_BINDING_NUMBER, 0)]] Sampler2D {SHADOW_ATLAS_BINDING};
// One texel wide where no card casts a shadow.
[[vk::binding(THE_CARD_SHADOW_ATLAS_BINDING_NUMBER, 0)]] Sampler2D {CARD_SHADOW_ATLAS_BINDING};

static const float SHADOW_TILE_SIZE = {SHADOW_TILE_SIZE}.0;
static const float CARD_SHADOW_TILE_SIZE = {CARD_SHADOW_TILE_SIZE}.0;
static const uint SHADOW_ATLAS_TILES = {SHADOW_ATLAS_TILES}u;
static const float SHADOW_ATLAS_SIZE = {SHADOW_ATLAS_SIZE}.0;
static const uint TEXELS_PER_SHADOW_TILE = {TEXELS_PER_SHADOW_TILE}u;
static const uint MOST_DOME_SUNS = {MOST_DOME_SUNS}u;
static const uint TEXELS_PER_DOME_SUN = {TEXELS_PER_DOME_SUN}u;
// Samples of the blocker search and of the filter, laid on a spiral in the atlas: a fixed one for
// a light, so the edge a surface shows stays put as the camera moves.
static const uint BLOCKER_SAMPLES = 12u;
static const uint FILTER_SAMPLES = 16u;
// The widest the search or the filter reaches, as a share of a tile.
static const float WIDEST_SHADOW_REACH = 0.03;
// A dome's sun is seen far wider than a light, its softbox or its sky's sun's glow, so its
// shadow's soft edge reaches farther.
static const float WIDEST_DOME_SUN_REACH = 0.12;
static const float GOLDEN_ANGLE = 2.39996323;
static const uint JITTER_PHASE_SHIFT = {JITTER_PHASE_SHIFT}u;

// How far the spiral is turned, as the cosine and sine of the angle, where a dome sun's shadow is
// read. Its samples
// lie so far apart that a thin caster, a chess piece's shaft, falls between them, and a fixed
// spiral leaves whole patches of its shadow lit.
static float2 spiral_turn;

// The turn of the pixel at `pixel`, one of eight: interleaved gradient noise picks the first, so
// neighbors read between each other's samples, and each frame of the anti-aliasing's jitter takes
// the next. Over its eight frames every pixel reads by the same eight turns, so once they are
// averaged neighbors agree and the noise leaves no grain.
float2 spiral_turn_at(float2 pixel) {{
    float noise = frac(52.9829189 * frac(dot(pixel, float2(0.06711056, 0.00583715))));
    uint phase = (view.flags >> JITTER_PHASE_SHIFT) & 7u;
    float angle = 2.0 * PI / 8.0 * float((uint(noise * 8.0) + 3u * phase) & 7u);
    return float2(cos(angle), sin(angle));
}}

// Sample `index` of `count` on a spiral filling the unit disk, turned for a dome sun. A light's
// are the same for every pixel, so the compiler works them out ahead of time.
float2 spiral_sample(uint index, uint count, bool dome_sun) {{
    float r = sqrt((float(index) + 0.5) / float(count));
    float theta = float(index) * GOLDEN_ANGLE;
    float2 at = r * float2(cos(theta), sin(theta));
    if (!dome_sun) return at;
    return float2(at.x * spiral_turn.x - at.y * spiral_turn.y,
                  at.x * spiral_turn.y + at.y * spiral_turn.x);
}}

// The depth along its view of the caster at a texel, from the `1 / (1 + d)` the atlas holds.
float caster_depth(float stored) {{
    return 1.0 / max(stored, 1e-12) - 1.0;
}}

// How lit `depth` is at `at`, a point of the atlas in texels, by the four texels around it
// weighed as a bilinear read weighs them.
float lit_at(float2 at, float depth) {{
    float2 corner = floor(at - 0.5);
    float2 across = at - 0.5 - corner;
    // A gather reads the texels at (0, 1), (1, 1), (1, 0) and (0, 0) from `corner`.
    float4 stored = {SHADOW_ATLAS_BINDING}.Gather((corner + 1.0) / SHADOW_ATLAS_SIZE);
    float4 lit = float4(caster_depth(stored.x) >= depth ? 1.0 : 0.0,
                        caster_depth(stored.y) >= depth ? 1.0 : 0.0,
                        caster_depth(stored.z) >= depth ? 1.0 : 0.0,
                        caster_depth(stored.w) >= depth ? 1.0 : 0.0);
    return lerp(lerp(lit.w, lit.z, across.x), lerp(lit.x, lit.y, across.x), across.y);
}}

// How lit `depth` is at `texel` of the card shadow atlas: a card in front keeps its shadow's
// strength of the light.
float card_texel_lit(int2 texel, float depth) {{
    float2 stored = {CARD_SHADOW_ATLAS_BINDING}.Load(int3(texel, 0)).rg;
    return caster_depth(stored.x) >= depth ? 1.0 : 1.0 - saturate(stored.y);
}}

// How lit `depth` is at `at`, a point of the card shadow atlas in texels, by the four texels
// around it weighed as `lit_at` weighs them.
float card_lit_at(float2 at, float depth) {{
    float2 corner = floor(at - 0.5);
    float2 across = at - 0.5 - corner;
    int2 first = int2(corner);
    float below = lerp(card_texel_lit(first, depth), card_texel_lit(first + int2(1, 0), depth),
                       across.x);
    float above = lerp(card_texel_lit(first + int2(0, 1), depth),
                       card_texel_lit(first + int2(1, 1), depth), across.x);
    return lerp(below, above, across.y);
}}

// The depth along its view of the caster at `texel` of the shadow atlas, or with `cards` of the
// card shadow atlas.
float caster_at(bool cards, int2 texel) {{
    if (cards) return caster_depth({CARD_SHADOW_ATLAS_BINDING}.Load(int3(texel, 0)).r);
    return caster_depth({SHADOW_ATLAS_BINDING}.Load(int3(texel, 0)).r);
}}

// How much light reaches a receiver at `st` of tile `tile`, `depth` along its view, over the
// shadow atlas or with `cards` over the card shadow atlas: a blocker search as far as `search`
// finds how far the casters lie, which sets how wide the filter reads.
float soft_shadow_over(bool cards, uint tile, float2 st, float depth, float search, float bias,
                       float texel_span, float slope, float span, float softness,
                       bool perspective, bool dome_sun) {{
    float tile_size = cards ? CARD_SHADOW_TILE_SIZE : SHADOW_TILE_SIZE;
    float2 origin = float2(float(tile % SHADOW_ATLAS_TILES), float(tile / SHADOW_ATLAS_TILES))
                  * tile_size;
    float blocked = 0.0;
    float blockers = 0.0;
    // A surface leaning away from the light lies deeper the farther along it a sample reads. A
    // dome sun's samples read so far that their bias grows with it. A light's bias stays small,
    // or a caster just above a surface edge-on to it, such as a desk's top over its front, would
    // cast no shadow there.
    float leaning = texel_span * slope * tile_size;
    for (uint index = 0u; index < BLOCKER_SAMPLES; index++) {{
        float2 offset = spiral_sample(index, BLOCKER_SAMPLES, dome_sun) * search;
        float2 at_st = clamp(st + offset, 0.0, 1.0);
        float caster = caster_at(cards, int2(origin + at_st * (tile_size - 1.0)));
        if (caster < depth - bias - (dome_sun ? leaning * length(offset) : 0.0)) {{
            blocked += caster;
            blockers += 1.0;
        }}
    }}
    if (blockers == 0.0) return 1.0;
    // Something stands before a dome sun wherever the search looked, and the filter would look no
    // farther: a room's whole inside is spared it. A card may let a share of the light through.
    if (dome_sun && !cards && blockers == float(BLOCKER_SAMPLES)) return 0.0;
    float caster = blocked / blockers;
    // The penumbra's width at the receiver, from the light's size and how far the caster is
    // from each: similar triangles for a light of a size, its angle for a distant one.
    float penumbra = perspective ? softness * (depth - caster) / max(caster, 1e-3)
                                 : 2.0 * softness * (depth - caster);
    float reach = clamp(penumbra * span * 0.5, 1.5 / tile_size,
                        dome_sun ? WIDEST_DOME_SUN_REACH : WIDEST_SHADOW_REACH);
    // A wider filter reads farther along a slope, so its bias grows with it.
    float lit = 0.0;
    for (uint index = 0u; index < FILTER_SAMPLES; index++) {{
        float2 offset = spiral_sample(index, FILTER_SAMPLES, dome_sun) * reach;
        float2 at_st = clamp(st + offset, 0.5 / tile_size, 1.0 - 0.5 / tile_size);
        float2 at = origin + at_st * tile_size;
        float filtered_bias = bias + leaning * (dome_sun ? length(offset) : reach * 0.5);
        lit += cards ? card_lit_at(at, depth - filtered_bias) : lit_at(at, depth - filtered_bias);
    }}
    return lit / float(FILTER_SAMPLES);
}}

// The texel of dome sun `sun`'s entry in the shadow views.
uint dome_sun_entry(uint sun) {{
    return view.light_count + sun * TEXELS_PER_DOME_SUN;
}}

// The tile of the shadow atlas that holds what stands between the light at `light_position`, whose entry
// of the shadow views is `entry`, and `world`.
uint tile_toward(float4 entry, float3 world, float3 light_position) {{
    uint tile = uint(entry.x + 0.5);
    if (entry.y > {VIEWS_OF_A_HALF}.5) {{
        // A sphere light's six views: the one facing the way the point lies from it.
        float3 away = world - light_position;
        float3 size = abs(away);
        uint face = size.x >= size.y && size.x >= size.z ? (away.x > 0.0 ? 0u : 1u)
                  : size.y >= size.z ? (away.y > 0.0 ? 2u : 3u) : (away.z > 0.0 ? 4u : 5u);
        tile += face;
    }} else if (entry.y > 1.5) {{
        // A rect or disk light's five: the one the way it faces, whose rows measure how far the
        // point lies ahead of it and to its sides, or the side the point lies farthest to.
        uint ahead_view = view.light_count + {FIRST_TILE_AFTER_THE_LIGHTS}u + tile * TEXELS_PER_SHADOW_TILE;
        float2 aside = float2(dot(float4(world, 1.0), texel_of({SHADOW_VIEWS_BINDING}, ahead_view)),
                              dot(float4(world, 1.0), texel_of({SHADOW_VIEWS_BINDING}, ahead_view + 1u)));
        float ahead = dot(float4(world, 1.0), texel_of({SHADOW_VIEWS_BINDING}, ahead_view + 3u))
                    * {FOCAL_OF_A_CUBE_FACE!r};
        float2 size = abs(aside);
        tile += ahead >= max(size.x, size.y) ? 0u
              : size.x >= size.y ? (aside.x > 0.0 ? 1u : 2u) : (aside.y > 0.0 ? 3u : 4u);
    }}
    return tile;
}}

// How much of the light whose entry is texel `entry` of the shadow views reaches `world`, whose
// surface's normal is `n`, from `towards_the_light`: 1 where nothing casts a shadow there, 0 in
// full shadow, between at a soft edge, which widens with the caster's distance from the
// surface. A light's entry is its index, a dome sun's `dome_sun_entry`. `dome_sun`, which of the
// two it is, is named outright by each caller, so the compiler builds the lights' reading
// without a sun's turned samples: every light in the scene would pay for them.
float shadow_reaching_of(bool dome_sun, uint entry_texel, float3 world, float3 n,
                         float3 towards_the_light, float3 light_position) {{
    float4 entry = texel_of({SHADOW_VIEWS_BINDING}, entry_texel);
    if (entry.x < 0.0) return 1.0;
    uint tile = tile_toward(entry, world, light_position);
    uint first = view.light_count + {FIRST_TILE_AFTER_THE_LIGHTS}u + tile * TEXELS_PER_SHADOW_TILE;
    float4 depth_row = texel_of({SHADOW_VIEWS_BINDING}, first + 4u);
    float4 about = texel_of({SHADOW_VIEWS_BINDING}, first + 5u);
    bool perspective = about.y > 0.5;
    // Turned to the light, then pushed off the surface by about a texel, so a surface does not
    // shadow itself in stripes.
    if (dot(n, towards_the_light) < 0.0) n = -n;
    float depth_ahead = max(dot(float4(world, 1.0), depth_row), 1e-4);
    float texel_span = (perspective ? depth_ahead : 1.0) / (about.x * SHADOW_TILE_SIZE);
    float n_dot_l = saturate(dot(n, towards_the_light));
    float slope = min(sqrt(max(1.0 - n_dot_l * n_dot_l, 0.0)) / max(n_dot_l, 1e-3), 4.0);
    float4 receiver = float4(world + n * texel_span * 1.5, 1.0);
    float4 clip = float4(dot(receiver, texel_of({SHADOW_VIEWS_BINDING}, first)),
                         dot(receiver, texel_of({SHADOW_VIEWS_BINDING}, first + 1u)),
                         dot(receiver, texel_of({SHADOW_VIEWS_BINDING}, first + 2u)),
                         dot(receiver, texel_of({SHADOW_VIEWS_BINDING}, first + 3u)));
    if (clip.w <= 0.0) return 1.0;
    float2 st = clip.xy / clip.w * 0.5 + 0.5;
    if (any(st < 0.0) || any(st > 1.0)) return 1.0;
    float depth = dot(receiver, depth_row);
    // How many of the tile's coordinates a unit of the scene spans at the receiver.
    float span = perspective ? about.x / max(depth, 1e-4) : about.x;
    float softness = entry.z;
    float nearest = perspective ? max(about.z, 1e-3) : 0.0;
    // How far a caster can lie for its penumbra to reach here: the light's size seen through
    // the receiver, as far as the view's nearest depth.
    float search = perspective ? softness * span * (depth - nearest) / max(nearest, 1e-3)
                               : 2.0 * softness * depth * span;
    search = clamp(search, 2.0 / SHADOW_TILE_SIZE,
                   dome_sun ? WIDEST_DOME_SUN_REACH : WIDEST_SHADOW_REACH);
    float bias = texel_span * (1.0 + slope);
    float lit = soft_shadow_over(false, tile, st, depth, search, bias, texel_span, slope, span,
                                 softness, perspective, dome_sun);
    uint card_atlas_width, card_atlas_height;
    {CARD_SHADOW_ATLAS_BINDING}.GetDimensions(card_atlas_width, card_atlas_height);
    if (card_atlas_width > 1u) {{
        // The card shadow atlas's texels are wider, and its depths coarser, so its bias is too.
        float widened = SHADOW_TILE_SIZE / CARD_SHADOW_TILE_SIZE;
        lit *= soft_shadow_over(true, tile, st, depth, max(search, 2.0 / CARD_SHADOW_TILE_SIZE),
                                2.0 * bias * widened, texel_span * widened, slope, span,
                                softness, perspective, dome_sun);
    }}
    return lit;
}}

// How much of light `light`'s light reaches `world`, as `shadow_reaching_of` reads it.
float shadow_reaching(uint light, float3 world, float3 n, float3 towards_the_light,
                      float3 light_position) {{
    return shadow_reaching_of(false, light, world, n, towards_the_light, light_position);
}}
"""
