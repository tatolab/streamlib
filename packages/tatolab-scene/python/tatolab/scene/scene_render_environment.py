# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light a Scene Render's dome light casts from its image, prefiltered on the GPU.

A dome light's latitude-longitude image is drawn into a cube in the stage's space, turned as the
dome is, then prefiltered into the two cubes the color pass reads: one whose mip levels hold the
light a surface of rising roughness reflects, and one of the light a rough surface takes from
every direction. With the table of the reflection's scale and bias by angle and roughness, they
make the split-sum approximation Filament lights with: "Image based lights" in Filament's
"Physically Based Rendering in Filament" (https://google.github.io/filament/Filament.html),
prefiltered by importance sampling each level from the mip levels of the cube (Křivánek and
Colbert, "Real-time Shading with Filtered Importance Sampling", 2008), as Filament's own cmgen
does. The cube the image is drawn into is kept too, as the backdrop the camera sees where no
surface covers the picture. The light of the image's suns (`scene_render_dome_suns`) is
prefiltered again into cubes of its own, a sun to each channel. The cubes are made when the image
or the dome's turn changes, never per frame; the dome's color and intensity scale them as the
color pass and the tone map read
them.
"""

from __future__ import annotations

import math
import struct
from typing import Any

import numpy

from tatolab.sdk import log

from .scene_render_dome_suns import (
    SUNS_IMAGE_FORMAT,
    SUNS_IRRADIANCE_BINDING,
    SUNS_SPECULAR_BINDING,
    DomeSuns,
)
from .scene_render_frame_passes import Backdrop
from .scene_render_occlusion import rays_of

#: The format every cube is drawn in: light brighter than 1 kept.
ENVIRONMENT_FORMAT = "rgba16_float"
#: Drawn into, then sampled.
DRAWN_AND_SAMPLED_USAGE = ["render_attachment", "texture_binding"]
SAMPLED_USAGE = ["texture_binding"]

#: The side of the reflections cube's first level, which a mirror reflects.
SPECULAR_SIDE = 256
#: The reflections cube's levels, a perceptual roughness each, from 0 to 1.
SPECULAR_LEVELS = 6
#: The side of the cube of light a rough surface takes from every direction.
IRRADIANCE_SIDE = 32
#: The side of the table of the reflection's scale and bias.
DFG_SIDE = 128
#: The longest side of the cube the image is drawn into before it is prefiltered.
LONGEST_SOURCE_SIDE = 1024
#: The shortest.
SHORTEST_SOURCE_SIDE = 32
#: Samples taken for each texel of a prefiltered level, and of the table.
PREFILTER_SAMPLES = 256
DFG_SAMPLES = 512
#: The side of a cube bound while the scene has no image to light from, which no draw reads.
PLACEHOLDER_SIDE = 4

#: The bindings the color pass reads the light with.
SPECULAR_BINDING = "environment_specular"
IRRADIANCE_BINDING = "environment_irradiance"
DFG_BINDING = "environment_dfg"

#: Filtered between texels and between levels.
TRILINEAR = {"filter": "linear", "mipmap": "linear"}

_FULL_SCREEN_TRIANGLE_SLANG = """
struct ToFragment {
    float4 position : SV_Position;
    // Across and down the target, 0 to 1.
    float2 across : ACROSS;
};

ToFragment main(uint corner : SV_VulkanVertexID) {
    float2 at = float2(float((corner << 1u) & 2u), float(corner & 2u));
    ToFragment output;
    output.position = float4(at * 2.0 - 1.0, 0.0, 1.0);
    output.across = at;
    return output;
}
"""

_SAMPLING_SLANG = """
static const float PI = 3.14159265358979;

struct ToFragment {
    float4 position : SV_Position;
    float2 across : ACROSS;
};

// The direction through the point `across` and down face `face` of a cube, in the order +X, -X,
// +Y, -Y, +Z, -Z, as a sampler reads it.
float3 face_direction(uint face, float2 across) {
    float s = across.x * 2.0 - 1.0;
    float t = across.y * 2.0 - 1.0;
    if (face == 0u) return normalize(float3(1.0, -t, -s));
    if (face == 1u) return normalize(float3(-1.0, -t, s));
    if (face == 2u) return normalize(float3(s, 1.0, t));
    if (face == 3u) return normalize(float3(s, -1.0, -t));
    if (face == 4u) return normalize(float3(s, -t, 1.0));
    return normalize(float3(-s, -t, -1.0));
}

// The `index`th of `count` points of the Hammersley set over the unit square.
float2 hammersley(uint index, uint count) {
    return float2((float(index) + 0.5) / float(count), float(reversebits(index)) * 2.3283064365386963e-10);
}

// A direction about `n` from `local`, given in a frame whose +Z is `n`.
float3 about(float3 n, float3 local) {
    float3 up = abs(n.z) < 0.999 ? float3(0.0, 0.0, 1.0) : float3(1.0, 0.0, 0.0);
    float3 tangent = normalize(cross(up, n));
    float3 bitangent = cross(n, tangent);
    return tangent * local.x + bitangent * local.y + n * local.z;
}

// A half vector about +Z drawn from the GGX distribution of roughness `alpha`.
float3 ggx_half_vector(float2 xi, float alpha) {
    float phi = 2.0 * PI * xi.x;
    // Clamped, since at a roughness near 0 the quotient rounds to just over 1, and the sine
    // of that would be NaN.
    float cos_theta = saturate(sqrt((1.0 - xi.y) / (1.0 + (alpha * alpha - 1.0) * xi.y)));
    float sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
    return float3(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
}

float distribution_ggx(float n_dot_h, float alpha) {
    float alpha_squared = alpha * alpha;
    float d = n_dot_h * n_dot_h * (alpha_squared - 1.0) + 1.0;
    return alpha_squared / (PI * d * d);
}
"""

#: The image drawn into one face of the source cube: each texel's direction turned into the
#: image's frame and read at its latitude and longitude as OpenEXR lays a map out.
_IMAGE_TO_CUBE_SLANG = _SAMPLING_SLANG + """
struct ImageToCube {
    float4 into_the_image_0;
    float4 into_the_image_1;
    float4 into_the_image_2;
    uint face;
    uint srgb;
};
[[vk::push_constant]] ConstantBuffer<ImageToCube> drawing;
[[vk::binding(0, 0)]] Sampler2D image;

float srgb_to_linear(float c) {
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

float4 main(ToFragment fragment) : SV_Target0 {
    float3 direction = face_direction(drawing.face, fragment.across);
    float3 turned = float3(dot(drawing.into_the_image_0.xyz, direction),
                           dot(drawing.into_the_image_1.xyz, direction),
                           dot(drawing.into_the_image_2.xyz, direction));
    float latitude = asin(clamp(turned.y, -1.0, 1.0));
    float longitude = atan2(turned.x, turned.z);
    float2 st = float2(0.5 - longitude / (2.0 * PI), 0.5 - latitude / PI);
    float4 texel = image.SampleLevel(st, 0.0);
    float3 light = texel.rgb;
    if (drawing.srgb != 0u) {
        light = float3(srgb_to_linear(light.r), srgb_to_linear(light.g), srgb_to_linear(light.b));
    }
    // Alpha is carried through, as the image of the suns' light holds a sun in it too.
    return float4(light, drawing.srgb != 0u ? 1.0 : texel.a);
}
"""

_IMAGE_TO_CUBE_PUSH_CONSTANT_FORMAT = "<12f2I"

#: One level of one face of the reflections cube: the source's light around the texel's
#: direction weighed by the GGX lobe of the level's roughness, taking the viewer along the
#: direction as the split sum does, each sample read from the source level whose texels cover
#: the solid angle it stands for.
_SPECULAR_SLANG = _SAMPLING_SLANG + """
struct Prefilter {
    uint face;
    float roughness;
    float source_side;
    uint sample_count;
};
[[vk::push_constant]] ConstantBuffer<Prefilter> drawing;
[[vk::binding(0, 0)]] SamplerCube source;

float4 main(ToFragment fragment) : SV_Target0 {
    float3 n = face_direction(drawing.face, fragment.across);
    if (drawing.roughness <= 0.0) return source.SampleLevel(n, 0.0);
    float alpha = drawing.roughness * drawing.roughness;
    float texel_solid_angle = 4.0 * PI / (6.0 * drawing.source_side * drawing.source_side);
    float4 light = float4(0.0, 0.0, 0.0, 0.0);
    float weight = 0.0;
    for (uint index = 0u; index < drawing.sample_count; index++) {
        float3 h_local = ggx_half_vector(hammersley(index, drawing.sample_count), alpha);
        float3 h = about(n, h_local);
        float3 l = 2.0 * dot(n, h) * h - n;
        float n_dot_l = dot(n, l);
        if (n_dot_l <= 0.0) continue;
        // With the viewer along n, the half vector's angle to it and to the viewer agree.
        float pdf = distribution_ggx(h_local.z, alpha) * 0.25;
        float sample_solid_angle = 1.0 / (float(drawing.sample_count) * pdf + 1e-6);
        float level = max(0.5 * log2(sample_solid_angle / texel_solid_angle) + 1.0, 0.0);
        light += source.SampleLevel(l, level) * n_dot_l;
        weight += n_dot_l;
    }
    return light / max(weight, 1e-6);
}
"""

#: One face of the irradiance cube: the source's light over the hemisphere about the texel's
#: direction, weighed by its cosine, as a Lambertian surface takes it, over pi.
_IRRADIANCE_SLANG = _SAMPLING_SLANG + """
struct Prefilter {
    uint face;
    float roughness;
    float source_side;
    uint sample_count;
};
[[vk::push_constant]] ConstantBuffer<Prefilter> drawing;
[[vk::binding(0, 0)]] SamplerCube source;

float4 main(ToFragment fragment) : SV_Target0 {
    float3 n = face_direction(drawing.face, fragment.across);
    float texel_solid_angle = 4.0 * PI / (6.0 * drawing.source_side * drawing.source_side);
    float4 light = float4(0.0, 0.0, 0.0, 0.0);
    for (uint index = 0u; index < drawing.sample_count; index++) {
        float2 xi = hammersley(index, drawing.sample_count);
        float phi = 2.0 * PI * xi.x;
        float cos_theta = sqrt(1.0 - xi.y);
        float sin_theta = sqrt(xi.y);
        float3 l = about(n, float3(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta));
        float pdf = max(cos_theta, 1e-4) / PI;
        float sample_solid_angle = 1.0 / (float(drawing.sample_count) * pdf);
        float level = max(0.5 * log2(sample_solid_angle / texel_solid_angle) + 1.0, 0.0);
        light += source.SampleLevel(l, level);
    }
    return light / float(drawing.sample_count);
}
"""

_PREFILTER_PUSH_CONSTANT_FORMAT = "<IffI"

#: The table of the split sum's second term, across by the cosine of the view's angle to the
#: normal and down by perceptual roughness: the scale and bias of F0 in the light a white
#: environment reflects, with Filament's height-correlated Smith visibility.
_DFG_SLANG = _SAMPLING_SLANG + """
struct Table {
    uint sample_count;
};
[[vk::push_constant]] ConstantBuffer<Table> drawing;

float visibility_smith_correlated(float n_dot_v, float n_dot_l, float alpha) {
    float alpha_squared = alpha * alpha;
    float v = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - alpha_squared) + alpha_squared);
    float l = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - alpha_squared) + alpha_squared);
    return 0.5 / max(v + l, 1e-6);
}

