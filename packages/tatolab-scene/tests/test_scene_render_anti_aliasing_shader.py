# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render's anti-aliasing, its own shader run frame after frame on the CPU over a still
picture: the edge of a screen many times brighter than white stays steady as the jitter moves, and
a light that goes out is gone from the frames kept. Then over a dot moving across a still wall, which
leaves no outline where it was, nor a trail over a wall of many colors; over both as a live picture a still surface shows; and over a scene
drawn at half the picture's size, whose fine stripes it rebuilds."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest
from tatolab.scene.scene_render_finish import (
    ANTI_ALIASING_FRAGMENT_SLANG,
    CURRENT_SHARE,
    JITTER_PHASES,
    REBUILDING_FRAGMENT_SLANG,
    jitter_of,
    jitter_phases_of,
)

SIDE, FRAMES, LIGHT_GOES_OUT_AT = 12, 56, 48
#: The row the screen's edge lies in, a third of the way down it, and how bright the screen is.
EDGE, SCREEN = 5.3, 60.0
#: How wide the dot is from its middle, and how bright it and the wall behind it are.
DOT_RADIUS, DOT, WALL = 1.6, 0.8, 0.03
#: How bright every other check of a checkered wall is.
LIT_CHECK = 0.5
#: How far away the dot and the wall are, and the depth the picture is seen from.
DOT_DISTANCE, WALL_DISTANCE, NEAR = 10.0, 20.0, 1.0

#: The shader's textures as pictures drawn here: a screen above an edge that leans a little, drawn
#: moved by the jitter, over a dark wall, and the light the shader itself left the frame before.
HARNESS = f"""
static const int SIDE = {SIDE};
static float2 drawn_with_jitter;
// How many pixels wide and high the scene is drawn, which the picture may be rebuilt from.
static const int DRAWN_SIDE = THE_DRAWN_SIDE;
// Where in the picture a pixel drawn was drawn at.
float2 place_of(int2 at) {{
    return (float2(at) - drawn_with_jitter + 0.5) * (float(SIDE) / float(DRAWN_SIDE)) - 0.5;
}}
static float4 kept[{SIDE * SIDE}];
static float screen_light;
// The dot's middle this frame, and how it moved since the last; there is none where it is far away.
static float2 dot_at;
static float2 dot_moved;
// Whether the screen, or the wall and the dot on it, are a live picture that changes every frame.
static const bool SHOWS_ANEW = THE_SURFACE_SHOWS_ANEW;
// Whether stripes four of the picture's pixels apart stand in for the screen.
static const bool SHOWS_STRIPES = IT_SHOWS_STRIPES;
// Whether the wall behind the dot is checkered, and how near each pixel's nearest was the frame before.
static const bool CHECKERED = IT_IS_CHECKERED;
static float kept_nearness[{SIDE * SIDE}];
// The depth this frame is seen to, which a still camera's may change from frame to frame.
static float seen_to;
// Only the light is drawn moved by the jitter.
bool is_the_dot(int2 at, float2 moved_by = 0.0) {{
    return distance(place_of(at) + (drawn_with_jitter - moved_by) * (float(SIDE) / float(DRAWN_SIDE)), dot_at) < {DOT_RADIUS};
}}
float distance_at(int2 at) {{ return is_the_dot(at) ? {DOT_DISTANCE} : {WALL_DISTANCE}; }}
bool is_the_screen(int2 at) {{
    float2 point = place_of(at);
    return point.y - 0.03 * point.x < {EDGE};
}}
enum Drawn {{ Light, History, NearnessBefore, Nearness, Motion, SurfaceMotion, Nothing }};
struct Picture {{
    Drawn drawn;
    int side() {{ return drawn == Drawn.History || drawn == Drawn.NearnessBefore ? SIDE : DRAWN_SIDE; }}
    float4 texel(int2 at) {{
        at = clamp(at, int2(0, 0), int2(side(), side()) - 1);
        if (drawn == Drawn.History) return kept[at.y * SIDE + at.x];
        if (drawn == Drawn.NearnessBefore) return float4(kept_nearness[at.y * SIDE + at.x], 0.0, 0.0, 0.0);
        if (drawn == Drawn.Nearness)
            return float4((1.0 / distance_at(at) - 1.0 / seen_to) / (1.0 / {NEAR} - 1.0 / seen_to), 0.0, 0.0, 0.0);
        if (drawn == Drawn.Motion) return float4(is_the_dot(at) ? dot_moved * float(DRAWN_SIDE) / float(SIDE) : float2(0.0, 0.0), 0.0, 0.0);
        if (drawn == Drawn.SurfaceMotion)
            return float4(0.0, 0.0, !SHOWS_ANEW ? 0.0 : dot_at.x > -100.0 || is_the_screen(at) ? 1.0 : THE_WALLS_OWN,
                          1.0 / distance_at(at));
        if (drawn == Drawn.Nothing) return float4(0.0, 0.0, 0.0, 0.0);
        if (dot_at.x > -100.0) {{
            float2 place = place_of(at);
            bool lit = CHECKERED && frac((floor(place.x / 2.0) + floor(place.y / 2.0)) / 2.0) > 0.25;
            float seen = is_the_dot(at, drawn_with_jitter) ? {DOT} : lit ? {LIT_CHECK} : {WALL};
            return float4(seen, seen, seen, 1.0);
        }}
        if (SHOWS_STRIPES) {{
            float striped = 0.3 + 0.25 * sin(place_of(at).x * 1.5708);
            return float4(striped, striped, striped, 1.0);
        }}
        float light = is_the_screen(at) ? screen_light : 0.006;
        return float4(light, light, light, 1.0);
    }}
    float4 Load(int3 at) {{ return texel(at.xy); }}
    float4 SampleLevel(float2 uv, float level) {{
        float2 position = uv * float(SIDE) - 0.5;
        int2 first = int2(floor(position));
        float2 across = position - floor(position);
        return lerp(lerp(texel(first), texel(first + int2(1, 0)), across.x),
                    lerp(texel(first + int2(0, 1)), texel(first + int2(1, 1)), across.x), across.y);
    }}
    void GetDimensions(out uint width, out uint height) {{ width = uint(side()); height = uint(side()); }}
}};
"""

