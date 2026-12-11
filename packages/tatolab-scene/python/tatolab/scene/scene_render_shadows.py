# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The shadows Scene Render's lights cast: each shadowed light's view of the scene drawn into
tiles of one shadow atlas, read by the colour pass with soft edges that widen with distance from
the caster.

Every light casts a shadow, the most powerful first, while the atlas has tiles for them: a
distant light takes one tile, looking along it over the whole scene; a spot light one, as wide as
its cone; a rect or disk light one, `FACING_LIGHT_FIELD_OF_VIEW_DEGREES` wide about the way it
faces; and a sphere light without a cone six, one for each face of a cube around it. The rest
light without a shadow.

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
from typing import Any, Sequence

import numpy

from tatolab.stream import log

from . import _native
from .scene_render_dome_suns import LUMINANCE, MOST_DOME_SUNS, DomeSun, DomeSuns
from .scene_render_images import write_texels_into
from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, FramePass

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

#: The bindings the shadow pass and the colour pass read the views and the atlas through.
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
#: How wide the sun is seen, as USD's DistantLight is by default: the records hold no angle for
#: a distant light, and this softens its shadow as the sun's.
DISTANT_LIGHT_ANGLE_DEGREES = 0.53
#: How wide a rect or disk light's one view is about the way it faces.
FACING_LIGHT_FIELD_OF_VIEW_DEGREES = 120.0
#: How wide each of a sphere light's six views is: a little past a cube's face, so a soft edge
#: read near a face's border stays inside its tile.
CUBE_FACE_FIELD_OF_VIEW_DEGREES = math.degrees(2.0 * math.atan(1.1))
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
        """How wide it shines from: its radius, or for a distant light the tangent of half the
        angle it is seen across."""
        if self.kind == DISTANT:
            return math.tan(math.radians(DISTANT_LIGHT_ANGLE_DEGREES) / 2.0)
        return self.size


def lights_of(textures: Any) -> "list[ShadowedLight]":
    """Every light of `textures` but its dome lights, read from its records."""
    texels = numpy.frombuffer(textures.records, dtype="<f4").reshape(-1, 4)
    lights = []
    for index in range(textures.light_count):
        at = textures.first_light_texel + index * _native.DrawingTextures.TEXELS_PER_LIGHT
        kind, intensity, cone_cosine, size = (float(value) for value in texels[at])
        if round(kind) == DOME:
            continue
        lights.append(
            ShadowedLight(
                index,
                round(kind),
                intensity,
                cone_cosine,
                size,
                texels[at + 2, :3].astype(numpy.float64),
                texels[at + 3, :3].astype(numpy.float64),
            )
        )
    return lights


def light_reaching_the_scene(light: ShadowedLight, sphere: "tuple[numpy.ndarray, float] | None") -> float:
    """About how much light `light` sends onto the scene, up to the constant every light shares:
    its power over the square of its distance from the middle of `sphere`, the scene's bounds,
    or its power alone without bounds. A distant light outshines every other."""
    if light.kind == DISTANT:
        return math.inf
    if sphere is None:
        return light.power
    center, radius = sphere
    distance = max(float(numpy.linalg.norm(light.position - center)), 0.5 * radius, 1e-3)
    return light.power / (distance * distance)


def sun_reaching_the_scene(sun: DomeSun, dome_radiance: "Sequence[float]") -> float:
    """How much light `sun` sends onto a surface facing it, its dome's color and intensity
    scaling it, by its brightness, on the scale `light_reaching_the_scene` measures."""
    return float(numpy.dot(sun.irradiance * numpy.asarray(dome_radiance, float), LUMINANCE))


def casting_shadows(
    lights: "Sequence[ShadowedLight]",
    suns: "Sequence[DomeSun]" = (),
    sphere: "tuple[numpy.ndarray, float] | None" = None,
    dome_radiance: "Sequence[float]" = (0.0, 0.0, 0.0),
) -> "tuple[list[ShadowedLight], list[int]]":
    """The lights, and the dome's suns by their number, that cast a shadow: the ones sending the
    scene the most light first, while their tiles fit in the atlas."""
    candidates = [(light_reaching_the_scene(light, sphere), 0, light.index, light) for light in lights]
    candidates += [
        (sun_reaching_the_scene(sun, dome_radiance), 1, number, number)
        for number, sun in enumerate(suns[:MOST_DOME_SUNS])
    ]
    chosen_lights: "list[ShadowedLight]" = []
    chosen_suns: "list[int]" = []
    tiles = 0
    for reach, is_sun, order, candidate in sorted(candidates, key=lambda c: (-c[0], c[1], c[2])):
        needed = 1 if is_sun else candidate.tiles
        if tiles + needed > MOST_SHADOW_TILES or reach <= 0.0:
            continue
        if is_sun:
            chosen_suns.append(candidate)
        else:
            chosen_lights.append(candidate)
        tiles += needed
    return chosen_lights, chosen_suns


