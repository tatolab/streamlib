# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light of the scene's rect and disk lights, added to the picture by a pass of its own.

A surface's shader runs over every pixel the surface covers, and adding the lights up is the most of
what it does. An opaque surface whose lights' shadows rays all found leaves that out: beside the rest
of its light it writes what share of the light it scatters, and of what it mirrors off each of up to
two skins, such as a wet film and the stone under it, and the normal and roughness of each. One pass
over the whole picture then adds up the lights for what every surface left.

Light is added up by the closures of a material as so much times what reaches it, so what a surface
leaves is that so much, carried through its layers beside the light itself.
"""

from __future__ import annotations

import re
from typing import Any

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, HDR_BRIGHTEST, HDR_COLOR, HDR_COLOR_FORMAT, NEARNESS, NORMALS, FramePass
from .scene_render_frame_program import ExtentOf
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_lights_worth_adding import LANDED_PRELUDE_SLANG
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_traced_shadow_shaders import TRACED_NEARNESS_BINDING, TRACED_NORMALS_BINDING

#: What the pass adding the lights up is timed as.
LANDING_PART = "lamps landing"
#: What the surfaces leave: what they scatter, with what the second skin mirrors in alpha; what the
#: first mirrors, with the share the scene's reflections found; and the normals and roughnesses.
LEFT_SCATTERED, LEFT_MIRRORED, LEFT_BY = "left scattered", "left mirrored", "left by"
LEFT_FORMATS = {LEFT_SCATTERED: "rgba16_float", LEFT_MIRRORED: "rgba16_float", LEFT_BY: "rgba32_float"}
LEFT_TARGETS: "dict[str, tuple[str, list[str]]]" = {
    name: (format, [*DRAWN_AND_READ_USAGE]) for name, format in LEFT_FORMATS.items()
}
_LEFT_BINDINGS = {LEFT_SCATTERED: "left_scattered", LEFT_MIRRORED: "left_mirrored", LEFT_BY: "left_by"}

#: Two numbers from 0 to 1 in one float, 12 bits each, which it holds whole.
_PACKING_SLANG = """
float packed(float2 pair) {
    float2 steps = round(saturate(pair) * 4095.0);
    return steps.x * 4096.0 + steps.y;
}

float2 unpacked(float both) {
    float high = floor(both / 4096.0);
    return float2(high, both - high * 4096.0) / 4095.0;
}

float packed_normal(float3 n) {
    n /= abs(n.x) + abs(n.y) + abs(n.z);
    float2 folded = n.z >= 0.0 ? n.xy : (1.0 - abs(n.yx)) * select(n.xy >= 0.0, 1.0, -1.0);
    return packed(folded * 0.5 + 0.5);
}

float3 unpacked_normal(float both) {
    float2 folded = unpacked(both) * 2.0 - 1.0;
    float3 n = float3(folded, 1.0 - abs(folded.x) - abs(folded.y));
    if (n.z < 0.0) n.xy = (1.0 - abs(n.yx)) * select(n.xy >= 0.0, 1.0, -1.0);
    return normalize(n);
}
"""

#: What the fragment stage of a surface leaving its lamps' light holds, and no other.
LEFT_SCATTERED_TARGET = "float4 left_scattered : SV_Target1;"
_BSDF = "struct BSDF { float3 response; float3 throughput; };\n"
_LEAVING_SLANG = (
    _PACKING_SLANG
    + """
// The light of a closure, and what of each kind of light the lamps are still to land on it it sends on.
struct BSDF {
    float3 response;
    float3 throughput;
    float3 scatters;
    float3 mirrors[2];
    __init(float3 of_response, float3 of_throughput) {
        response = of_response;
        throughput = of_throughput;
        scatters = mirrors[0] = mirrors[1] = float3(0.0, 0.0, 0.0);
    }
};

