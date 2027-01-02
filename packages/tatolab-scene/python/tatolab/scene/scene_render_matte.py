# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""How a Scene Render draws a surface whose own shader is still being built, or cannot be: matte,
in its own color and glow, lit by the scene's lights in their shadows.

A project's own shadows are compiled into this kernel first, so an error in their file is named
before any surface's own kernel is built with them.
"""

from __future__ import annotations

from typing import Any

from .materialx_shaders import (
    DOME_READ_SLANG,
    SCENE_LIGHTS_SLANG,
    SceneRenderBindings,
)
from .scene_render_area_lights_reaching import AREA_LIGHTS_REACHING_SLANG, AREA_LIGHTS_TOLD_SLANG
from .scene_render_color_pass_outputs import COLOR_PASS_OUTPUT_FORMATS, laid_over_the_video
from .scene_render_dome_suns import SUNS_SPECULAR_BINDING
from .scene_render_frame_passes import HDR_COLOR_FORMAT
from .scene_render_lights_at_hand import LIGHT_RECORDS_SLANG
from .scene_render_own_shader import OwnShader, OwnShaderPart
from .scene_render_own_shadows import (
    OWN_SHADOW_FUNCTION,
    OWN_SHADOW_SIGNATURE,
    SHADOW_READ_AFTER_THE_OWN_SLANG,
    SHADOW_READ_BEFORE_THE_OWN_SLANG,
    OwnShadowsOfMaterials,
)
from .scene_render_shaders import SCENE_RENDER_OCCLUSION_READ_SLANG, SCENE_RENDER_SHARED_SLANG
from .scene_render_targets import COLOR_BLEND
from .scene_render_traced_shadows_read import reading_no_traced_shadows


def matte_light_slang(bindings: SceneRenderBindings, shadow_read: str) -> str:
    """What a fragment stage bound as `bindings` says, its shadows read by `shadow_read`, declares to
    call `matte_light` by."""
    before, after = _around_the_shadows(bindings)
    return before + shadow_read + after[: after.index(_ENTRY)]


#: How the matte fragment stage's entry point begins.
_ENTRY = "float4 main(VertexToFragment fragment) : SV_Target0 {"


def _around_the_shadows(bindings: SceneRenderBindings) -> "tuple[str, str]":
    """The matte fragment stage bound as `bindings` says, before and after its shadows' Slang."""
    before = f"""{SCENE_RENDER_SHARED_SLANG}
[[vk::binding({bindings.specular_binding}, 0)]] SamplerCube {bindings.specular};
[[vk::binding({bindings.irradiance_binding}, 0)]] SamplerCube {bindings.irradiance};
"""
    after = f"""
{bindings.dome_suns_read}
{bindings.area_lights_read}
{AREA_LIGHTS_REACHING_SLANG}
{bindings.reflections_read}
{SCENE_RENDER_OCCLUSION_READ_SLANG}
{LIGHT_RECORDS_SLANG}
{DOME_READ_SLANG}
struct lightshader {{
    float3 intensity;
    float3 direction;
}};
{SCENE_LIGHTS_SLANG}
// The light reaching the fragment, which it scatters by its color, `base`, beside the light it gives
// off, `glow`: as far as it is `metal`, from the way it mirrors. `lamps_reach` it, or only the light
// from all around and what the scene bounces.
float3 matte_light(VertexToFragment fragment, float metal, bool lamps_reach, out float3 base, out float3 glow) {{
    base = fragment.display_color;
    glow = float3(0.0, 0.0, 0.0);
    if (fragment.material >= 0) {{
        uint record = material_record(fragment.material);
        base = material_input(input_texel(record, 0), fragment.texture_coordinates).rgb;
        glow = material_input(input_texel(record, 4), fragment.texture_coordinates).rgb;
    }}
    base *= fragment.tint;
    float3 position = fragment.world_position;
    float3 surface_normal = normalize(fragment.world_normal);
    float3 toward = towards_the_eye(fragment);
    float3 n = dot(surface_normal, toward) < 0.0 ? -surface_normal : surface_normal;
    float4 bounced = bounced_light_reaching(fragment.clip_position, fragment.camera_depth);
    float sky = ambient_occlusion_reaching(fragment.clip_position, fragment.camera_depth,
                                           dot(base, float3(0.2126, 0.7152, 0.0722)));
    dome_light_reaches(position, surface_normal, fragment.clip_position.xy);
    float3 lit_from = metal > 0.0 ? normalize(lerp(n, reflect(-toward, n), metal)) : n;
    float3 light = max(domes_scattered({bindings.irradiance}, lit_from, min(sky, bounced.a)) + bounced.rgb, 0.0);
    if (!lamps_reach) return light;
    area_lights_reach(position, surface_normal);
    traced_shadows_reach(fragment.clip_position, fragment.camera_depth);
    light += area_lights_reaching(n, toward, -1.0);
    int lights = numActiveLightSources();
    for (int index = 0; index < lights; index++) {{
        lightshader arriving;
        light_reaching(index, position, surface_normal, view.eye, arriving);
        light += arriving.intensity * max(dot(n, arriving.direction), 0.0) / PI * (1.0 - metal);
    }}
    return light;
}}
{_ENTRY}
    take_the_texture_coordinates(fragment, drawn_share());
    discard_what_is_not_drawn(fragment);
    float3 base, glow;
    float3 light = matte_light(fragment, 0.0, true, base, glow);
{AREA_LIGHTS_TOLD_SLANG}
    float opacity = blended_opacity(fragment);
    return float4(min(base * light + glow, {bindings.brightest!r}) * opacity, opacity);
}}
"""
    return before, after


