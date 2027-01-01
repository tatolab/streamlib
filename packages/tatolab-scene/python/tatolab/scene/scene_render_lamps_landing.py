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

from .scene_render_frame_passes import DRAWN_AND_READ_USAGE, HDR_COLOR, HDR_COLOR_FORMAT, NEARNESS, NORMALS, FramePass, ProgramTargets
from .scene_render_frame_program import ExtentOf, ProgramTexture
from .scene_render_images import FULL_SCREEN_TRIANGLE_SLANG
from .scene_render_lamps_landing_shaders import (
    FEW_BINDINGS,
    FEW_LIGHTS_FRAGMENT_SLANG,
    LANDING_FRAGMENT_SLANG,
    LEFT_BINDINGS,
    PACKING_SLANG,
    REST_BINDINGS,
)
from .scene_render_shaders import SCENE_RENDER_PUSH_CONSTANT_SIZE
from .scene_render_traced_shadow_shaders import TRACED_NEARNESS_BINDING, TRACED_NORMALS_BINDING

#: What the surfaces leave, by what each is read as: what they scatter, with what a film mirrors in
#: alpha; what lies under it mirrors, with the share the scene's reflections found; and the normals
#: they do it by, with both roughnesses.
LEFT_FORMATS = ("rgba16_float", "rgba16_float", "rgba32_float")
#: What the passes are timed as: finding the few lights that matter, and adding them up.
FEW_LIGHTS_PART = "lights worth adding"
LANDING_PART = "lamps landing"

_BSDF = "struct BSDF { float3 response; float3 throughput; };\n"
_LEAVING_SLANG = (
    PACKING_SLANG
    + """
// The light of a closure, and what of each kind of light the lamps are still to land on it it sends on.
struct BSDF {
    float3 response;
    float3 throughput;
    float3 scatters;
    // Off the one skin and off the other.
    float3 mirrors_0;
    float3 mirrors_1;
    __init(float3 of_response, float3 of_throughput) {
        response = of_response;
        throughput = of_throughput;
        scatters = mirrors_0 = mirrors_1 = float3(0.0, 0.0, 0.0);
    }
};

// Whether the lamps land on the fragment after it is drawn, and what was left for them: the normal it
// scatters by, and that and the roughness of each skin it mirrors off.
static bool lamps_land_later;
static float3 way_to_the_eye;
static bool scatters_by_a_normal;
static float3 normal_scattering;
static bool skin_0_mirrors;
static bool skin_1_mirrors;
static float4 skin_0;
static float4 skin_1;
// What the last closure asking for the lamps' light left: of which kind, and the share of it beside
// what it says itself.
static bool left_scattering;
static int left_to_skin;
static float3 left_by_the_closure;
static float3 left_scattered;
static float3 left_mirrored_0;
static float3 left_mirrored_1;

bool is_by_the_same(float3 one, float3 other) { return all(abs(one - other) < 1e-3); }

bool is_the_skin(float4 one, float4 other) { return all(abs(one - other) < 1e-3); }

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
        float4 skin = float4(n, roughness);
        if (!skin_0_mirrors || is_the_skin(skin, skin_0)) {
            skin_0_mirrors = true;
            skin_0 = skin;
            left_to_skin = 0;
        } else if (!skin_1_mirrors || is_the_skin(skin, skin_1)) {
            skin_1_mirrors = true;
            skin_1 = skin;
            left_to_skin = 1;
        }
        if (left_to_skin >= 0) return float3(0.0, 0.0, 0.0);
    }
    return area_lights_reaching(n, v, roughness) * reflects;
}

void nothing_is_left_yet(float3 towards_the_eye) {
    way_to_the_eye = towards_the_eye;
    lamps_land_later = THE_LIGHTS_LIGHT && THE_LIGHTS_CAST_SHADOWS && traced_faces == EVERY_FACE_TRACED;
    scatters_by_a_normal = left_scattering = false;
    normal_scattering = float3(0.0, 0.0, 1.0);
    skin_0_mirrors = skin_1_mirrors = false;
    skin_0 = skin_1 = float4(0.0, 0.0, 1.0, 1.0);
    left_to_skin = -1;
    left_by_the_closure = left_scattered = left_mirrored_0 = left_mirrored_1 = float3(0.0, 0.0, 0.0);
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

[shader("fragment")]
Drawn main(VertexToFragment fragment) {
    Drawn result;
    result.light = light_drawn(fragment);
    // The skin mirroring the grayer, a film's, is left as its brightness alone.
    bool film_first = skin_1_mirrors && apart(left_mirrored_0) < apart(left_mirrored_1);
    float3 film_mirrored = film_first ? left_mirrored_0 : left_mirrored_1;
    float3 under_mirrored = film_first ? left_mirrored_1 : left_mirrored_0;
    float4 film = film_first ? skin_0 : skin_1, under = film_first ? skin_1 : skin_0;
    float3 tinted = THE_TINT;
    result.left_scattered = float4(left_scattered * tinted, dot(film_mirrored * tinted, float3(1.0 / 3.0)));
    result.left_mirrored = float4(under_mirrored * tinted, reflections_found);
    result.left_by = float4(packed_way(normal_scattering), packed_way(under.xyz), packed_way(film.xyz),
                            packed(float2(under.w, film.w)));
    return result;
}
"""
# With its attribute, as Slang reads freed memory where two functions are marked as the entry.
_ENTRY = '[shader("fragment")]\nfloat4 main(VertexToFragment fragment) : SV_Target\n'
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
        r"\g<0>\n\1left_scattered = occlusion * \3.scatters;\n\1left_mirrored_0 = occlusion * \3.mirrors_0;"
        r"\n\1left_mirrored_1 = occlusion * \3.mirrors_1;",
        fragment,
    )
    fragment = _OPACITY.sub(
        r"\g<0>\n\1left_scattered *= surfaceOpacity; left_mirrored_0 *= surfaceOpacity; left_mirrored_1 *= surfaceOpacity;",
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
        f"\n{indent}result.{kind} = {sent.replace('.response', f'.{kind}')};" for kind in ("scatters", "mirrors_0", "mirrors_1")
    )