// Whether the lamps land on the fragment after it is drawn, and what was left for them: the normal it
// scatters by, and that and the roughness of each skin it mirrors off.
static bool lamps_land_later;
static float3 way_to_the_eye;
static bool scatters_by_a_normal;
static float3 normal_scattering;
static uint skins;
static float4 skin_mirroring[2];
// What the last closure asking for the lamps' light left: of which kind, and the share of it beside
// what it says itself.
static bool left_scattering;
static int left_to_skin;
static float3 left_by_the_closure;
static float3 left_scattered;
static float3 left_mirrored[2];

bool is_by_the_same(float3 one, float3 other) { return all(abs(one - other) < 1e-3); }

float3 lamps_scattered(float3 n) {
    left_scattering = lamps_land_later && (!scatters_by_a_normal || is_by_the_same(n, normal_scattering));
    if (left_scattering) {
        scatters_by_a_normal = true;
        normal_scattering = n;
        return float3(0.0, 0.0, 0.0);
    }
    return area_lights_reaching(n, n, -1.0);
}

float3 lamps_mirrored(float3 n, float3 v, float roughness, float3 reflects) {
    left_to_skin = -1;
    left_by_the_closure = reflects;
    // A closure sending light back where it came from is seen along another way.
    if (lamps_land_later && is_by_the_same(v, way_to_the_eye)) {
        for (uint skin = 0u; skin < 2u; skin++) {
            if (skin == skins) {
                skin_mirroring[skin] = float4(n, roughness);
                skins++;
            }
            if (is_by_the_same(n, skin_mirroring[skin].xyz) && abs(roughness - skin_mirroring[skin].w) < 1e-3) {
                left_to_skin = int(skin);
                return float3(0.0, 0.0, 0.0);
            }
        }
    }
    return area_lights_reaching(n, v, roughness) * reflects;
}

void nothing_is_left_yet(float3 towards_the_eye) {
    way_to_the_eye = towards_the_eye;
    lamps_land_later = THE_LIGHTS_LIGHT && THE_LIGHTS_CAST_SHADOWS && traced_faces == EVERY_FACE_TRACED;
    scatters_by_a_normal = left_scattering = false;
    normal_scattering = float3(0.0, 0.0, 1.0);
    skins = 0u;
    skin_mirroring[0] = skin_mirroring[1] = float4(0.0, 0.0, 1.0, 1.0);
    left_to_skin = -1;
    left_by_the_closure = left_scattered = left_mirrored[0] = left_mirrored[1] = float3(0.0, 0.0, 0.0);
}
"""
)

_OUTPUTS_SLANG = """
struct Drawn {
    float4 light : SV_Target0;
    float4 left_scattered : SV_Target1;
    float4 left_mirrored : SV_Target2;
    float4 left_by : SV_Target3;
};

float apart(float3 color) { return max(color.r, max(color.g, color.b)) - min(color.r, min(color.g, color.b)); }

