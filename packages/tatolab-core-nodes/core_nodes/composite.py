# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Picture nodes that combine two pictures into one.

The blends that light a up (Add, Screen and Difference) work on a's colour as it shows over
black, so where a is see-through they lay b's light on nothing rather than on a's hidden colour,
and the result turns as opaque as the light they lay there: a glow added over transparent black
shows around each dot, not only on it. Multiply only darkens what a shows, so it keeps a's
alpha.
"""

from __future__ import annotations

from tatolab.stream import Texture, node


@node.meta(
    category="Composite",
    description="Crossfade between two pictures: all of a at 0, all of b at 1.",
)
@node.shader(
    """
float4 Mix(ImageInput a, ImageInput b, float amount)
{
    return lerp(a.pixel, b.sample(a.uv), saturate(amount));
}
""",
)
def Mix(a: Texture, b: Texture, amount: float = 0.5) -> Texture: ...  # noqa: N802


@node.meta(
    category="Composite",
    description="Lay a foreground over a background, showing the background wherever the foreground is see-through.",
)
@node.shader(
    """
float4 Over(ImageInput background, ImageInput foreground, float opacity)
{
    float4 top = foreground.sample(background.uv);
    float cover = top.a * saturate(opacity);
    float background_shown = background.pixel.a * (1.0 - cover);
    float alpha = cover + background_shown;
    float3 colour = top.rgb * cover + background.pixel.rgb * background_shown;
    return float4(alpha > 0.0 ? colour / alpha : float3(0.0, 0.0, 0.0), alpha);
}
""",
)
def Over(  # noqa: N802
    background: Texture, foreground: Texture, opacity: float = 1.0
) -> Texture: ...


@node.meta(
    category="Composite",
    description="Add b's light onto a. Black adds nothing, so it suits glows, sparks and projections.",
)
@node.shader(
    """
float4 BlendAdd(ImageInput a, ImageInput b, float amount)
{
    float4 top = b.sample(a.uv);
    float3 shown = a.pixel.rgb * a.pixel.a;
    float3 lit = shown + top.rgb * top.a * amount;
    // A negative amount takes light away, which leaves a no more see-through than it was.
    float laid = amount > 0.0 ? max(max(max(lit.r - shown.r, lit.g - shown.g), lit.b - shown.b), 0.0) : 0.0;
    float alpha = saturate(a.pixel.a + (1.0 - a.pixel.a) * laid);
    return float4(alpha > 0.0 ? saturate(lit / alpha) : float3(0.0, 0.0, 0.0), alpha);
}
""",
)
def BlendAdd(a: Texture, b: Texture, amount: float = 1.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Composite",
    description="Darken a by b. White changes nothing, so it suits shadows and textures.",
)
@node.shader(
    """
float4 BlendMultiply(ImageInput a, ImageInput b, float amount)
{
    float4 top = b.sample(a.uv);
    return float4(lerp(a.pixel.rgb, a.pixel.rgb * top.rgb, saturate(amount) * top.a), a.pixel.a);
}
""",
)
def BlendMultiply(a: Texture, b: Texture, amount: float = 1.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Composite",
    description="Lighten a by b, more gently than Blend Add and never past white.",
)
@node.shader(
    """
float4 BlendScreen(ImageInput a, ImageInput b, float amount)
{
    float4 top = b.sample(a.uv);
    float3 shown = a.pixel.rgb * a.pixel.a;
    float3 lit = lerp(shown, 1.0 - (1.0 - shown) * (1.0 - top.rgb), saturate(amount) * top.a);
    float laid = max(max(lit.r - shown.r, lit.g - shown.g), lit.b - shown.b);
    float alpha = saturate(a.pixel.a + (1.0 - a.pixel.a) * laid);
    return float4(alpha > 0.0 ? saturate(lit / alpha) : float3(0.0, 0.0, 0.0), alpha);
}
""",
)
def BlendScreen(a: Texture, b: Texture, amount: float = 1.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Composite",
    description="Show where two pictures differ: black where they match, bright where they do not.",
)
@node.shader(
    """
float4 BlendDifference(ImageInput a, ImageInput b, float amount)
{
    float4 top = b.sample(a.uv);
    float3 shown = a.pixel.rgb * a.pixel.a;
    float3 lit = lerp(shown, abs(shown - top.rgb), saturate(amount) * top.a);
    float3 change = abs(lit - shown);
    float laid = max(max(change.r, change.g), change.b);
    float alpha = saturate(a.pixel.a + (1.0 - a.pixel.a) * laid);
    return float4(alpha > 0.0 ? saturate(lit / alpha) : float3(0.0, 0.0, 0.0), alpha);
}
""",
)
def BlendDifference(a: Texture, b: Texture, amount: float = 1.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Composite",
    description="Cut a picture to a shape: it stays where the mask is white and turns see-through where the mask is black.",
)
@node.shader(
    """
float4 Mask(ImageInput image, ImageInput mask, float invert)
{
    float4 shape = mask.sample(image.uv);
    float keep = dot(shape.rgb, float3(0.2126, 0.7152, 0.0722)) * shape.a;
    keep = invert > 0.5 ? 1.0 - keep : keep;
    return float4(image.pixel.rgb, image.pixel.a * keep);
}
""",
)
def Mask(image: Texture, mask: Texture, invert: float = 0.0) -> Texture: ...  # noqa: N802


@node.meta(
    category="Composite",
    description="Slide from picture a to picture b along a moving edge. Angle is in turns; softness feathers the edge.",
)
@node.shader(
    """
float4 Wipe(ImageInput a, ImageInput b, float amount, float angle, float softness)
{
    float2 direction = float2(cos(angle * 6.2831853), sin(angle * 6.2831853));
    float along = dot(a.uv - 0.5, direction) / (abs(direction.x) + abs(direction.y)) + 0.5;
    float edge = max(softness, 0.0001);
    float reveal = smoothstep(along - edge, along, saturate(amount) * (1.0 + edge) - edge);
    return lerp(a.pixel, b.sample(a.uv), reveal);
}
""",
)
def Wipe(  # noqa: N802
    a: Texture,
    b: Texture,
    amount: float = 0.5,
    angle: float = 0.0,
    softness: float = 0.02,
) -> Texture: ...
