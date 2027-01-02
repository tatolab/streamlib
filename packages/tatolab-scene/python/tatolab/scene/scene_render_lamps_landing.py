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

from .scene_render_area_lights_reaching import AREA_LIGHTS_TOLD_SLANG
from .scene_render_frame_passes import (
    DRAWN_AND_READ_USAGE,
    HDR_COLOR,
    HDR_COLOR_FORMAT,
    NEARNESS,
    NORMALS,
    SHOWN_AS_IT_ARRIVES,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    FramePass,
    ProgramTargets,
)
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
from .scene_render_shadows import SHADOW_ATLAS_BINDING, SHADOW_ATLAS_SAMPLER
from .scene_render_traced_shadow_shaders import TRACED_NEARNESS_BINDING, TRACED_NORMALS_BINDING

#: What the surfaces leave, by what each is read as: what they scatter, with what a film mirrors in
#: alpha; what lies under it mirrors, with how much of the rest of its light it mirrors, and the surface's
#: depth; and the normals they do it by, with both
#: roughnesses and the share the scene's reflections found.
LEFT_FORMATS = ("rgba16_float", "rgba32_float", "rgba32_float")
#: What the passes are timed as: finding the few lights that matter, and adding them up.
FEW_LIGHTS_PART = "lights worth adding"
LANDING_PART = "lamps landing"

# What a material's closures hand on, with what they say beside where it tells how much it mirrors.
_BSDF = re.compile(r"struct BSDF \{ float3 response; float3 throughput;((?: float3 \w+;)*) \};\n")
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
    SAID_BESIDE
    __init(float3 of_response, float3 of_throughputGIVEN_BESIDE) {
        response = of_response;
        throughput = of_throughput;
        TAKEN_BESIDE
        scatters = mirrors_0 = mirrors_1 = float3(0.0, 0.0, 0.0);
    }
};

// What is left for the lamps: the normal the surface scatters by, and that and the roughness of each
// skin it mirrors off. None of their light is added here in any case, as a loop over them costs each
// pixel though it runs at none: a closure scattering by another normal leaves its share to the first's,
// and one mirroring off a third skin to the second's.
static bool scatters_by_a_normal;
static float3 normal_scattering;
static bool skin_0_mirrors;
static bool skin_1_mirrors;
static float4 skin_0;
static float4 skin_1;
// What the last closure asking for the lamps' light left: off which skin, and the share of it beside
// what it says itself.
static int left_to_skin;
static float3 left_by_the_closure;
static float3 left_scattered;
static float3 left_mirrored_0;
static float3 left_mirrored_1;

float3 lamps_scattered(float3 n) {
    if (!scatters_by_a_normal) normal_scattering = n;
    scatters_by_a_normal = true;
    return float3(0.0, 0.0, 0.0);
}

float3 lamps_mirrored(float3 n, float roughness, float3 reflects) {
    float4 skin = float4(n, roughness);
    left_by_the_closure = reflects;
    if (!skin_0_mirrors || all(abs(skin - skin_0) < 1e-3)) {
        skin_0_mirrors = true;
        skin_0 = skin;
        left_to_skin = 0;
    } else {
        if (!skin_1_mirrors) skin_1 = skin;
        skin_1_mirrors = true;
        left_to_skin = 1;
    }
    return float3(0.0, 0.0, 0.0);
}