def _left(lines: "re.Match[str]") -> str:
    """What a closure asking for the light around it leaves of the lamps'."""
    _asked, read, share = lines.groups()
    if read == "irradiance":
        return f"{lines[0]}\n        if (left_scattering) bsdf.scatters = {share};"
    return lines[0] + "".join(
        f"\n        if (left_to_skin == {skin}) bsdf.mirrors_{skin} = left_by_the_closure * {share};" for skin in (0, 1)
    )


_NOTHING_LEFT_SLANG = """
struct Left { float4 scattered : SV_Target0; float4 mirrored : SV_Target1; float4 by : SV_Target2; };
Left main(float4 position : SV_Position) {
    Left left;
    left.scattered = left.mirrored = left.by = float4(0.0, 0.0, 0.0, 0.0);
    return left;
}
"""

class LampsLanding:
    """The kernels adding the lights up, and what the surfaces leave for them."""

    def __init__(self, gpu: Any) -> None:
        def kernel(label: str, formats: "tuple[str, ...]", fragment: str, **arguments: Any) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=list(formats), vertex_source=FULL_SCREEN_TRIANGLE_SLANG, fragment_source=fragment,
                label=f"scene-render-{label}", **arguments,
            )

        of_the_scene = {"push_constant_size": SCENE_RENDER_PUSH_CONSTANT_SIZE}
        self._nothing_left = kernel("nothing-left", LEFT_FORMATS, _NOTHING_LEFT_SLANG)
        self._few_lights = kernel(
            "lights-worth-adding", ("rgba32_float", "rgba32_float", "rgba16_float", "rgba16_float"),
            FEW_LIGHTS_FRAGMENT_SLANG, **of_the_scene,
        )
        self._landing = kernel(
            "lamps-landing", (HDR_COLOR_FORMAT,), LANDING_FRAGMENT_SLANG,
            color_blend={"src_color_factor": "one", "dst_color_factor": "one", "src_alpha_factor": "zero", "dst_alpha_factor": "one"},
            **of_the_scene,
        )
        #: What the surfaces leaving the lights' light draw into beside the light.
        self.left = ProgramTargets({name: (format, DRAWN_AND_READ_USAGE) for name, format in zip(LEFT_BINDINGS, LEFT_FORMATS)})
        # By how many times the picture is halved for its rays.
        self._few: "dict[int, tuple[ProgramTexture, ...]]" = {}

    def names(self) -> "list[str]":
        """The name the program holds each texture under."""
        return [*self.left.names(), *FEW_BINDINGS, *REST_BINDINGS]

    def leaving_nothing(self, extent: Any) -> FramePass:
        """The pass ahead of the surfaces', after which none of them left anything."""
        return FramePass(
            LANDING_PART,
            self._nothing_left,
            {"bindings": {}, "color_targets": [self.left[name] for name in LEFT_BINDINGS], "extent": extent, "vertex_count": 3},
        )

    def passes(self, bindings: "dict[str, Any]", targets: Any, halvings: int, constants: Any) -> "list[FramePass]":
        """The passes adding to the light in `targets` what the lights land on what the opaque surfaces
        drawn there left, of a picture halved `halvings` times for its rays; `bindings` what the
        surfaces and the passes finding the traced shadows read, `constants` the block they read."""
        few = self._few.setdefault(
            halvings,
            tuple(
                ProgramTexture(name, format, tuple(DRAWN_AND_READ_USAGE), halvings, False)
                for names, format in ((FEW_BINDINGS, "rgba32_float"), (REST_BINDINGS, "rgba16_float"))
                for name in names
            ),
        )
        bound = {
            **bindings,
            TRACED_NEARNESS_BINDING: targets[NEARNESS],
            TRACED_NORMALS_BINDING: targets[NORMALS],
            **self.left.held,
            **{texture.name: texture for texture in few},
        }

        def drawing(part: str, kernel: Any, into: "list[Any]", extent: Any, **arguments: Any) -> FramePass:
            # Only what its shader reads, as the kernel refuses the rest.
            read = {name: bound[name] for name in kernel.binding_names}
            return FramePass(
                part,
                kernel,
                {
                    "bindings": read, "color_targets": into, "extent": extent, "vertex_count": 3,
                    "push_constants": constants, **arguments,
                },
            )

        light = [targets[HDR_COLOR]]
        return [
            drawing(FEW_LIGHTS_PART, self._few_lights, list(few), ExtentOf(halvings)),
            drawing(LANDING_PART, self._landing, light, ExtentOf(), keep=light),
        ]
