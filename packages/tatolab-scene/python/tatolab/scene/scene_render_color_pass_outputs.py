# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What Scene Render's color pass writes to each of its three targets, and the Slang that writes
it: the light, the share of it that is a camera card's video, and that video's own light, so the
passes after it keep the set's light apart from the video. Beside the video's share, in green, goes how
much of an opaque surface's light it mirrors, which says how far away what the pixel shows is."""

from __future__ import annotations

import re

from .scene_render_frame_passes import (
    HDR_BRIGHTEST,
    HDR_COLOR_FORMAT,
    SHOWN_AS_IT_ARRIVES_FORMAT,
    VIDEO_LIGHT_FORMAT,
)

#: The formats of the targets `COLOR_PASS_OUTPUTS_SLANG` writes.
COLOR_PASS_OUTPUT_FORMATS = [HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT, VIDEO_LIGHT_FORMAT]
#: The formats of the targets a surface's stage writes `beside_its_mirrored_share`.
OPAQUE_SURFACE_OUTPUT_FORMATS = [HDR_COLOR_FORMAT, SHOWN_AS_IT_ARRIVES_FORMAT]

#: The color pass's outputs and the functions its fragment stage returns them through.
COLOR_PASS_OUTPUTS_SLANG = f"""
// What the color pass draws, each premultiplied by the coverage the blend lays it over by, which
// hides that share of what is behind: the light reaching the eye, linear and unscaled by exposure;
// how much of it is video shown as it arrives, in red; and that video's own light, which the
// passes after it take out of the light to keep the set's light apart from it.
struct Drawn {{
    float4 light : SV_Target0;
    float4 shown_as_it_arrives : SV_Target1;
    float4 video : SV_Target2;
}};

// `light` already scaled by what of it shows, which may be more than `coverage`: clear glass
// covers nothing and still reflects.
Drawn drawn_over(float3 light, float coverage) {{
    Drawn result;
    result.light = float4(min(light, {HDR_BRIGHTEST!r}), coverage);
    result.shown_as_it_arrives = float4(0.0, 0.0, 0.0, coverage);
    result.video = float4(0.0, 0.0, 0.0, coverage);
    return result;
}}

// `light` faded with the share of the pixel it covers.
Drawn drawn(float3 light, float coverage) {{
    return drawn_over(min(light, {HDR_BRIGHTEST!r}) * coverage, coverage);
}}

// A camera card's or background's `video`, as light, faded with the share of the pixel it covers
// and shown as it arrives.
Drawn drawn_as_it_arrives(float3 video, float coverage) {{
    float3 light = min(video, {HDR_BRIGHTEST!r}) * coverage;
    Drawn result;
    result.light = float4(light, coverage);
    result.shown_as_it_arrives = float4(coverage, 0.0, 0.0, coverage);
    result.video = float4(light, coverage);
    return result;
}}
"""

#: The entry point with the attribute naming its stage: a function another entry point calls must not
#: keep it, or Slang takes it for a second entry point and reads a layout its inputs do not have.
_ENTRY_POINT_DRAWING_LIGHT = re.compile(
    r"(?:\[shader\(\"fragment\"\)\]\s*)?float4 main\(VertexToFragment fragment\) : SV_Target0?\b"
)


def _called_by_another(source: str) -> str:
    """`source`, a fragment stage returning the light it draws, as a function `light_drawn`."""
    light_only, entries = _ENTRY_POINT_DRAWING_LIGHT.subn("float4 light_drawn(VertexToFragment fragment)", source)
    if entries != 1:
        raise ValueError("the fragment stage has no one entry point returning the light it draws")
    return light_only


def beside_its_mirrored_share(source: str) -> str:
    """`source`, a fragment stage returning the light of an opaque surface and leaving the share of it
    that is mirrored in `mirrored_share`, writing both: none of it is video."""
    return f"""{_called_by_another(source)}
struct DrawnOpaque {{
    float4 light : SV_Target0;
    float4 shown_as_it_arrives : SV_Target1;
}};
DrawnOpaque main(VertexToFragment fragment) {{
    DrawnOpaque result;
    result.light = light_drawn(fragment);
    result.shown_as_it_arrives = float4(0.0, mirrored_share, 0.0, 1.0);
    return result;
}}
"""


def laid_over_the_video(source: str) -> str:
    """`source`, a fragment stage returning the light of a see-through surface, premultiplied by its
    coverage in alpha, laid over the camera cards behind it as over the set: it hides as much of
    their video as of the light."""
    return f"""{_called_by_another(source)}
{COLOR_PASS_OUTPUTS_SLANG}
Drawn main(VertexToFragment fragment) {{
    float4 seen = light_drawn(fragment);
    return drawn_over(seen.rgb, seen.a);
}}
"""
