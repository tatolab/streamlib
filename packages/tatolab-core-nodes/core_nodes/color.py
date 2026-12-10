# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Picture nodes that change colour, pixel for pixel, on the GPU."""

from __future__ import annotations

from tatolab.stream import Color, Texture, node


@node.meta(
    category="Color",
    description="Flip every colour to its opposite, like a film negative. Amount fades the effect in.",
)
@node.shader(
    """
float4 Invert(ImageInput image, float amount)
{
    return float4(lerp(image.pixel.rgb, 1.0 - image.pixel.rgb, saturate(amount)), image.pixel.a);
}
""",
)
def Invert(image: Texture, amount: float = 1.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Color",
    description="Turn a picture black and white. Amount fades between colour and grey.",
)
@node.shader(
    """
float4 Monochrome(ImageInput image, float amount)
{
    float luma = dot(image.pixel.rgb, float3(0.2126, 0.7152, 0.0722));
    return float4(lerp(image.pixel.rgb, float3(luma, luma, luma), saturate(amount)), image.pixel.a);
}
""",
)
def Monochrome(image: Texture, amount: float = 1.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Color",
    description="Pure black below a brightness, pure white above it. Softness blurs the cut.",
)
@node.shader(
    """
float4 Threshold(ImageInput image, float threshold, float softness)
{
    float luma = dot(image.pixel.rgb, float3(0.2126, 0.7152, 0.0722));
    float half_softness = max(softness, 0.0001) * 0.5;
    float level = smoothstep(threshold - half_softness, threshold + half_softness, luma);
    return float4(level, level, level, image.pixel.a);
}
""",
)
def Threshold(  # noqa: N802
    image: Texture, threshold: float = 0.5, softness: float = 0.02
) -> Texture: ...


@node.meta(
    category="Color",
    description="Recolour a picture with two colours: one for the shadows, one for the highlights.",
)
@node.shader(
    """
float4 Duotone(ImageInput image, float4 dark, float4 light)
{
    float luma = dot(image.pixel.rgb, float3(0.2126, 0.7152, 0.0722));
    float4 color = lerp(dark, light, luma);
    return float4(color.rgb, image.pixel.a * saturate(color.a));
}
""",
)
def Duotone(  # noqa: N802
    image: Texture,
    dark: Color = Color(0.05, 0.0, 0.3, 1.0),
    light: Color = Color(1.0, 0.8, 0.4, 1.0),
) -> Texture: ...


@node.meta(
    category="Color",
    description="Reduce a picture to a few flat colour steps per channel, for a screen-print look.",
)
@node.shader(
    """
float4 Posterize(ImageInput image, float levels)
{
    float steps = max(floor(levels + 0.5), 2.0) - 1.0;
    return float4(floor(image.pixel.rgb * steps + 0.5) / steps, image.pixel.a);
}
""",
)
def Posterize(image: Texture, levels: float = 4.0) -> Texture: ...  # noqa: N802


#: Each node this module once declared and retired, with what does its work now: the colour
#: system is OpenColorIO's, through Colour Grade and Colour transform.
RETIRED_NODES = {
    "Level": (
        "use Colour Grade: its `exposure` or `gain` brighten, and its `contrast` and `gamma` "
        "shape the tones; for a flat colour, use Solid colour, and for opacity, a Composite node"
    ),
    "HsvAdjust": (
        "use Colour Grade: its `saturation` scales saturation, and its `gain` scales brightness "
        "as HSV adjust's `value` did; its `temperature` and `tint` move colour, and a hue shift "
        "has no replacement"
    ),
    "Tint": (
        "use Colour Grade's `temperature` and `tint` to warm, cool or tint a picture, or Duotone "
        "to recolour it with two colours"
    ),
    "Lookup": (
        "use Colour Grade's `look`, a look-up table file such as a .cube, or Duotone to recolour "
        "a picture by its brightness"
    ),
}


def __getattr__(name: str) -> object:
    """Refuse a retired node by name, saying what replaced it, as a project saved with it names
    it."""
    if name in RETIRED_NODES:
        raise AttributeError(f"core_nodes.color:{name} was retired: {RETIRED_NODES[name]}")
    raise AttributeError(f"module {__name__!r} has no attribute {name!r}")