EVALUATE = f"""
// A GPU's division may fall a step short, and a 16-bit float texture keeps ten bits after the
// first and may drop the rest.
float4 as_a_half_float_holds_it(float4 light) {{
    return asfloat(asuint(light * 0.9999999) & 0xFFFFE000u);
}}
StructuredBuffer<float4> frames;
StructuredBuffer<float4> dots;
RWStructuredBuffer<float> results;
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {{
    finish_light.drawn = Drawn.Light;
    finish_history.drawn = Drawn.History;
    finish_nearness.drawn = Drawn.Nearness;
    finish_shown.drawn = Drawn.Nothing;
    finish_video.drawn = Drawn.Nothing;
    finish_video_history.drawn = Drawn.Nothing;
    finish_motion.drawn = Drawn.Motion;
    finish_surface_motion.drawn = Drawn.SurfaceMotion;
    finish_nearness_before.drawn = Drawn.NearnessBefore;
    for (int frame = 0; frame < {FRAMES}; frame++) {{
        settings.kept_share = frames[frame].x;
        settings.exposure = 1.0;
        settings.near = {NEAR};
        seen_to = THE_DEPTH_SEEN_TO_CHANGES && frame % 2 == 1 ? {WALL_DISTANCE} * 1.02 : {WALL_DISTANCE} * 1.01;
        settings.far = seen_to;
        settings.jitter = frames[frame].yz;
        drawn_with_jitter = frames[frame].yz;
        screen_light = frames[frame].w;
        dot_at = dots[frame].xy;
        dot_moved = dots[frame].zw;
        Finished finished_now[{SIDE * SIDE}];
        for (int at = 0; at < SIDE * SIDE; at++)
            finished_now[at] = anti_aliased(float4(float(at % SIDE) + 0.5, float(at / SIDE) + 0.5, 0.0, 1.0));
        for (int at = 0; at < SIDE * SIDE; at++) {{
            kept[at] = as_a_half_float_holds_it(finished_now[at].light);
            kept_nearness[at] = finished_now[at].one_over_distance;
            results[frame * SIDE * SIDE + at] = finished_now[at].light.g;
        }}
    }}
}}
"""

