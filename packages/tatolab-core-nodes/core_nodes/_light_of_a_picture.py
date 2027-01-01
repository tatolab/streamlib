# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The light of a picture, for a node that works on light whatever it is given: a 16-bit float
picture holds it, and an 8-bit one is sRGB."""

from __future__ import annotations

__all__ = ["BRIGHTEST_LIGHT", "LIGHT_FORMAT", "LIGHT_OF_A_PICTURE_SLANG", "PICTURE_FORMATS", "SRGB_FORMAT"]

#: The format of a picture that holds light, and of one in sRGB.
LIGHT_FORMAT, SRGB_FORMAT = "rgba16_float", "rgba8_unorm"
PICTURE_FORMATS = (LIGHT_FORMAT, SRGB_FORMAT)
#: The brightest a 16-bit float holds, short of its largest: brighter light is drawn as this.
BRIGHTEST_LIGHT = 60000.0

LIGHT_OF_A_PICTURE_SLANG = """
float3 srgb_to_linear(float3 c) {
    return lerp(c / 12.92, pow((c + 0.055) / 1.055, 2.4), step(0.04045, c));
}

float3 linear_to_srgb(float3 c) {
    c = saturate(c);
    return lerp(c * 12.92, 1.055 * pow(c, 1.0 / 2.4) - 0.055, step(0.0031308, c));
}

// The light of a pixel read from the picture, premultiplied by its alpha as the pixel is.
float3 light_of(float4 pixel, bool picture_is_srgb) {
    if (!picture_is_srgb) return pixel.rgb;
    return pixel.a > 0.0 ? srgb_to_linear(saturate(pixel.rgb / pixel.a)) * pixel.a : float3(0.0, 0.0, 0.0);
}
"""