float4 main(ToFragment fragment) : SV_Target0 {
    float n_dot_v = max(fragment.across.x, 1e-3);
    float roughness = fragment.across.y;
    float alpha = max(roughness * roughness, 1e-3);
    float3 v = float3(sqrt(1.0 - n_dot_v * n_dot_v), 0.0, n_dot_v);
    float scale = 0.0;
    float bias = 0.0;
    for (uint index = 0u; index < drawing.sample_count; index++) {
        float3 h = ggx_half_vector(hammersley(index, drawing.sample_count), alpha);
        float3 l = 2.0 * dot(v, h) * h - v;
        float n_dot_l = l.z;
        if (n_dot_l <= 0.0) continue;
        float v_dot_h = saturate(dot(v, h));
        float visible = visibility_smith_correlated(n_dot_v, n_dot_l, alpha) * 4.0 * n_dot_l
                      * v_dot_h / max(h.z, 1e-6);
        float fresnel = pow(1.0 - v_dot_h, 5.0);
        scale += (1.0 - fresnel) * visible;
        bias += fresnel * visible;
    }
    return float4(scale, bias, 0.0, 1.0) / float4(float(drawing.sample_count), float(drawing.sample_count), 1.0, 1.0);
}
"""

#: A color filling a whole target, as a placeholder cube's faces are.
_CONSTANT_SLANG = """
struct ToFragment {
    float4 position : SV_Position;
    float2 across : ACROSS;
};
float4 main(ToFragment fragment) : SV_Target0 {
    return float4(0.0, 0.0, 0.0, 1.0);
}
"""

CUBE_FACES = 6


def source_side_for(image_width: int) -> int:
    """The side of the cube an image `image_width` texels around is drawn into: a quarter of
    its width, a power of two between `SHORTEST_SOURCE_SIDE` and `LONGEST_SOURCE_SIDE`."""
    quarter = max(image_width // 4, 1)
    return min(max(1 << (quarter.bit_length() - 1), SHORTEST_SOURCE_SIDE), LONGEST_SOURCE_SIDE)


def full_chain(side: int) -> int:
    """How many mip levels a texture of `side` halves down to one texel through."""
    return side.bit_length()


def level_roughness(level: int) -> float:
    """The perceptual roughness level `level` of the reflections cube holds: Filament reads a
    roughness `r` at level `(SPECULAR_LEVELS - 1) * r * (2 - r)`, so this inverts that."""
    share = level / (SPECULAR_LEVELS - 1)
    return 1.0 - math.sqrt(max(1.0 - share, 0.0))


class EnvironmentKernels:
    """The kernels that make the environment's cubes and the table, made once with the node."""

    def __init__(self, gpu: Any) -> None:
        def kernel(name: str, fragment: str, push_format: str, samplers: "dict[str, Any] | None") -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=[ENVIRONMENT_FORMAT],
                vertex_source=_FULL_SCREEN_TRIANGLE_SLANG,
                fragment_source=fragment,
                push_constant_size=struct.calcsize(push_format),
                samplers=samplers,
                label=f"scene-render-environment-{name}",
            )

        self.image_to_cube = kernel(
            "image-to-cube",
            _IMAGE_TO_CUBE_SLANG,
            _IMAGE_TO_CUBE_PUSH_CONSTANT_FORMAT,
            {"image": {"filter": "linear", "address": "repeat"}},
        )
        self.specular = kernel(
            "specular", _SPECULAR_SLANG, _PREFILTER_PUSH_CONSTANT_FORMAT, {"source": TRILINEAR}
        )
        self.irradiance = kernel(
            "irradiance", _IRRADIANCE_SLANG, _PREFILTER_PUSH_CONSTANT_FORMAT, {"source": TRILINEAR}
        )
        self.dfg = kernel("dfg", _DFG_SLANG, "<I", None)
        self.constant = gpu.create_graphics_kernel(
            color_attachment_formats=[ENVIRONMENT_FORMAT],
            vertex_source=_FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=_CONSTANT_SLANG,
            label="scene-render-environment-placeholder",
        )


