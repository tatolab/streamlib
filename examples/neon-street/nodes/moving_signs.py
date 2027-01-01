# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What the street's moving signs show, each a Slang shader drawn at the size of the picture wired into
`size_from` or `words` and wired into the glow of a sign's material, so it lights the street as it moves.

Each plays by the time of the frame wired into `size_from`: a `SolidColor` sends one every tick.
"""

from __future__ import annotations

from tatolab.sdk import Color, Texture, node


@node.meta(
    category="Neon street",
    description="A strip of lit dots with words running along it. Words is a wide picture of them, which repeats; share is how much of its width shows at once.",
)
@node.shader(
    """
float4 RunningWords(ImageInput size_from, ImageInput words, float speed, float share, float dots_high)
{
    float aspect = 10.0;
    float2 dots = float2(dots_high * aspect, dots_high);
    float2 dot_at = floor(size_from.uv * dots);
    float2 within = frac(size_from.uv * dots) - 0.5;
    float along = floor(size_from.time * speed * dots_high) / dots_high;
    float2 at = (dot_at + 0.5) / dots;
    float3 lit = words.sample(float2(frac(at.x * share + along * share / aspect), at.y)).rgb;
    float round_dot = smoothstep(0.5, 0.36, length(within));
    return float4(lit * (0.12 + 0.88 * round_dot) + 0.004 * round_dot, 1.0);
}
""",
)
def RunningWords(
    size_from: Texture, words: Texture, speed: float = 1.4, share: float = 0.25, dots_high: float = 20.0
) -> Texture: ...


@node.meta(
    category="Neon street",
    description="A tall tower of advertisements, five times as high as wide: the picture zooming slowly over drifting bands of light, broken up now and then, seen as rows of lamps.",
)
@node.shader(
    """
float AdTower_hash(float value)
{
    return frac(sin(value * 91.345) * 47453.5453);
}

float4 AdTower(ImageInput size_from, ImageInput picture, float4 low, float4 high, float break_up)
{
    float time = size_from.time;
    float2 uv = size_from.uv;
    float beat = floor(time * 7.0);
    float broken = step(0.93, AdTower_hash(beat)) * break_up;
    float row = floor(uv.y * 90.0);
    uv.x += broken * (AdTower_hash(row + beat) - 0.5) * 0.16;
    float zoom = 1.0 + 0.05 * sin(time * 0.35);
    float2 at = (uv - 0.5) / zoom + 0.5;
    float2 apart = float2(0.0015 + 0.012 * broken, 0.0);
    float3 shown = float3(picture.sample(at + apart).r, picture.sample(at).g, picture.sample(at - apart).b);
    float2 wide = float2(uv.x, uv.y * 5.0) * 1.4;
    float wave = sin(wide.x * 3.0 + time * 0.6) + sin(wide.y * 4.0 - time * 0.45 + 2.0 * sin(wide.x * 1.5 + time * 0.25))
        + sin((wide.x + wide.y) * 2.6 + time * 0.8);
    float bright = smoothstep(-1.2, 2.6, wave);
    float3 behind = lerp(low.rgb, high.rgb, bright) * (0.25 + 0.75 * bright);
    float sweep = exp(-pow((frac(time * 0.11) * 1.8 - 0.4 - uv.x - 0.25 * (uv.y - 0.5)) * 7.0, 2.0));
    behind += high.rgb * sweep * 0.55;
    float covered = saturate(max(shown.r, max(shown.g, shown.b)) * 1.6);
    float3 color = lerp(behind, shown, covered);
    float2 lamps = abs(frac(size_from.uv * float2(128.0, 640.0)) - 0.5);
    color *= 1.0 - 0.45 * smoothstep(0.34, 0.5, max(lamps.x, lamps.y));
    return float4(saturate(color), 1.0);
}
""",
)
def AdTower(
    size_from: Texture,
    picture: Texture,
    low: Color = Color(0.02, 0.02, 0.16, 1.0),
    high: Color = Color(0.75, 0.05, 0.55, 1.0),
    break_up: float = 1.0,
) -> Texture: ...


@node.meta(
    category="Neon street",
    description="A shop's wall of screens, eight across two rows, each showing its own test film: rings, bars of sound, a turning grid or falling signs, but for one, which shows the live picture wired into Watch.",
)
@node.shader(
    """
float WallOfScreens_hash(float2 value)
{
    return frac(sin(dot(value, float2(41.3, 289.1))) * 43758.5453);
}