def shadowed(lights: "Sequence[ShadowedLight]") -> "list[ShadowedLight]":
    """The lights that cast a shadow: the most powerful first, while their tiles fit in the
    atlas."""
    return casting_shadows(lights)[0]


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
) -> "list[list[float]]":
    """The texels of a view from `position` along `forward`, `field_of_view_degrees` wide and
    reaching over the sphere `bounds`, its centre and radius."""
    forward = forward / numpy.linalg.norm(forward)
    right, up = _axes_facing(forward)
    focal = 1.0 / math.tan(math.radians(field_of_view_degrees) / 2.0)
    centre, radius = bounds
    # The bounds' depths along the view, which a point off its axis lies nearer at than its
    # distance.
    ahead = float(forward @ (centre - position))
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
    """The texels of a view along `forward` over the whole sphere `bounds`, its centre and
    radius, as a distant light sees the scene."""
    forward = forward / numpy.linalg.norm(forward)
    right, up = _axes_facing(forward)
    centre, radius = bounds
    radius = max(radius, 1e-3)
    eye = centre - forward * radius
    depth = _row(forward, eye)
    return [
        _row(right, centre, 1.0 / radius),
        _row(up, centre, 1.0 / radius),
        [value / (2.0 * radius) for value in depth],
        [0.0, 0.0, 0.0, 1.0],
        depth,
        [1.0 / (2.0 * radius), 0.0, 0.0, 0.0],
    ]


#: The ways a sphere light's six views look, in the order the colour pass picks them by: +X,
#: -X, +Y, -Y, +Z, -Z.
CUBE_FACES = [numpy.array(axis, float) for axis in ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1))]


def tiles_of(light: ShadowedLight, bounds: "tuple[numpy.ndarray, float]") -> "list[list[list[float]]]":
    """The views `light`'s tiles hold, each as its texels."""
    if light.kind == DISTANT:
        return [orthographic_tile(light.facing, bounds)]
    if light.tiles == 6:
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