class MatteKernels:
    """The kernels drawing the surfaces that wait for their own: the opaque ones', and the one
    laying see-through ones over what is behind them, built with the node so the first frame draws."""

    def __init__(
        self, gpu: Any, project_directory: str, kernel_arguments: "dict[str, Any]", bindings: SceneRenderBindings
    ) -> None:
        before, after = _around_the_shadows(bindings)
        # A matte surface mirrors nothing, so the domes' prefiltered images are not read here, and a
        # sampler for a binding the kernel does not read is refused.
        never_read = (bindings.specular, SUNS_SPECULAR_BINDING)
        samplers = {name: sampler for name, sampler in kernel_arguments["samplers"].items() if name not in never_read}
        kernel_arguments = {"color_attachment_formats": [HDR_COLOR_FORMAT], **kernel_arguments, "samplers": samplers}
        fragment = before + bindings.shadow_read + after
        self._opaque = gpu.create_graphics_kernel(
            fragment_source=fragment, label="scene-render-matte", **kernel_arguments
        )
        self._see_through = gpu.create_graphics_kernel(
            fragment_source=laid_over_the_video(reading_no_traced_shadows(fragment)),
            label="scene-render-matte see-through",
            color_blend=COLOR_BLEND,
            **{**kernel_arguments, "color_attachment_formats": COLOR_PASS_OUTPUT_FORMATS},
        )
        #: The shader the project names to read the shadows with.
        self.own_shader = OwnShader(
            OwnShaderPart(
                "shadows",
                OWN_SHADOW_FUNCTION,
                OWN_SHADOW_SIGNATURE,
                before + SHADOW_READ_BEFORE_THE_OWN_SLANG,
                SHADOW_READ_AFTER_THE_OWN_SLANG + after,
                kernel_arguments,
                frozenset(self._opaque.binding_names),
            ),
            project_directory,
        )

    def take_up(self, gpu: Any, shader_name: str, surfaces: OwnShadowsOfMaterials) -> None:
        """Follow the project's shader file `shader_name` names, none where it is empty, for this
        frame's shadows, and have `surfaces` follow the same text once it is built here."""
        self.own_shader.take_up(gpu, shader_name)
        text = self.own_shader.drawn_text
        surfaces.follow(
            None
            if self.own_shader.kernel is None or text is None
            else SHADOW_READ_BEFORE_THE_OWN_SLANG + text + SHADOW_READ_AFTER_THE_OWN_SLANG
        )

    def drawing(self, see_through: bool) -> Any:
        """The kernel this frame draws opaque surfaces with, or `see_through` ones."""
        return self._see_through if see_through else self.own_shader.kernel or self._opaque