Drawn main(VertexToFragment fragment) {
    Drawn result;
    result.light = light_drawn(fragment);
    // The skin mirroring the grayer, a film's, is left as its brightness alone.
    uint film = apart(left_mirrored[0]) < apart(left_mirrored[1]) && skins > 1u ? 0u : 1u;
    float3 tinted = THE_TINT;
    result.left_scattered = float4(left_scattered * tinted, dot(left_mirrored[film] * tinted, float3(1.0 / 3.0)));
    result.left_mirrored = float4(left_mirrored[1u - film] * tinted, reflections_found);
    result.left_by = float4(packed_normal(normal_scattering), packed_normal(skin_mirroring[1u - film].xyz),
                            packed_normal(skin_mirroring[film].xyz),
                            packed(float2(skin_mirroring[1u - film].w, skin_mirroring[film].w)));
    return result;
}
"""
_ENTRY = "float4 main(VertexToFragment fragment) : SV_Target\n"
_SCATTERED_READ = "area_lights_reaching(N, N, -1.0);"
_MIRRORED_READ = "area_lights_reaching(N, V, sqrt(avgAlpha)) * FG;"
_RESULT = re.compile(r"^(\s*)result\.response = (.*);$", re.M)
_CLOSURE = re.compile(r"(float3 Li = mx_environment_(irradiance|radiance)\(.*\);\n\s*)bsdf\.response = Li \* (.*);")
_ADDED = re.compile(r"^(\s*)(\w+)\.color \+= occlusion \* (\w+)\.response;$", re.M)
_OPACITY = re.compile(r"^(\s*)\w+\.color \*= surfaceOpacity;$", re.M)


def leaves_its_lamps(fragment: str) -> bool:
    """Whether the `fragment` of an opaque surface can leave the lamps' light to the pass: one lit by
    them as MaterialX lights every closure, that does not shadow itself."""
    return (
        fragment.count(_BSDF) == fragment.count(_ENTRY) == fragment.count(_SCATTERED_READ) == fragment.count(_MIRRORED_READ) == 1
        and "SHADOWS_ITSELF = true" not in fragment
        and len(_ADDED.findall(fragment)) == 1
        and len(re.findall(r"Li = mx_environment_\w+\(", fragment)) == len(_CLOSURE.findall(fragment))
    )


def leaving_its_lamps(fragment: str, tint: "str | None") -> str:
    """`fragment`, which `leaves_its_lamps`, leaving their light to the pass; `tint`, Slang of the
    fragment, colors what it draws where it is given."""
    fragment = fragment.replace(_BSDF, _LEAVING_SLANG)
    fragment = fragment.replace(_SCATTERED_READ, "lamps_scattered(N);")
    fragment = fragment.replace(_MIRRORED_READ, "lamps_mirrored(N, V, sqrt(avgAlpha), FG);")
    fragment = _RESULT.sub(_carried_on, fragment)
    fragment = _CLOSURE.sub(_left, fragment)
    fragment = _ADDED.sub(
        r"\g<0>\n\1left_scattered = occlusion * \3.scatters;\n\1left_mirrored[0] = occlusion * \3.mirrors[0];"
        r"\n\1left_mirrored[1] = occlusion * \3.mirrors[1];",
        fragment,
    )
    fragment = _OPACITY.sub(
        r"\g<0>\n\1left_scattered *= surfaceOpacity; left_mirrored[0] *= surfaceOpacity; left_mirrored[1] *= surfaceOpacity;",
        fragment,
    )
    reached = "traced_shadows_reach(fragment.clip_position, fragment.camera_depth);\n"
    fragment = fragment.replace(reached, reached + "    nothing_is_left_yet(normalize(u_viewPosition - fragment.world_position));\n", 1)
    fragment = fragment.replace(_ENTRY, "float4 light_drawn(VertexToFragment fragment)\n")
    return fragment + _OUTPUTS_SLANG.replace("THE_TINT", tint or "float3(1.0, 1.0, 1.0)")


def _carried_on(line: "re.Match[str]") -> str:
    """What a closure combining others' light sends on, as it does their light."""
    indent, sent = line.groups()
    return line[0] + "".join(
        f"\n{indent}result.{kind} = {sent.replace('.response', f'.{kind}')};" for kind in ("scatters", "mirrors[0]", "mirrors[1]")
    )


def _left(lines: "re.Match[str]") -> str:
    """What a closure asking for the light around it leaves of the lamps'."""
    _asked, read, share = lines.groups()
    if read == "irradiance":
        return f"{lines[0]}\n        if (left_scattering) bsdf.scatters = {share};"
    return lines[0] + "".join(
        f"\n        if (left_to_skin == {skin}) bsdf.mirrors[{skin}] = left_by_the_closure * {share};" for skin in (0, 1)
    )


_NOTHING_LEFT_SLANG = """
struct Left { float4 scattered : SV_Target0; float4 mirrored : SV_Target1; float4 by : SV_Target2; };
Left main(float4 position : SV_Position) {
    Left left;
    left.scattered = left.mirrored = left.by = float4(0.0, 0.0, 0.0, 0.0);
    return left;
}
"""

