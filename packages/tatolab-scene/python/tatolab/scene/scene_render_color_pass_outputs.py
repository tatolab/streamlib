# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What Scene Render's color pass writes to each of its three targets, and the Slang that writes
it: the light, the share of it that is a camera card's video, and that video's own light, so the
passes after it keep the set's light apart from the video."""

from __future__ import annotations

from .scene_render_frame_passes import HDR_BRIGHTEST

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
