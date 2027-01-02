# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light that soaks into a MaterialX material, such as skin or wax, kept apart in its shader from
the light the material mirrors or scatters at its surface.

MaterialX's `subsurface_bsdf` shades each point as though the light left where it landed. In a shader
that soaks, it answers with the light landing there, before the material colors it, beside the other
closures' light rather than in it, for `scene_render_soaked_light` to spread over the surface. Every
closure laid over or mixed with it dims it as it dims the rest.
"""

from __future__ import annotations

import re
from collections.abc import Iterable, Sequence
from dataclasses import replace
from typing import Any

from .materialx_shaders import GeneratedMaterialShader, MaterialXShaderNotGenerated

#: What a soaking shader leaves for its entry point: the light landing on what it soaks into, the color
#: it comes back in, how far each color of it travels in the material, its `radius`, and the share of
#: the light landing on the material that soaks in, past what is laid over it, mixed with it and cut out.
SOAKED_LIGHT, SOAKED_COLOR, SOAKED_RADIUS, SOAKED_SHARE = "soaked_light", "soaked_color", "soaked_radius", "soaked_share"

#: The input saying how much of each of MaterialX's surfaces is what light soaks into.
_SHARE_THAT_SOAKS = {
    "open_pbr_surface": "subsurface_weight",
    "standard_surface": "subsurface",
    "disney_principled": "subsurface",
}

_SUBSURFACE_CALLED = re.compile(r"\bmx_subsurface_bsdf<CLOSURE_TYPE_REFLECTION>\(")
_BSDF_STRUCT = "struct BSDF { float3 response; float3 throughput; };"
_NO_BSDF = "BSDF(float3(0.0),float3(1.0))"
#: Where a closure made of others adds up their light.
_LIGHT_OF_OTHERS = re.compile(r"^( *)result\.response = (.*);$", re.M)
#: Where the surface adds up what its closures send of a light, and of its surroundings.
_LIGHT_ADDED = re.compile(r"^( *)\w+\.color \+= (\S+ \* \w+)\.response;$", re.M)
_OPACITY_APPLIED = re.compile(r"^( *)\w+\.color \*= surfaceOpacity;$", re.M)
#: How `mx_subsurface_bsdf` answers for a light, and for what surrounds the surface.
_OF_A_LIGHT = re.compile(
    r"float3 sss = mx_subsurface_scattering_approx\(N, L, P, color, radius\);\n"
    r"(.*?)\n( *)bsdf\.response = sss \* visibleOcclusion \* weight;",
    re.S,
)
_OF_THE_SURROUNDINGS = re.compile(
    r"(// For now, we render indirect subsurface as simple indirect diffuse\.\n"
    r" *float3 Li = mx_environment_irradiance\(N\);\n *)bsdf\.response = Li \* color \* weight;"
)


def soaks(material: Any, pixel_source: str, given_to_soak: bool = False) -> bool:
    """Whether light soaks into `material`, a material node of a MaterialX document whose shader
    `pixel_source` is: whether it says any of it does, or is `given_to_soak`, and soaks in one way alone."""
    # Light of two soaking closures spreads by each one's color and radius, and a pixel holds one of each.
    if len(_SUBSURFACE_CALLED.findall(pixel_source)) != 1:
        return False
    surfaces = []
    for edge in material.traverseGraph():
        node = edge.getUpstreamElement()
        if node is None:
            continue
        category = node.getCategory()
        if category == "subsurface_bsdf":
            return True
        if category in _SHARE_THAT_SOAKS:
            surfaces.append(node)
    return given_to_soak or not surfaces or any(map(_some_of_it_soaks, surfaces))


def _some_of_it_soaks(surface: Any) -> bool:
    share = surface.getInput(_SHARE_THAT_SOAKS[surface.getCategory()])
    if share is None:
        return False
    if share.getConnectedOutput() is not None or share.getConnectedNode() is not None or share.getInterfaceName():
        return True
    return share.getValue() is not None and share.getValue() > 0.0


def are_given_to_soak(given: "Iterable[tuple[str, Sequence[float]]]") -> bool:
    """Whether the values `given` in place of a document's, each input's by its path, have light soak
    into its material."""
    shares = set(_SHARE_THAT_SOAKS.values())
    return any(re.split("[:/]", name)[-1] in shares and any(number > 0.0 for number in numbers) for name, numbers in given)


def with_the_soaked_light_apart(shader: GeneratedMaterialShader) -> GeneratedMaterialShader:
    """`shader` leaving the light that soaks into its material in `SOAKED_LIGHT`, out of the light it
    returns. Raises `MaterialXShaderNotGenerated` where the generator wrote its closures otherwise than
    this expects."""

    def once(found: "tuple[str, int]", expected: str) -> str:
        source, count = found
        if count != 1:
            raise MaterialXShaderNotGenerated(f"the light soaking into the surface is read otherwise than expected: no {expected}")
        return source

    source = shader.pixel_source
    statics = "".join(f"static float3 {name} = float3(0.0);\n" for name in (SOAKED_LIGHT, SOAKED_COLOR, SOAKED_RADIUS, SOAKED_SHARE))
    source = once(
        (
            source.replace(_BSDF_STRUCT, f"struct BSDF {{ float3 response; float3 throughput; float3 soaked; float3 soaks; }};\n{statics}"),
            source.count(_BSDF_STRUCT),
        ),
        "`struct BSDF`",
    )
    source = source.replace(_NO_BSDF, "BSDF(float3(0.0),float3(1.0),float3(0.0),float3(0.0))")
    source = _LIGHT_OF_OTHERS.sub(
        lambda made: "\n".join(
            [made[0], *(f"{made[1]}result.{each} = {made[2].replace('.response', f'.{each}')};" for each in ("soaked", "soaks"))]
        ),
        source,
    )
    source = once(
        _OF_A_LIGHT.subn(
            rf"{SOAKED_COLOR} = color;\n\2{SOAKED_RADIUS} = radius;\n"
            r"\2bsdf.soaked = float3(clamp(dot(N, L), 0.0, 1.0) * M_PI_INV * occlusion * weight);\n"
            r"\2bsdf.soaks = float3(weight);",
            source,
        ),
        "light soaking in from a light",
    )
    source = once(
        _OF_THE_SURROUNDINGS.subn(
            rf"\1{SOAKED_COLOR} = color;\n        {SOAKED_RADIUS} = radius;\n        bsdf.soaked = Li * weight;\n        bsdf.soaks = float3(weight);",
            source,
        ),
        "light soaking in from the surroundings",
    )
    source, added = _LIGHT_ADDED.subn(
        lambda made: f"{made[0]}\n{made[1]}{SOAKED_LIGHT} += {made[2]}.soaked;\n"
        # The same for each light, and for what surrounds the surface.
        f"{made[1]}{SOAKED_SHARE} = max({SOAKED_SHARE}, {made[2].split(' * ')[-1]}.soaks);",
        source,
    )
    if not added:
        raise MaterialXShaderNotGenerated("the light soaking into the surface is added up otherwise than expected")
    source = _OPACITY_APPLIED.sub(rf"\g<0>\n\1{SOAKED_LIGHT} *= surfaceOpacity;\n\1{SOAKED_SHARE} *= surfaceOpacity;", source)
    return replace(shader, pixel_source=source, soaks=True)