MAIN = f"""
#include <cstdio>
int main() {{
    Vector<float, 4> frames[{FRAMES}] = {{ THE_FRAMES }};
    Vector<float, 4> dots[{FRAMES}] = {{ THE_DOTS }};
    static float results[{FRAMES * SIDE * SIDE}];
    GlobalParams_0 globals;
    globals.frames_0.data = frames;
    globals.frames_0.count = {FRAMES};
    globals.dots_0.data = dots;
    globals.dots_0.count = {FRAMES};
    globals.results_0.data = results;
    globals.results_0.count = {FRAMES * SIDE * SIDE};
    _evaluate(nullptr, nullptr, &globals);
    for (float one : results) std::printf("%.7g\\n", one);
    return 0;
}}
"""


def anti_aliased(
    scratch: Path, dots: "list[tuple[float, float, float, float]]", shows_anew: bool = False,
    drawn_side: int = SIDE, stripes: bool = False,
    before_a_live_wall: bool = False, checkered: bool = False, depth_seen_to_changes: bool = False,
) -> "numpy.ndarray":
    """Each frame's finished light as a screen shows it, 0 to 255, by frame, row and column, of a dot
    where `dots` has it, each its middle and how it moved, or of the screen where it is far away,
    the screen or the wall a live picture that changes every frame where it `shows_anew`. With
    `before_a_live_wall`, the wall below the screen is another, and a `checkered` one is behind the dot.
    With `depth_seen_to_changes`, each frame is seen to another depth than the last. Drawn `drawn_side` pixels wide and
    high, the picture is rebuilt from it."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler run the anti-aliasing on the CPU")
    source = "\n".join(
        "static Picture " + line.split("Sampler2D ")[1] if line.startswith("[[vk::binding") else line
        for line in (ANTI_ALIASING_FRAGMENT_SLANG if drawn_side == SIDE else REBUILDING_FRAGMENT_SLANG).splitlines()
    )
    for text, stood_in in (
        ("[[vk::push_constant]] ConstantBuffer<AntiAliasing> settings;", "static AntiAliasing settings;"),
        ("Finished main(float4 position : SV_Position)", "Finished anti_aliased(float4 position)"),
        ("Sampler2D history", "Picture history"),
    ):
        assert text in source
        source = source.replace(text, stood_in)
    harness = HARNESS.replace("THE_SURFACE_SHOWS_ANEW", str(shows_anew).lower())
    harness = harness.replace("THE_DRAWN_SIDE", str(drawn_side)).replace("IT_SHOWS_STRIPES", str(stripes).lower())
    harness = harness.replace("IT_IS_CHECKERED", str(checkered).lower())
    harness = harness.replace("THE_WALLS_OWN", "2.0" if before_a_live_wall else "0.0")
    phases = jitter_phases_of(drawn_side / SIDE)
    evaluate = EVALUATE.replace("THE_DEPTH_SEEN_TO_CHANGES", str(depth_seen_to_changes).lower())
    (scratch / "anti_aliasing.slang").write_text(harness + source + evaluate)
    translated = subprocess.run(
        [slangc, "anti_aliasing.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "anti_aliasing.cpp"],
        cwd=scratch, capture_output=True, text=True,
    )
    assert translated.returncode == 0, translated.stderr
    frames = ", ".join(
        "Vector<float, 4>({!r}f, {!r}f, {!r}f, {!r}f)".format(
            0.0 if frame == 0 else 1.0 - CURRENT_SHARE, *jitter_of(frame, phases), SCREEN if frame < LIGHT_GOES_OUT_AT else 0.006
        )
        for frame in range(FRAMES)
    )
    placed = ", ".join("Vector<float, 4>({!r}f, {!r}f, {!r}f, {!r}f)".format(*dot) for dot in dots)
    cpp = scratch / "anti_aliasing.cpp"
    cpp.write_text(cpp.read_text() + MAIN.replace("THE_FRAMES", frames).replace("THE_DOTS", placed))
    built = subprocess.run(
        [compiler, "-std=c++17", "-w", "-o", "anti_aliasing", "anti_aliasing.cpp"], cwd=scratch, capture_output=True, text=True
    )
    assert built.returncode == 0, built.stderr[-4000:]
    printed = subprocess.run([str(scratch / "anti_aliasing")], capture_output=True, text=True, check=True).stdout
    light = numpy.array(printed.split(), float).reshape(FRAMES, SIDE, SIDE)
    return as_shown(light)


def as_shown(light: Any) -> Any:
    return (light / (1.0 + light)) ** (1.0 / 2.2) * 255.0


@pytest.fixture(scope="module")
def shown(tmp_path_factory: pytest.TempPathFactory) -> "numpy.ndarray":
    return anti_aliased(tmp_path_factory.mktemp("screen"), [(-1000.0, 0.0, 0.0, 0.0)] * FRAMES)


def test_the_edge_of_a_screen_brighter_than_white_stays_steady_while_nothing_moves(shown: "numpy.ndarray"):
    settled = shown[LIGHT_GOES_OUT_AT - 2 * JITTER_PHASES : LIGHT_GOES_OUT_AT]
    assert settled[:, 0].min() > 200.0 and settled[:, -1].max() < 30.0, "the screen, and the wall below it"
    changed = numpy.abs(numpy.diff(settled, axis=0)).max()
    assert changed < 15.0, f"a pixel of the edge jumps by {changed:.0f} of 255 from one frame to the next"


def test_an_edge_stays_steady_while_the_depth_the_scene_is_seen_to_changes(tmp_path: Path, shown: "numpy.ndarray"):
    changing = anti_aliased(tmp_path, NOWHERE, depth_seen_to_changes=True)
    assert numpy.abs(changing - shown).max() < 0.5, "the depth seen to tells nothing of what stands in front"


def test_a_light_that_goes_out_leaves_nothing_in_the_frames_kept(shown: "numpy.ndarray"):
    assert shown[LIGHT_GOES_OUT_AT - 1].max() > 200.0
    assert shown[LIGHT_GOES_OUT_AT:].max() < 30.0


def test_a_dot_moving_over_a_still_wall_leaves_no_outline_where_it_was(tmp_path: Path):
    # Placed anew every other frame, as points tracked at half the rate of the picture are.
    steps = [frame // 2 for frame in range(FRAMES)]
    middles = [numpy.array([5.5 + 3.0 * numpy.sin(0.6 * step), 5.5 + 2.0 * numpy.cos(0.9 * step)]) for step in steps]
    moved = [numpy.zeros(2), *numpy.diff(middles, axis=0)]
    shown = anti_aliased(tmp_path, [(*map(float, at), *map(float, by)) for at, by in zip(middles, moved)])
    rows, columns = numpy.mgrid[0:SIDE, 0:SIDE]
    beside = []
    for frame, (across, down) in enumerate(middles):
        apart = numpy.hypot(columns - across, rows - down)
        assert shown[frame][apart < 0.8].min() > 150.0, "the dot is drawn"
        beside.append(shown[frame][apart > DOT_RADIUS + 2.2].max())
    brightest = max(beside) - as_shown(WALL)
    assert brightest < 4.0, f"the wall beside the dot is {brightest:.0f} of 255 brighter than the wall"


@pytest.mark.parametrize("speed", [1.5, 0.7, 0.24])
@pytest.mark.parametrize("drawn_side, most", [(SIDE, 4.0), (SIDE // 2, 8.0)])
def test_a_dot_moving_over_a_checkered_wall_leaves_no_trail(
    tmp_path: Path, drawn_side: int, most: float, speed: float
):
    # The dot crosses the wall `speed` pixels a frame and comes in again at the other side.
    middles = [(speed * frame % (2.0 * SIDE) - SIDE / 2.0, 5.5) for frame in range(FRAMES)]
    crossing = [(x, y, speed, 0.0) for x, y in middles]
    gone = [(-50.0, 5.5, 0.0, 0.0)] * FRAMES

    def of(name: str, dots: "list[tuple[float, float, float, float]]") -> "numpy.ndarray":
        (tmp_path / name).mkdir()
        return anti_aliased(tmp_path / name, dots, checkered=True, drawn_side=drawn_side)

    shown, wall = of("crossing", crossing), of("gone", gone)[-1]
    rows, columns = numpy.mgrid[0:SIDE, 0:SIDE]
    clear_of_it = DOT_RADIUS + 1.5 * SIDE / drawn_side
    brighter = []
    for frame, (across, down) in enumerate(middles):
        behind = (numpy.abs(rows - down) < 1.2) & (columns < across - clear_of_it) & (columns > across - clear_of_it - 4.5)
        if frame >= JITTER_PHASES and behind.any():
            brighter.append((shown[frame] - wall)[behind].mean())
    trail = numpy.mean(brighter)
    assert trail < most, f"the wall the dot has just left is {trail:.1f} of 255 brighter than the wall"


@pytest.mark.parametrize("drawn_side", [SIDE, SIDE // 2])
@pytest.mark.parametrize("speed", [0.02, 0.12])
def test_the_wall_beside_a_dot_that_barely_moves_stays_steady(tmp_path: Path, drawn_side: int, speed: float):
    # The dot sways to and fro, four frames each way.
    by = [speed if frame // 4 % 2 == 0 else -speed for frame in range(FRAMES)]
    across = 5.5 + numpy.cumsum(by)
    dots = [(float(x), 5.5, one, 0.0) for x, one in zip(across, by)]
    shown = anti_aliased(tmp_path, dots, checkered=True, drawn_side=drawn_side)
    rows, columns = numpy.mgrid[0:SIDE, 0:SIDE]
    apart = numpy.hypot(columns - 5.5, rows - 5.5)
    beside = (apart > DOT_RADIUS + 1.0) & (apart < DOT_RADIUS + 3.0)
    changed = numpy.abs(numpy.diff(shown[2 * JITTER_PHASES :], axis=0))[:, beside].mean()
    assert changed < 3.0, f"the wall beside the dot changes by {changed:.1f} of 255 from one frame to the next"


def test_what_moves_in_a_live_picture_on_a_still_surface_is_drawn_as_it_is_and_the_surfaces_edge_stays_steady(
    tmp_path: Path,
):
    # The dot crosses a wall that stands still, a pixel and a half a frame, over and over.
    middles = [(float(1.5 * frame % SIDE), 5.5, 0.0, 0.0) for frame in range(FRAMES)]
    rows, columns = numpy.mgrid[0:SIDE, 0:SIDE]

    def brightest_left_behind(shown: "numpy.ndarray") -> float:
        return max(
            shown[frame][numpy.hypot(columns - across, rows - down) > DOT_RADIUS + 1.8].max()
            for frame, (across, down, _, _) in enumerate(middles)
        ) - as_shown(WALL)

    (tmp_path / "live").mkdir()
    (tmp_path / "still").mkdir()
    assert brightest_left_behind(anti_aliased(tmp_path / "live", middles, shows_anew=True)) < 4.0
    assert brightest_left_behind(anti_aliased(tmp_path / "still", middles)) > 8.0, "what the frames kept leave behind"

    for behind in (False, True):
        scratch = tmp_path / f"edge before a wall that is live: {behind}".replace(": ", " ")
        scratch.mkdir()
        shown = anti_aliased(scratch, NOWHERE, shows_anew=True, before_a_live_wall=behind)
        settled = shown[LIGHT_GOES_OUT_AT - 2 * JITTER_PHASES : LIGHT_GOES_OUT_AT]
        changed = numpy.abs(numpy.diff(settled, axis=0)).max()
        # Just past the edge of a wall that is live too, the frames that draw none of the screen around
        # a pixel take nothing from the ones that do; told as one surface, the edge jumps by 129.
        most = 50.0 if behind else 15.0
        assert changed < most, f"a pixel of the edge jumps by {changed:.0f} of 255 from one frame to the next"


NOWHERE = [(-1000.0, 0.0, 0.0, 0.0)] * FRAMES


def test_drawn_at_half_the_size_fine_stripes_come_back_and_stand_still(tmp_path: Path):
    def of(name: str, **drawn: Any) -> "numpy.ndarray":
        (tmp_path / name).mkdir()
        return anti_aliased(tmp_path / name, NOWHERE, stripes=True, **drawn)[LIGHT_GOES_OUT_AT:, 2:-2, 2:-2]

    whole, rebuilt = of("whole"), of("rebuilt", drawn_side=SIDE // 2)
    contrast = numpy.ptp(rebuilt.mean((0, 1))) / numpy.ptp(whole.mean((0, 1)))
    assert contrast > 0.6, f"the stripes keep {contrast:.2f} of their contrast"
    changed = numpy.abs(numpy.diff(rebuilt, axis=0)).max()
    assert changed < 8.0, f"a pixel jumps by {changed:.0f} of 255 from one frame to the next"


def test_drawn_at_half_the_size_a_bright_edge_stays_steady_and_a_moving_dot_leaves_no_trail(tmp_path: Path):
    (tmp_path / "edge").mkdir()
    shown = anti_aliased(tmp_path / "edge", NOWHERE, drawn_side=SIDE // 2)
    settled = shown[LIGHT_GOES_OUT_AT - 2 * JITTER_PHASES : LIGHT_GOES_OUT_AT]
    assert settled[:, 0].min() > 200.0 and settled[:, -1].max() < 30.0, "the screen, and the wall below it"
    changed = numpy.abs(numpy.diff(settled, axis=0)).max()
    assert changed < 25.0, f"a pixel of the edge jumps by {changed:.0f} of 255 from one frame to the next"

    assert shown[LIGHT_GOES_OUT_AT + 1 :].max() < 30.0, "a light that goes out leaves nothing"

    (tmp_path / "dot").mkdir()
    middles = [(5.5 + 3.0 * numpy.sin(0.3 * frame), 5.5 + 2.0 * numpy.cos(0.45 * frame)) for frame in range(FRAMES)]
    moved = [(0.0, 0.0), *((x - a, y - b) for (a, b), (x, y) in zip(middles, middles[1:]))]
    dots = [tuple(map(float, (*at, *by))) for at, by in zip(middles, moved)]
    shown = anti_aliased(tmp_path / "dot", dots, drawn_side=SIDE // 2)
    rows, columns = numpy.mgrid[0:SIDE, 0:SIDE]
    beside = max(
        shown[frame][numpy.hypot(columns - across, rows - down) > DOT_RADIUS + 4.0].max()
        for frame, (across, down) in enumerate(middles)
    )
    assert beside - as_shown(WALL) < 6.0, f"{beside - as_shown(WALL):.0f} of 255 brighter than the wall"