def _draw_faces(
    kernel: Any, target: Any, side: int, level: int, bindings: "dict[str, Any]", push: Any = None
) -> None:
    """Draw `kernel` into each face of level `level` of the cube `target`, its push constants
    for each face from `push(face)` where it takes any."""
    for face in range(CUBE_FACES):
        pushed = {} if push is None else {"push_constants": push(face)}
        kernel.draw(
            bindings=bindings,
            color_targets=[target],
            extent=(max(side >> level, 1), max(side >> level, 1)),
            vertex_count=3,
            color_target_mip_levels=[level],
            color_target_array_layers=[face],
            **pushed,
        )


class EnvironmentLight:
    """The cubes and table the color pass lights a scene's dome light from, made again only
    when the dome's image or its turn changes; placeholders while the scene has no image."""

    def __init__(self, kernels: EnvironmentKernels, suns: DomeSuns) -> None:
        self._kernels = kernels
        self._suns = suns
        self._dfg: Any = None
        self._placeholder: Any = None
        # The image and turn the cubes held were made from, and the cubes: the reflections,
        # the irradiance and the backdrop.
        self._made_from: Any = None
        # The reflections, irradiance and backdrop cubes, then the suns' reflections and
        # irradiance cubes where the image has suns.
        self._cubes: "tuple[Any, ...] | None" = None
        self._radiance: "tuple[float, float, float]" = (0.0, 0.0, 0.0)
        self._warned: "set[str]" = set()

    def bindings(self, gpu: Any, textures: Any) -> "dict[str, Any]":
        """The color pass's bindings for `textures`' environment, made first where it changed.
        The GPU refusing what the cubes need is warned about once, and the scene is drawn with
        its dome light lit as if its image were its color alone."""
        self.hold_what_every_scene_reads(gpu)
        environment = textures.environment
        made_from = None if environment is None else (environment[0], tuple(environment[4]))
        if made_from != self._made_from:
            cubes = None
            if environment is not None:
                try:
                    cubes = self._cubes_of(gpu, textures, environment)
                except RuntimeError as refusal:
                    self._warn_once(f"Scene Render lights its dome light without its image {environment[0]}: {refusal}")
            self._let_go_of_the_cubes()
            self._cubes, self._made_from = cubes, made_from
        self._radiance = (0.0, 0.0, 0.0)
        if self._cubes is not None and textures.environment_radiance is not None:
            self._radiance = textures.environment_radiance
        placeholder = self._placeholder_cube(gpu)
        cubes = self._cubes or (placeholder,) * 3
        suns_specular, suns_irradiance = cubes[3:] or (placeholder, placeholder)
        return {
            SPECULAR_BINDING: cubes[0],
            IRRADIANCE_BINDING: cubes[1],
            DFG_BINDING: self._dfg,
            SUNS_SPECULAR_BINDING: suns_specular,
            SUNS_IRRADIANCE_BINDING: suns_irradiance,
        }

    def hold_what_every_scene_reads(self, gpu: Any) -> None:
        """Hold the table and the placeholder `bindings` hands back whatever the scene, raising
        where the GPU refuses them, while what the color pass was handed last is still whole."""
        if self._dfg is None:
            self._dfg = self._the_dfg_table(gpu)
        self._placeholder_cube(gpu)

    def backdrop(self, gpu: Any, view: Any) -> Backdrop:
        """The dome's image the camera sees behind the scene through `view`, as
        `DrawingTextures.view` hands it back: a black placeholder with no light while the scene
        has no image to show."""
        _, directions = rays_of(view)
        rays = tuple(tuple(float(number) for number in direction) for direction in directions)
        if self._cubes is None:
            return Backdrop(self._placeholder_cube(gpu), (0.0, 0.0, 0.0), rays)
        return Backdrop(self._cubes[2], self._radiance, rays)

    def _warn_once(self, warning: str) -> None:
        if warning not in self._warned:
            self._warned.add(warning)
            log.warning(warning)

    def _let_go_of_the_cubes(self) -> None:
        if self._cubes is not None:
            for cube in self._cubes:
                cube.close()
            self._cubes = None

    def _the_dfg_table(self, gpu: Any) -> Any:
        table = gpu.acquire_texture(
            DFG_SIDE, DFG_SIDE, ENVIRONMENT_FORMAT, DRAWN_AND_SAMPLED_USAGE, stays_in_the_node=True
        )
        self._kernels.dfg.draw(
            bindings={},
            color_targets=[table],
            extent=(DFG_SIDE, DFG_SIDE),
            vertex_count=3,
            push_constants=struct.pack("<I", DFG_SAMPLES),
        )
        return table

    def _placeholder_cube(self, gpu: Any) -> Any:
        """A small black cube bound in place of the environment's while there is none."""
        if self._placeholder is None:
            cube = gpu.acquire_texture(
                PLACEHOLDER_SIDE, PLACEHOLDER_SIDE, ENVIRONMENT_FORMAT, DRAWN_AND_SAMPLED_USAGE, cube=True
            )
            _draw_faces(self._kernels.constant, cube, PLACEHOLDER_SIDE, 0, {})
            self._placeholder = cube
        return self._placeholder

    def _image_of(self, gpu: Any, size: "tuple[int, int]", texture_format: str, texels: bytes) -> Any:
        """A texture of a latitude-longitude image `size` wide and high holding `texels`."""
        width, height = size
        image = gpu.acquire_texture(width, height, texture_format, SAMPLED_USAGE, stays_in_the_node=True)
        channel = numpy.uint8 if texture_format == "rgba8_unorm" else numpy.float16
        image.lock(read_only=False)
        try:
            image.as_numpy()[:height, :width] = numpy.frombuffer(texels, dtype=channel).reshape(height, width, 4)
        finally:
            image.unlock()
        return image

    def _prefiltered(self, gpu: Any, environment: Any, texture_format: str, texels: bytes) -> "tuple[Any, Any, Any]":
        """The reflections and irradiance cubes of the latitude-longitude image `texels` holds,
        turned as `environment`'s dome is, and the cube it was drawn into first."""
        _, width, height, _, into_the_image = environment
        source_side = source_side_for(width)
        made: "list[Any]" = []
        try:
            image = self._image_of(gpu, (width, height), texture_format, texels)
            made.append(image)
            source = gpu.acquire_texture(
                source_side,
                source_side,
                ENVIRONMENT_FORMAT,
                DRAWN_AND_SAMPLED_USAGE,
                mip_level_count=full_chain(source_side),
                cube=True,
            )
            made.append(source)
            rows = [into_the_image[row * 3 : row * 3 + 3] + [0.0] for row in range(3)]
            srgb = 1 if texture_format == "rgba8_unorm" else 0
            _draw_faces(
                self._kernels.image_to_cube,
                source,
                source_side,
                0,
                {"image": image},
                lambda face: struct.pack(
                    _IMAGE_TO_CUBE_PUSH_CONSTANT_FORMAT, *rows[0], *rows[1], *rows[2], face, srgb
                ),
            )
            gpu.fill_mip_chain(source)
            specular = gpu.acquire_texture(
                SPECULAR_SIDE,
                SPECULAR_SIDE,
                ENVIRONMENT_FORMAT,
                DRAWN_AND_SAMPLED_USAGE,
                mip_level_count=SPECULAR_LEVELS,
                cube=True,
            )
            made.append(specular)
            for level in range(SPECULAR_LEVELS):
                roughness = level_roughness(level)
                _draw_faces(
                    self._kernels.specular,
                    specular,
                    SPECULAR_SIDE,
                    level,
                    {"source": source},
                    lambda face: struct.pack(
                        _PREFILTER_PUSH_CONSTANT_FORMAT, face, roughness, float(source_side), PREFILTER_SAMPLES
                    ),
                )
            irradiance = gpu.acquire_texture(
                IRRADIANCE_SIDE, IRRADIANCE_SIDE, ENVIRONMENT_FORMAT, DRAWN_AND_SAMPLED_USAGE, cube=True
            )
            made.append(irradiance)
            _draw_faces(
                self._kernels.irradiance,
                irradiance,
                IRRADIANCE_SIDE,
                0,
                {"source": source},
                lambda face: struct.pack(
                    _PREFILTER_PUSH_CONSTANT_FORMAT, face, 1.0, float(source_side), PREFILTER_SAMPLES
                ),
            )
        except BaseException:
            for texture in made:
                texture.close()
            raise
        image.close()
        return specular, irradiance, source

    def _cubes_of(self, gpu: Any, textures: Any, environment: Any) -> "tuple[Any, ...]":
        """The reflections, irradiance and backdrop cubes of the image `environment` names, drawn
        from `textures`' texels of it, then the reflections and irradiance cubes of its suns'
        light where it has suns and the GPU makes them."""
        specular, irradiance, backdrop = self._prefiltered(
            gpu, environment, environment[3], textures.environment_texels()
        )
        suns_texels = self._suns.of_the_image(textures).suns_texels
        if suns_texels is None:
            return specular, irradiance, backdrop
        try:
            suns_specular, suns_irradiance, suns_source = self._prefiltered(
                gpu, environment, SUNS_IMAGE_FORMAT, suns_texels
            )
        except RuntimeError as refusal:
            self._warn_once(f"Scene Render lights its dome light without its suns' shadows: {refusal}")
            return specular, irradiance, backdrop
        suns_source.close()
        return specular, irradiance, backdrop, suns_specular, suns_irradiance