def shadow_views_of(textures: Any, suns: "Sequence[DomeSun]" = (), casting: bool = True) -> ShadowViews:
    """The views of `textures`' shadowed lights and of the suns of its dome, `suns`, which share
    the atlas's tiles by how much light each sends the scene; with `casting` false, every light
    and sun without a shadow."""
    entries = numpy.zeros((textures.light_count, 4), numpy.float32)
    entries[:, 0] = -1.0
    sun_texels = numpy.zeros((FIRST_TILE_AFTER_THE_LIGHTS, 4), numpy.float32)
    tile_texels: "list[list[float]]" = []
    bounds = textures.bounds
    sphere = None
    chosen_lights: "list[ShadowedLight]" = []
    chosen_suns: "list[int]" = []
    if casting and bounds is not None:
        lowest, highest = (numpy.array(corner, float) for corner in bounds)
        sphere = ((lowest + highest) / 2.0, float(numpy.linalg.norm(highest - lowest)) / 2.0)
        dome_radiance = textures.environment_radiance or (0.0, 0.0, 0.0)
        chosen_lights, chosen_suns = casting_shadows(lights_of(textures), suns, sphere, dome_radiance)
    for light in chosen_lights:
        entries[light.index] = (len(tile_texels) // TEXELS_PER_SHADOW_TILE, light.tiles, light.softness, 0.0)
        for tile in tiles_of(light, sphere):
            tile_texels.extend(tile)
    for number, sun in enumerate(suns[:MOST_DOME_SUNS]):
        at = number * TEXELS_PER_DOME_SUN
        softness = math.tan(sun.half_angle)
        if number in chosen_suns:
            sun_texels[at] = (len(tile_texels) // TEXELS_PER_SHADOW_TILE, 1.0, softness, 1.0)
            tile_texels.extend(orthographic_tile(-sun.towards, sphere))
        else:
            sun_texels[at] = (-1.0, 0.0, softness, 1.0)
        sun_texels[at + 1, :3] = sun.towards
        sun_texels[at + 2, :3] = sun.irradiance
    width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
    texels = numpy.concatenate([entries, sun_texels, numpy.array(tile_texels, numpy.float32).reshape(-1, 4)])
    rows = max(math.ceil(len(texels) / width), 1)
    padded = numpy.zeros((rows * width, 4), numpy.float32)
    padded[: len(texels)] = texels
    return ShadowViews(padded, rows, len(tile_texels) // TEXELS_PER_SHADOW_TILE)


class Shadows:
    """The shadow pass's kernel, the views texture, and the atlas with the depth attachment it
    is drawn against, held while each drawing's shadows are drawn."""

    def __init__(self, kernel: Any, suns: DomeSuns) -> None:
        self.kernel = kernel
        self._suns = suns
        self._views: Any = None
        self._atlas: Any = None
        self._depth_attachment: Any = None
        self._nothing_cast: Any = None
        self.tiles = 0
        # Whether the atlas must be drawn again for the drawing taken up last.
        self.stale = False
        self._warned = False

    def take_up(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """Lay out the shadows of `textures`' lights and of its dome's suns, to be drawn by the
        next frame's `pass_if_stale`, and hand back what the color pass binds for them. A GPU
        refusing the atlas lights the scene without shadows, warning once."""
        suns = self._suns.in_the_stage(textures)
        views = shadow_views_of(textures, suns)
        if views.tiles and self._atlas is None:
            try:
                self._depth_attachment = gpu.acquire_texture(
                    SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE, SHADOW_DEPTH_ATTACHMENT_FORMAT, SHADOW_DEPTH_ATTACHMENT_USAGE
                )
                self._atlas = gpu.acquire_texture(
                    SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE, SHADOW_ATLAS_FORMAT, DRAWN_AND_READ_USAGE
                )
            except RuntimeError as refusal:
                if self._depth_attachment is not None:
                    self._depth_attachment.close()
                    self._depth_attachment = None
                if not self._warned:
                    self._warned = True
                    log.warning(f"Scene Render lights its scene without shadows: {refusal}")
                views = shadow_views_of(textures, suns, casting=False)
        width = _native.DrawingTextures.DATA_TEXTURE_WIDTH
        if self._views is None or self._views.height != views.rows:
            replacement = gpu.acquire_texture(width, views.rows, SHADOW_VIEWS_FORMAT, ["texture_binding"])
            if self._views is not None:
                self._views.close()
            self._views = replacement
        write_texels_into(self._views, views.texels.tobytes(), width, views.rows, numpy.float32)
        self.tiles, self.stale = views.tiles, views.tiles > 0
        if self._atlas is None and self._nothing_cast is None:
            # Never read: every light's entry says it casts no shadow.
            self._nothing_cast = gpu.acquire_texture(1, 1, SHADOW_ATLAS_FORMAT, DRAWN_AND_READ_USAGE)
        return {
            SHADOW_VIEWS_BINDING: self._views,
            SHADOW_ATLAS_BINDING: self._atlas if self._atlas is not None else self._nothing_cast,
        }

    def pass_if_stale(self, draw_arguments: "dict[str, Any]", constants: bytes) -> "list[FramePass]":
        """The shadow pass drawing every tile of the drawing taken up last, when its atlas has
        not been drawn yet; none otherwise. `drawn` marks it drawn once its frame ran."""
        if not self.stale:
            return []
        # Only what its shaders read: the compiler leaves out what they never reach, as the
        # masks of the camera cards its fragment stage drops, and the kernel refuses the rest.
        read = set(self.kernel.binding_names)
        bindings = {
            name: surface
            for name, surface in {**draw_arguments["bindings"], SHADOW_VIEWS_BINDING: self._views}.items()
            if name in read
        }
        return [
            FramePass(
                "shadows",
                self.kernel,
                {
                    **draw_arguments,
                    "bindings": bindings,
                    "color_targets": [self._atlas],
                    "extent": (SHADOW_ATLAS_SIZE, SHADOW_ATLAS_SIZE),
                    "push_constants": constants,
                    "depth_target": self._depth_attachment,
                    "instance_count": self.tiles,
                },
            )
        ]

    def drawn(self) -> None:
        self.stale = False


#: The colour pass's reading of the shadows, inserted after the slang every stage shares, with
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
// Samples of the blocker search and of the filter, laid on a fixed spiral in the atlas, so the
// edge a surface shows stays put as the camera moves.
static const uint BLOCKER_SAMPLES = 12u;
static const uint FILTER_SAMPLES = 16u;
// The widest the search or the filter reaches, as a share of a tile.
static const float WIDEST_SHADOW_REACH = 0.03;
// A dome's sun is seen far wider than a light, its softbox or its sky's sun's glow, so its
// shadow's soft edge reaches farther.
static const float WIDEST_DOME_SUN_REACH = 0.12;
static const float GOLDEN_ANGLE = 2.39996323;

// Sample `index` of `count` on a spiral filling the unit disk.
float2 spiral_sample(uint index, uint count) {{
    float r = sqrt((float(index) + 0.5) / float(count));
    float theta = float(index) * GOLDEN_ANGLE;
    return r * float2(cos(theta), sin(theta));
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
                       bool perspective, float widest) {{
    float tile_size = cards ? CARD_SHADOW_TILE_SIZE : SHADOW_TILE_SIZE;
    float2 origin = float2(float(tile % SHADOW_ATLAS_TILES), float(tile / SHADOW_ATLAS_TILES))
                  * tile_size;
    float blocked = 0.0;
    float blockers = 0.0;
    // A surface leaning away from the light lies deeper the farther along it a sample reads,
    // so the bias grows with how far each sample reads.
    for (uint index = 0u; index < BLOCKER_SAMPLES; index++) {{
        float2 offset = spiral_sample(index, BLOCKER_SAMPLES) * search;
        float2 at_st = clamp(st + offset, 0.0, 1.0);
        float caster = caster_at(cards, int2(origin + at_st * (tile_size - 1.0)));
        if (caster < depth - bias - texel_span * slope * length(offset) * tile_size) {{
            blocked += caster;
            blockers += 1.0;
        }}
    }}
    if (blockers == 0.0) return 1.0;
    float caster = blocked / blockers;
    // The penumbra's width at the receiver, from the light's size and how far the caster is
    // from each: similar triangles for a light of a size, its angle for a distant one.
    float penumbra = perspective ? softness * (depth - caster) / max(caster, 1e-3)
                                 : 2.0 * softness * (depth - caster);
    float reach = clamp(penumbra * span * 0.5, 1.5 / tile_size, widest);
    // A wider filter reads farther along a slope, so its bias grows with how far each sample
    // reads.
    float lit = 0.0;
    for (uint index = 0u; index < FILTER_SAMPLES; index++) {{
        float2 offset = spiral_sample(index, FILTER_SAMPLES) * reach;
        float2 at_st = clamp(st + offset, 0.5 / tile_size, 1.0 - 0.5 / tile_size);
        float2 at = origin + at_st * tile_size;
        float filtered_bias = bias + texel_span * slope * length(offset) * tile_size;
        lit += cards ? card_lit_at(at, depth - filtered_bias) : lit_at(at, depth - filtered_bias);
    }}
    return lit / float(FILTER_SAMPLES);
}}

// The texel of dome sun `sun`'s entry in the shadow views.
uint dome_sun_entry(uint sun) {{
    return view.light_count + sun * TEXELS_PER_DOME_SUN;
}}

// How much of the light whose entry is texel `entry` of the shadow views reaches `world`, whose
// surface's normal is `n`, from `towards_the_light`: 1 where nothing casts a shadow there, 0 in
// full shadow, between at a soft edge, which widens with the caster's distance from the
// surface. A light's entry is its index, a dome sun's `dome_sun_entry`.
float shadow_reaching(uint entry_texel, float3 world, float3 n, float3 towards_the_light,
                      float3 light_position) {{
    float4 entry = texel_of({SHADOW_VIEWS_BINDING}, entry_texel);
    if (entry.x < 0.0) return 1.0;
    uint tile = uint(entry.x + 0.5);
    if (entry.y > 1.5) {{
        // A sphere light's six views: the one facing the way the point lies from it.
        float3 away = world - light_position;
        float3 size = abs(away);
        uint face = size.x >= size.y && size.x >= size.z ? (away.x > 0.0 ? 0u : 1u)
                  : size.y >= size.z ? (away.y > 0.0 ? 2u : 3u) : (away.z > 0.0 ? 4u : 5u);
        tile += face;
    }}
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
    // A dome sun's entry holds 1 in its last place, a light's 0.
    float widest = entry.w > 0.5 ? WIDEST_DOME_SUN_REACH : WIDEST_SHADOW_REACH;
    search = clamp(search, 2.0 / SHADOW_TILE_SIZE, widest);
    float bias = texel_span * (1.0 + slope);
    float lit = soft_shadow_over(false, tile, st, depth, search, bias, texel_span, slope, span,
                                 softness, perspective, widest);
    uint card_atlas_width, card_atlas_height;
    {CARD_SHADOW_ATLAS_BINDING}.GetDimensions(card_atlas_width, card_atlas_height);
    if (card_atlas_width > 1u) {{
        // The card shadow atlas's texels are wider, and its depths coarser, so its bias is too.
        float widened = SHADOW_TILE_SIZE / CARD_SHADOW_TILE_SIZE;
        lit *= soft_shadow_over(true, tile, st, depth, max(search, 2.0 / CARD_SHADOW_TILE_SIZE),
                                2.0 * bias * widened, texel_span * widened, slope, span,
                                softness, perspective, widest);
    }}
    return lit;
}}
"""
