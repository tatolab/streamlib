# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Scene Render lays each instanced copy's label over its pictures: a line of text over the copy's
top, facing the camera, drawn from its characters' outlines. The shaders are compiled with slangc
for the CPU and drawn from the rows the node writes, against the same outlines filled here."""

from __future__ import annotations

import math
import re
import shutil
import subprocess
from pathlib import Path
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import EditorViewInputs, a_camera_at, a_scene_render, kernel_labeled, the_room
from tatolab.scene import scene_render_labels
from tatolab.scene.scene_render_labels import (
    CURVES_BINDING,
    CURVES_WIDTH,
    FLOATS_PER_ROW,
    LABEL_FRAGMENT_SLANG,
    LABEL_VERTEX_SLANG,
    MOST_CHARACTERS_OF_A_LABEL,
    SceneLabels,
    label_glyphs,
    label_push_constants,
    labels_beside,
    laid_out,
    text_drawn,
)
from tatolab.scene.scene_state import AddedObject, ObjectCopies, SceneState
from test_scene_render_instances import copies_of, with_dots

LABEL_KERNELS = ("scene-render-labels", "scene-render-labels-scene-linear")
A_UNIT_BOX = ((-0.5, -0.5, -0.5), (0.5, 0.5, 0.5))


def labeled(state: SceneState, *labels: str, size: float = 0.2) -> SceneState:
    (copies,) = state.copies
    named = ObjectCopies(copies.name, copies.numbers, copies.left, labels, size)
    return SceneState(state.source, state.overrides, state.added, (named,))


def rows_of(draw: "dict[str, Any]") -> "numpy.ndarray":
    rows = numpy.frombuffer(bytes(draw["vertex_buffers"][0].data), dtype="<f4").reshape(-1, FLOATS_PER_ROW)
    return rows[: draw["instance_count"]]


def test_labels_are_laid_over_the_finished_pictures_and_follow_their_copies(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    dots = with_dots(str(the_room(tmp_path)), tmp_path, [[0, 0, 0], [3, 0, 0], [6, 0, 0]])
    states.waiting.append(labeled(dots, "car 0.97", "", "bus 0.51"))
    each_frame(ctx)

    drawn_in_order = [kernel.arguments["label"] for kernel in ctx.gpu_limited_access.batches[-1]]
    assert drawn_in_order[-2:] == list(LABEL_KERNELS), "over the pictures as they are handed on"
    for label in LABEL_KERNELS:
        (draw,) = kernel_labeled(ctx, label).draws
        assert draw["keep"] == draw["color_targets"], "over the picture, not in place of it"
        # A plate and its seven characters for each of the two, the space drawing nothing.
        assert draw["instance_count"] == 16
        assert sorted(set(rows_of(draw)[:, 0].round(3).tolist())) == pytest.approx([0.5, 6.5]), "over the shard's middle"

    moved = with_dots(str(the_room(tmp_path)), tmp_path, [[1, 0, 0]])
    states.waiting.append(labeled(moved, "car 0.98"))
    each_frame(ctx)
    draw = kernel_labeled(ctx, LABEL_KERNELS[0]).draws[-1]
    assert draw["instance_count"] == 8 and set(rows_of(draw)[:, 0].tolist()) == {1.5}
    assert [name for name, _ in ctx.timings].count("take_up") == 1, "the scene is laid out once"


def test_a_scene_that_never_had_a_label_draws_none_and_one_whose_labels_left_draws_nothing_seen(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render()
    dots = with_dots(str(the_room(tmp_path)), tmp_path, [[0, 0, 0]])
    states.waiting.append(dots)
    each_frame(ctx)
    assert kernel_labeled(ctx, LABEL_KERNELS[0]).draws == []

    states.waiting.append(labeled(dots, "car"))
    each_frame(ctx)
    states.waiting.append(dots)
    each_frame(ctx)
    draw = kernel_labeled(ctx, LABEL_KERNELS[0]).draws[-1]
    assert draw["instance_count"] == 1 and rows_of(draw)[0, 3] == 0.0, "one of no size, so the frame's passes stay"


def test_the_editor_view_draws_the_labels_behind_what_its_scene_drew_before_them(tmp_path: Path):
    editor = EditorViewInputs()
    editor.camera.value = a_camera_at((0.0, 1.0, 6.0), (0.0, 1.0, 0.0))
    each_frame, ctx, states, _, _ = a_scene_render(editor=editor)
    states.waiting.append(labeled(with_dots(str(the_room(tmp_path)), tmp_path, [[0, 0, 0]]), "car"))
    each_frame(ctx)

    kernel = kernel_labeled(ctx, "scene-render-labels-editor-view")
    (draw,) = kernel.draws
    assert kernel.arguments["depth_test"] == "greater" and kernel.arguments["depth_write"] is False
    assert draw["keep"] == [*draw["color_targets"], draw["depth_target"]]


def test_a_label_stands_over_the_top_of_its_copy_as_large_as_the_copy_is():
    copies = copies_of("Boxes", [[1, 2, 3]])
    numbers = numpy.frombuffer(copies.numbers, dtype="<f4").copy()
    numbers[3:6] = (2.0, 4.0, 6.0)
    copies = ObjectCopies("Boxes", numbers.tobytes(), labels=("tall",), label_size=0.5)

    up_y, up_z = (labels_beside(copies, A_UNIT_BOX, axis) for axis in (1, 2))

    assert up_y.at.tolist() == [[1.0, 4.0, 3.0]] and up_z.at.tolist() == [[1.0, 2.0, 6.0]]
    assert up_y.sizes.tolist() == [0.5]
    assert up_y.pulled[0] == pytest.approx(math.sqrt(4 + 16 + 36) / 2), "drawn as standing before all of its copy"


def test_nearer_labels_are_drawn_over_farther_ones_and_only_the_nearest_of_too_many(monkeypatch: pytest.MonkeyPatch):
    class Gpu:
        def create_graphics_kernel(self, **_: Any) -> None:
            return None

    class Textures:
        z_up = False
        instanced_boxes = [A_UNIT_BOX]

    copies = copies_of("Boxes", [[0, 0, -9], [0, 0, -1], [0, 0, -5]])
    copies = ObjectCopies("Boxes", copies.numbers, labels=("a", "b", "c"))
    labels = SceneLabels(Gpu())
    labels.take_up(Textures(), [AddedObject("Boxes", "/box.usda", None, instanced=True)], [copies])

    assert labels._rows_seen((0.0, 0.0, -1.0))[::2, 2].tolist() == [-9.0, -5.0, -1.0]
    warned: "list[str]" = []
    monkeypatch.setattr(scene_render_labels.log, "warning", warned.append)
    monkeypatch.setattr(scene_render_labels, "MOST_ROWS", 5)
    assert labels._rows_seen((0.0, 0.0, -1.0))[::2, 2].tolist() == [-5.0, -1.0]
    assert len(warned) == 1


def test_a_label_is_one_line_centered_on_its_copy_and_changing_digits_keep_its_width():
    assert text_drawn("  car\n0.97\t") == "car 0.97"
    long = text_drawn("x" * 200)
    assert len(long) == MOST_CHARACTERS_OF_A_LABEL and long.endswith("…")
    assert len(laid_out(" \n")) == 0

    plate, *characters = laid_out("car 0.97")
    assert plate[0] == pytest.approx(-plate[2]) and plate[7] == 0
    assert len(characters) == 7 and all(row[7] > 0 for row in characters)
    assert laid_out("car 0.11")[0].tolist() == plate.tolist()


def test_a_character_the_outlines_lack_is_drawn_as_a_box():
    glyphs = label_glyphs()
    assert "漢" not in glyphs.index_of
    _, drawn = laid_out("漢")
    assert drawn[6:8].tolist() == [glyphs.first_curves[0], glyphs.curve_counts[0]]


def test_every_curve_only_climbs_or_only_falls():
    starts, middles, ends = (label_glyphs().curves[:, [at, at + 1]] for at in (0, 2, 4))
    assert (starts[:, 1] != ends[:, 1]).all()
    lowest, highest = numpy.minimum(starts, ends)[:, 1], numpy.maximum(starts, ends)[:, 1]
    # A middle past an end by the rounding of a 32-bit float is still on it.
    assert (middles[:, 1] >= lowest - 1e-6).all() and (middles[:, 1] <= highest + 1e-6).all()


def test_labels_and_their_size_travel_with_the_scene():
    copies = ObjectCopies("Boxes", copies_of("Boxes", [[0, 0, 0], [1, 0, 0]]).numbers, 4, ("car 0.97", ""), 0.35)
    state = SceneState("/set.usda", copies=(copies,))
    assert SceneState.from_bytes(state.to_bytes()).copies == (copies,)


HARNESS = """
RWStructuredBuffer<float4> written;
static const int2 PICTURE = int2(THE_WIDTH, THE_HEIGHT);
static const float ROWS[] = { THE_ROWS };
static const float CURVES[] = { THE_CURVES };
THE_VERTEX_STAGE
THE_FRAGMENT_STAGE