void nothing_is_left_yet() {
    scatters_by_a_normal = skin_0_mirrors = skin_1_mirrors = false;
    normal_scattering = float3(0.0, 0.0, 1.0);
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
    result.left_mirrored = float4(packed_beside(under_mirrored * tinted, HOW_MUCH_IT_MIRRORS), fragment.camera_depth);
    result.left_by = float4(packed_way(normal_scattering), packed_way(under.xyz), packed_way(film.xyz),
                            packed_three(float3(under.w, film.w, reflections_found)));
    return result;
}
"""
# With its attribute, as Slang reads freed memory where two functions are marked as the entry.
_ENTRY = '[shader("fragment")]\nfloat4 main(VertexToFragment fragment) : SV_Target\n'
_SCATTERED_READ = "area_lights_reaching(N, N, -1.0);"
_MIRRORED_READ = "area_lights_reaching(N, V, sqrt(avgAlpha)) * FG;"
_RESULT = re.compile(r"^(\s*)result\.response = (.*);$", re.M)
_CLOSURE = re.compile(r"(float3 Li = mx_environment_(irradiance|radiance)\(.*\);\n\s*)bsdf\.response = Li \* (.*);")
# A closure lit from behind the surface, which a material's every shader holds, for none of its light
# unless it is thin.
_LIT_FROM_BEHIND = re.compile(r"(void mx_translucent_bsdf<.*?)mx_environment_irradiance\(N\)", re.S)
_IS_THICK = re.compile(r"thin_walled_built_in = false;")
# A closure mirroring for the sky, by how many of what it is given come before whether it sends light
# back where it came from.
_MIRRORING = re.compile(r"mx_(dielectric|generalized_schlick)_bsdf<CLOSURE_TYPE_INDIRECT>\((.*)\);")
_GIVEN_BEFORE_SENDING_BACK = {"dielectric": 5, "generalized_schlick": 7}
_ADDED = re.compile(r"^(\s*)(\w+)\.color \+= occlusion \* (\w+)\.response;$", re.M)
_OPACITY = re.compile(r"^(\s*)\w+\.color \*= surfaceOpacity;$", re.M)


def leaves_its_lamps(fragment: str) -> bool:
    """Whether the `fragment` of an opaque surface can leave the lamps' light to the pass: one lit by
    them as MaterialX lights every closure, each from its front and as the eye sees it, that does
    not shadow itself."""
    return (
        len(_BSDF.findall(fragment)) == fragment.count(_ENTRY) == fragment.count(_SCATTERED_READ) == fragment.count(_MIRRORED_READ) == 1
        and "SHADOWS_ITSELF = true" not in fragment
        and len(_ADDED.findall(fragment)) == 1
        and ("mx_translucent_bsdf<CLOSURE_TYPE_INDIRECT>" not in fragment or _IS_THICK.search(fragment) is not None)
        and not any(_sends_back(closure) for closure in _MIRRORING.finditer(fragment))
        and len(re.findall(r"Li = mx_environment_\w+\(", fragment)) == len(_CLOSURE.findall(fragment))
    )


def _sends_back(closure: "re.Match[str]") -> bool:
    """Whether the `closure` may send light back where it came from, which the pass does not add up."""
    kind, given = closure.groups()
    while (flat := re.sub(r"\([^()]*\)", "", given)) != given:
        given = flat
    return given.split(",")[_GIVEN_BEFORE_SENDING_BACK[kind]].strip() != "false"


def leaving_its_lamps(fragment: str, tint: "str | None") -> str:
    """`fragment`, which `leaves_its_lamps`, leaving their light to the pass; `tint`, Slang of the
    fragment, colors what it draws where it is given."""
    # The passes adding the lights up tell how many they worked out.
    fragment = _BSDF.sub(_leaving, fragment).replace(AREA_LIGHTS_TOLD_SLANG, "")
    fragment = fragment.replace(_SCATTERED_READ, "lamps_scattered(N);")
    fragment = fragment.replace(_MIRRORED_READ, "lamps_mirrored(N, sqrt(avgAlpha), FG);")
    fragment = _RESULT.sub(_carried_on, fragment)
    fragment = _CLOSURE.sub(_left, fragment)
    fragment = _LIT_FROM_BEHIND.sub(r"\1float3(0.0, 0.0, 0.0)", fragment)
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
    fragment = fragment.replace(reached, reached + "    nothing_is_left_yet();\n", 1)
    fragment = fragment.replace(_ENTRY, "float4 light_drawn(VertexToFragment fragment)\n")
    # The pass landing the lamps' light finds how much of it all is mirrored.
    mirrored = "float3(0.0, 0.0, 0.0)"
    if "mirrored_share = " in fragment:
        mirrored = "float3(step_of_brightness(brightness_of(result.light.rgb)), mirrored_of_its_light, mirrored_were_it_even)"
    return fragment + _OUTPUTS_SLANG.replace("THE_TINT", tint or "float3(1.0, 1.0, 1.0)").replace("HOW_MUCH_IT_MIRRORS", mirrored)


def _leaving(closure: "re.Match[str]") -> str:
    """What the closures hand on, with what they leave beside it."""
    beside = re.findall(r"float3 (\w+);", closure[1])
    return (
        _LEAVING_SLANG.replace("SAID_BESIDE", closure[1].strip())
        .replace("GIVEN_BESIDE", "".join(f", float3 of_{name}" for name in beside))
        .replace("TAKEN_BESIDE", " ".join(f"{name} = of_{name};" for name in beside))
    )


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
        return f"{lines[0]}\n        bsdf.scatters = {share};"
    return lines[0] + "".join(
        f"\n        if (left_to_skin == {skin}) bsdf.mirrors_{skin} = left_by_the_closure * {share};" for skin in (0, 1)
    ) + "\n        left_to_skin = -1;"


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
            "lamps-landing", (HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT), LANDING_FRAGMENT_SLANG,
            color_blend={"src_color_factor": "one", "dst_color_factor": "one", "src_alpha_factor": "zero", "dst_alpha_factor": "one"},
            samplers={SHADOW_ATLAS_BINDING: SHADOW_ATLAS_SAMPLER}, **of_the_scene,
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

    def passes(self, bindings: "dict[str, Any]", targets: Any, halvings: int, constants: Any, rates: Any) -> "list[FramePass]":
        """The passes adding to the light in `targets` what the lights land on what the opaque surfaces
        drawn there left, of a picture halved `halvings` times for its rays; `bindings` what the
        surfaces and the passes finding the traced shadows read, `constants` the block they read, `rates`
        how many pixels of each part of the picture are lit at once, as the surfaces were, or `None` for one."""
        few = self._few.setdefault(
            halvings,
            tuple(
                ProgramTexture(name, format, tuple(DRAWN_AND_READ_USAGE), halvings + 1, False)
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

        # Both added to: a surface leaving its lamps' light draws none of the share it mirrors itself.
        light = [targets[HDR_COLOR], targets[SHOWN_AS_IT_ARRIVES]]
        return [
            drawing(FEW_LIGHTS_PART, self._few_lights, list(few), ExtentOf(halvings + 1)),
            drawing(LANDING_PART, self._landing, light, ExtentOf(), keep=light, **({} if rates is None else {"shading_rates": rates})),
        ]