float3 WallOfScreens_hue(float turn)
{
    return 0.5 + 0.5 * cos(6.2831853 * (turn + float3(0.0, 0.33, 0.67)));
}

float4 WallOfScreens(ImageInput size_from, ImageInput watch, float speed)
{
    float time = size_from.time * speed;
    float2 across = size_from.uv * float2(4.0, 2.0);
    float2 screen = floor(across);
    float2 at = frac(across);
    float number = screen.x + screen.y * 4.0;
    float film = fmod(number * 3.0 + floor(time / 9.0 + number * 0.37), 4.0);
    float2 middle = (at - 0.5) * float2(1.0, 1.2);
    float3 color;
    if (number == 1.0)
    {
        color = watch.sample(at).rgb;
    }
    else if (film < 0.5)
    {
        float ring = 0.5 + 0.5 * sin(length(middle) * 42.0 - time * 5.0);
        color = WallOfScreens_hue(0.55 + 0.1 * number + length(middle)) * pow(ring, 3.0);
    }
    else if (film < 1.5)
    {
        float bar = floor(at.x * 16.0);
        float high = 0.15 + 0.75 * abs(sin(time * (1.3 + 0.21 * bar) + bar * 1.7) * sin(time * 0.7 + bar));
        float lit = step(1.0 - at.y, high) * step(0.18, frac(at.x * 16.0)) * step(0.25, frac(at.y * 20.0));
        color = lerp(float3(0.05, 0.9, 0.7), float3(1.0, 0.1, 0.45), 1.0 - at.y) * lit;
    }
    else if (film < 2.5)
    {
        float under = max(at.y - 0.45, 0.001);
        float2 floor_at = float2((at.x - 0.5) / under * 0.7, 0.35 / under + time * 1.2);
        float2 lines = abs(frac(floor_at) - 0.5);
        float lit = smoothstep(0.43, 0.5, max(lines.x, lines.y)) * step(0.45, at.y) * saturate(under * 3.0);
        float sun = smoothstep(0.24, 0.23, length((at - float2(0.5, 0.36)) * float2(1.3, 1.0))) * step(at.y, 0.45);
        color = float3(0.95, 0.15, 0.9) * lit + lerp(float3(1.0, 0.75, 0.2), float3(1.0, 0.15, 0.5), at.y * 2.2) * sun;
    }
    else
    {
        float2 cell = floor(at * float2(18.0, 14.0));
        float fall = frac(WallOfScreens_hash(float2(cell.x, number)) + time * (0.12 + 0.2 * WallOfScreens_hash(float2(cell.x, 7.0))));
        float behind = frac(fall - cell.y / 14.0);
        float shown = step(0.35, WallOfScreens_hash(floor(at * float2(72.0, 70.0)) + floor(time * 3.0 + cell.y)));
        color = float3(0.15, 1.0, 0.45) * pow(1.0 - behind, 6.0) * shown;
    }
    color += float3(0.01, 0.025, 0.05);
    color *= 0.86 + 0.14 * sin(at.y * 480.0);
    return float4(saturate(color), 1.0);
}
""",
)
def WallOfScreens(size_from: Texture, watch: Texture, speed: float = 1.0) -> Texture: ...


@node.meta(
    category="Neon street",
    description="A sign on its last legs: it dims and drops out by fits, letter by letter, and a band of light runs down it.",
)
@node.shader(
    """
float FailingSign_hash(float2 value)
{
    return frac(sin(dot(value, float2(127.1, 311.7))) * 43758.5453);
}

float4 FailingSign(ImageInput size_from, ImageInput picture, float letters, float fits)
{
    float time = size_from.time;
    float2 uv = size_from.uv;
    float letter = floor(uv.y * letters);
    float spell = step(0.62, FailingSign_hash(float2(letter, floor(time * 0.6)))) * fits;
    float flutter = step(0.45, FailingSign_hash(float2(letter + 3.0, floor(time * 19.0))));
    float hum = 0.95 + 0.05 * sin(time * 75.0);
    float lit = lerp(hum, 0.10 + 0.9 * flutter, spell);
    float band = exp(-pow((frac(time * 0.4) * 1.5 - 0.25 - uv.y) * 9.0, 2.0));
    return float4(saturate(picture.sample(uv).rgb * (lit + 0.8 * band)), 1.0);
}
""",
)
def FailingSign(
    size_from: Texture, picture: Texture, letters: float = 4.0, fits: float = 1.0
) -> Texture: ...