[shader("compute")]
[numthreads(1, 1, 1)]
void evaluate() {
    for (int texel = 0; texel < PICTURE.x * PICTURE.y; texel++) written[texel] = float4(0.2, 0.4, 0.6, 1.0);
    for (int index = 0; index < THE_ROW_COUNT; index++) {
        Row row;
        int at = index * 12;
        row.at_and_size = float4(ROWS[at], ROWS[at + 1], ROWS[at + 2], ROWS[at + 3]);
        row.box = float4(ROWS[at + 4], ROWS[at + 5], ROWS[at + 6], ROWS[at + 7]);
        row.pen_pulled_and_curves = float4(ROWS[at + 8], ROWS[at + 9], ROWS[at + 10], ROWS[at + 11]);
        // Two opposite corners of the box: it faces the eye, so it is a rectangle on the picture.
        Seen first = placed(row, 0u);
        Seen last = placed(row, 4u);
        float2 from = (first.position.xy / first.position.w * 0.5 + 0.5) * float2(PICTURE);
        float2 to = (last.position.xy / last.position.w * 0.5 + 0.5) * float2(PICTURE);
        for (int y = 0; y < PICTURE.y; y++) {
            for (int x = 0; x < PICTURE.x; x++) {
                float2 pixel = float2(float(x) + 0.5, float(y) + 0.5);
                float2 share = (pixel - from) / (to - from);
                if (any(share < 0.0) || any(share > 1.0)) continue;
                Seen seen = first;
                seen.at = lerp(first.at, last.at, share);
                float4 over = label_over(seen);
                int texel = y * PICTURE.x + x;
                written[texel] = over + written[texel] * (1.0 - over.a);
            }
        }
    }
}
"""

CPP_MAIN = """
#include <cstdio>
#include <vector>
int main() {
    std::vector<Vector<float, 4>> written(THE_WIDTH * THE_HEIGHT);
    GlobalParams_0 globals;
    globals.written_0.data = written.data();
    globals.written_0.count = written.size();
    _evaluate(nullptr, nullptr, &globals);
    std::FILE* file = std::fopen("picture", "wb");
    std::fwrite(written.data(), 16, written.size(), file);
    std::fclose(file);
    return 0;
}
"""


def numbers(values: Any) -> str:
    return ", ".join(repr(float(value)) for value in numpy.asarray(values).ravel())


def picture_of(tmp_path: Path, rows: "numpy.ndarray", constants: bytes, width: int, height: int) -> "numpy.ndarray":
    """The labels' `rows` drawn by the shaders over a plain picture, as they are on the GPU."""
    slangc = shutil.which("slangc")
    compiler = shutil.which("c++") or shutil.which("clang++") or shutil.which("g++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler draw the labels on the CPU")
    # Only the curves the rows read, named by where they are among those.
    curves, rows = [], rows.copy()
    for row in rows:
        first, count = int(row[10]), int(row[11])
        row[10] = len(curves)
        curves.extend(label_glyphs().curves[first : first + count])
    texels = numpy.zeros((2 * len(curves), 4), dtype="<f4")
    texels[0::2], texels[1::2, :2] = numpy.array(curves)[:, [0, 1, 4, 5]], numpy.array(curves)[:, 2:4]
    view = numpy.frombuffer(constants, dtype="<f4")
    held = f"""
static const LabelView view = {{
    {{ {", ".join(f"float4({numbers(view[at : at + 4])})" for at in range(0, 16, 4))} }},
    float3({numbers(view[16:19])}), {numbers(view[19:22])}, float2({numbers(view[22:24])})
}};"""
    push_constants = "[[vk::push_constant]] ConstantBuffer<LabelView> view;"
    vertex = LABEL_VERTEX_SLANG.replace(push_constants, held).replace("Seen main(", "Seen placed(")
    shared = LABEL_VERTEX_SLANG[LABEL_VERTEX_SLANG.index("struct LabelView") : LABEL_VERTEX_SLANG.index("struct Row")]
    fragment = LABEL_FRAGMENT_SLANG.replace(shared.strip(), "")
    fragment = re.sub(r"\[\[vk::binding\([^\n]*\n", "", fragment)
    fragment, reads = re.subn(
        rf"return {CURVES_BINDING}\.Load\([^\n]*\n",
        "return float4(CURVES[texel * 4], CURVES[texel * 4 + 1], CURVES[texel * 4 + 2], CURVES[texel * 4 + 3]);\n",
        fragment,
    )
    assert reads == 1
    fragment = (
        fragment.replace("discard;", "return float4(0.0, 0.0, 0.0, 0.0);")
        .replace("THE_BASELINE", repr(label_glyphs().baseline))
        .replace("THE_SCENE_NEARNESS_READ", "bool scene_stands_before(Seen seen) { return false; }")
        .replace("THE_SCENE_LINEAR", "false")
        .replace("THE_ENTRY_POINT", "")
    )
    (tmp_path / "labels.slang").write_text(
        HARNESS.replace("THE_VERTEX_STAGE", vertex)
        .replace("THE_FRAGMENT_STAGE", fragment)
        .replace("THE_ROW_COUNT", str(len(rows)))
        .replace("THE_ROWS", numbers(rows))
        .replace("THE_CURVES", numbers(texels))
        .replace("THE_WIDTH", str(width))
        .replace("THE_HEIGHT", str(height))
    )
    translated = subprocess.run(
        [slangc, "labels.slang", "-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "labels.cpp"],
        cwd=tmp_path,
        capture_output=True,
        text=True,
    )
    assert translated.returncode == 0, translated.stderr
    cpp = tmp_path / "labels.cpp"
    cpp.write_text(cpp.read_text() + CPP_MAIN.replace("THE_WIDTH", str(width)).replace("THE_HEIGHT", str(height)))
    built = subprocess.run(
        [compiler, "-std=c++17", "-O1", "-w", "-o", "labels", "labels.cpp"], cwd=tmp_path, capture_output=True, text=True
    )
    assert built.returncode == 0, built.stderr[-4000:]
    subprocess.run([str(tmp_path / "labels")], cwd=tmp_path, check=True)
    return numpy.fromfile(tmp_path / "picture", dtype="<f4").reshape(height, width, 4)


def a_view_down_z(width: int, height: int, far_from: float, scale: float = 2.0) -> "tuple[Any, ...]":
    """A camera at +Z looking along -Z at the origin, `far_from` away, as `DrawingTextures.view` gives one."""
    near, far = 0.1, 100.0
    slope = far / (near - far)
    clip = [
        *(scale * height / width, 0.0, 0.0, 0.0),
        *(0.0, -scale, 0.0, 0.0),
        *(0.0, 0.0, slope, near * slope - slope * far_from),
        *(0.0, 0.0, -1.0, far_from),
    ]
    return clip, (0.0, 0.0, far_from), (0.0, 0.0, -1.0), near, far, False


def rows_at_the_origin(label: str, size: float) -> "numpy.ndarray":
    layout = laid_out(label)
    rows = numpy.zeros((len(layout), FLOATS_PER_ROW), dtype="<f4")
    rows[:, 3], rows[:, 4:] = size, layout
    return rows


def share_inside(label: str, x: "numpy.ndarray", y: "numpy.ndarray") -> "numpy.ndarray":
    """Whether each point of the grid of `x` by `y`, in ems from where the label stands, is
    inside one of its characters, by the way its outline, cut into short lines, winds about it."""
    glyphs, inside = label_glyphs(), numpy.zeros((len(y), len(x)), dtype=bool)
    along = numpy.linspace(0.0, 1.0, 33)[:, None]
    for row in laid_out(label)[1:]:
        winding = numpy.zeros_like(inside, dtype=int)
        for curve in glyphs.curves[int(row[6]) : int(row[6] + row[7])]:
            start, middle, end = curve.reshape(3, 2).astype(float) + (float(row[4]), glyphs.baseline)
            points = (1 - along) ** 2 * start + 2 * along * (1 - along) * middle + along**2 * end
            for (x0, y0), (x1, y1) in zip(points, points[1:]):
                crossing = (y0 > y) != (y1 > y)
                if crossing.any():
                    at = x0 + (y[crossing] - y0) / (y1 - y0) * (x1 - x0)
                    winding[crossing] += (x[None, :] > at[:, None]) * (1 if y1 > y0 else -1)
        inside |= winding != 0
    return inside


@pytest.mark.parametrize("pixels_an_em", [14.0, 60.0])
def test_a_label_covers_each_pixel_by_the_share_its_outlines_fill(pixels_an_em: float, tmp_path: Path):
    label = "car 0.97"
    width, height = int(6.4 * pixels_an_em), int(3.8 * pixels_an_em)
    # Clip y spans 2 over the picture's height, and the view's scale is 2 at a distance of 4.
    size = pixels_an_em * 4.0 / height
    view = a_view_down_z(width, height, 4.0)
    drawn = picture_of(tmp_path, rows_at_the_origin(label, size), label_push_constants(view, (width, height)), width, height)

    finer = 8
    across = ((numpy.arange(width * finer) + 0.5) / finer - width / 2) / pixels_an_em
    up = -((numpy.arange(height * finer) + 0.5) / finer - height / 2) / pixels_an_em
    expected = share_inside(label, across, up).reshape(height, finer, width, finer).mean(axis=(1, 3))

    plate = laid_out(label)[0]
    middle_row = int(height / 2 - (plate[1] + plate[3]) / 2 * pixels_an_em)
    left, right = (int(width / 2 + side * pixels_an_em) for side in (plate[0] + 0.1, plate[2] - 0.1))
    background = drawn[middle_row, left, 0]
    assert drawn[middle_row, right].tolist() == drawn[middle_row, left].tolist(), "the plate behind the text"
    top, bottom = (int(height / 2 - edge * pixels_an_em) for edge in (plate[3] - 0.1, plate[1] + 0.1))
    text = (drawn[top:bottom, left:right, 0] - background) / (1.0 - background)
    assert expected[top:bottom, left:right].max() == 1.0
    assert numpy.abs(text - expected[top:bottom, left:right]).max() < 0.13
    assert numpy.abs(text - expected[top:bottom, left:right]).mean() < 0.005
    assert numpy.allclose(drawn[0, 0], (0.2, 0.4, 0.6, 1.0)), "nothing outside the plate"