LANDING_FRAGMENT_SLANG = (
    LANDED_PRELUDE_SLANG
    + _PACKING_SLANG
    + f"""
[[vk::binding(60, 0)]] Sampler2D left_scattered;
[[vk::binding(61, 0)]] Sampler2D left_mirrored;
[[vk::binding(62, 0)]] Sampler2D left_by;

float4 main(float4 position : SV_Position) : SV_Target0 {{
    int3 pixel = int3(int2(position.xy), 0);
    float4 scattered = left_scattered.Load(pixel), mirrored = left_mirrored.Load(pixel);
    if (all(scattered <= 0.0) && all(mirrored.rgb <= 0.0)) discard;
    float nearness = {TRACED_NEARNESS_BINDING}.Load(pixel).r;
    float3 flat_normal = normalize({TRACED_NORMALS_BINDING}.Load(pixel).xyz);
    float depth = depth_of(nearness);
    float3 p = point_at(pixel.xy, depth);
    float3 v = normalize(ray_origin.w > 0.5 ? view.eye - p : -view.forward);
    if (dot(flat_normal, v) < 0.0) flat_normal = -flat_normal;
    area_lights_reach(p, flat_normal);
    traced_shadows_reach(position, depth);
    reflections_found = mirrored.a;
    float4 by = left_by.Load(pixel);
    float2 roughness = unpacked(by.w);
    float3 light = float3(0.0, 0.0, 0.0);
    if (any(scattered.rgb > 0.0)) {{
        float3 n = unpacked_normal(by.x);
        light += scattered.rgb * area_lights_reaching(n, n, -1.0);
    }}
    if (any(mirrored.rgb > 0.0)) light += mirrored.rgb * area_lights_reaching(unpacked_normal(by.y), v, roughness.x);
    if (scattered.a > 0.0) light += scattered.a * area_lights_reaching(unpacked_normal(by.z), v, roughness.y);
    return float4(min(light, {HDR_BRIGHTEST!r}), 0.0);
}}
"""
)


class LampsLanding:
    """The kernel adding the lights up, and the one that leaves nothing for it ahead of the surfaces."""

    def __init__(self, gpu: Any) -> None:
        self._nothing_left = gpu.create_graphics_kernel(
            color_attachment_formats=list(LEFT_FORMATS.values()),
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=_NOTHING_LEFT_SLANG,
            label="scene-render-nothing-left-for-the-lamps",
        )
        self._landing = gpu.create_graphics_kernel(
            color_attachment_formats=[HDR_COLOR_FORMAT],
            vertex_source=FULL_SCREEN_TRIANGLE_SLANG,
            fragment_source=LANDING_FRAGMENT_SLANG,
            label="scene-render-lamps-landing",
            color_blend={
                "src_color_factor": "one", "dst_color_factor": "one", "src_alpha_factor": "zero", "dst_alpha_factor": "one",
            },
            push_constant_size=SCENE_RENDER_PUSH_CONSTANT_SIZE,
        )

    def leaving_nothing(self, targets: Any, extent: Any) -> FramePass:
        """The pass ahead of the surfaces', after which none of them left anything."""
        return FramePass(
            LANDING_PART,
            self._nothing_left,
            {"bindings": {}, "color_targets": [targets[name] for name in LEFT_FORMATS], "extent": extent, "vertex_count": 3},
        )

    def landing(self, bindings: "dict[str, Any]", targets: Any, constants: Any) -> FramePass:
        """The pass adding what the lights land on what the opaque surfaces in `targets` left."""
        read = set(self._landing.binding_names)
        bound = {
            **bindings,
            TRACED_NEARNESS_BINDING: targets[NEARNESS],
            TRACED_NORMALS_BINDING: targets[NORMALS],
            **{binding: targets[name] for name, binding in _LEFT_BINDINGS.items()},
        }
        return FramePass(
            LANDING_PART,
            self._landing,
            {
                "bindings": {name: texture for name, texture in bound.items() if name in read},
                "color_targets": [targets[HDR_COLOR]],
                "keep": [targets[HDR_COLOR]],
                "extent": ExtentOf(),
                "vertex_count": 3,
                "push_constants": constants,
            },
        )
