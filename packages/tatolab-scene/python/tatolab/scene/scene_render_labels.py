# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The labels a Scene Render draws beside an instanced object's copies, such as an Instances
node's: a line of white text on a dark plate over the top of each copy that has one, facing the
camera, as large as it is in the scene and hidden by what stands before it.

Each character is drawn from its outline rather than a picture of it, so it is as sharp filling
the picture as it is small. `scripts/outline_label_glyphs.py` cuts the outlines into curves that
each only climb or only fall, so a row across the glyph crosses each at most once; each pixel
counts the curves it is to the right of along a few rows across it, each by how much of the pixel
lies past the crossing.

The labels are laid over the finished pictures, after anti-aliasing and the tone map, so moving
text leaves no trail and its white is the display's.
"""

from __future__ import annotations

import struct
import unicodedata
from collections import OrderedDict
from dataclasses import dataclass
from functools import cache
from pathlib import Path
from typing import Any, Sequence

import numpy

from tatolab.sdk import log

from .scene_render_frame_passes import VIDEO_MASK_FORMAT, FramePass
from .scene_render_frame_program import Counts, PerFrame
from .scene_render_targets import COLOR_BLEND, RENDER_TEXTURE_FORMAT, SCENE_LINEAR_FORMAT
from .scene_render_texels_copied_in_on_the_gpu import COPIED_INTO_AND_SAMPLED_USAGE, TexelsCopiedInOnTheGpu
from .scene_state import NUMBERS_PER_COPY, AddedObject, ObjectCopies

#: The timing the labels report under.
LABELS_TIMING = "labels"
#: The outlines, as `scripts/outline_label_glyphs.py` writes them from Inter.
GLYPHS_FILE = Path(__file__).with_name("label_glyphs.npz")
#: The curves' texture: two texels a curve, its start and end, then its middle.
CURVES_FORMAT = "rgba32_float"
CURVES_WIDTH = 256
#: The bindings the labels read the curves, and how near the scene is, through.
CURVES_BINDING = "label_curves"
SCENE_NEARNESS_BINDING = "label_scene_nearness"

#: The most characters of one label drawn; a longer one ends in an ellipsis.
MOST_CHARACTERS_OF_A_LABEL = 64
#: The most characters and plates of a picture's labels drawn, the nearest labels first.
MOST_ROWS = 65_536
#: How many labels' layouts are kept, as a label that shows a number changes every frame.
_LAYOUTS_KEPT = 4096

#: Around the text, how far its plate reaches past it to each side and above and below its
#: capitals, how round the plate's corners are, and how far over the copy it stands, in ems.
PLATE_REACH_ACROSS = 0.4
PLATE_REACH_UP = 0.32
PLATE_CORNER = 0.28
PLATE_OVER_THE_COPY = 0.3

#: Each row, one for a plate and one for each character: where the label stands and its text's
#: size; its box about that place, in ems; then where the character's pen stands across the box's
#: ems, how far before that place it is drawn as standing, its first curve and how many it has.
FLOATS_PER_ROW = 12
LABEL_INPUT = {
    "stride": 4 * FLOATS_PER_ROW,
    "attributes": [
        {"location": 0, "format": "rgba32_float", "offset": 0},
        {"location": 1, "format": "rgba32_float", "offset": 16},
        {"location": 2, "format": "rgba32_float", "offset": 32},
    ],
    "input_rate": "instance",
}
#: `float4 clip_columns[4]; float3 forward; float eye_along; float near; float far; float2 size;`
LABEL_PUSH_CONSTANT_FORMAT = "<24f"
_CORNERS_OF_A_BOX = 6

_PUSH_CONSTANTS_SLANG = """
struct LabelView {
    float4 clip_columns[4];
    float3 forward;
    float eye_along;
    float near;
    float far;
    float2 picture;
};
[[vk::push_constant]] ConstantBuffer<LabelView> view;

struct Seen {
    float4 position : SV_Position;
    // Where the pixel is on the label, in ems from the place it stands at, and how far a pixel
    // reaches there.
    float2 at : TEXCOORD0;
    nointerpolation float2 pixel : TEXCOORD1;
    nointerpolation float4 box : TEXCOORD2;
    nointerpolation float3 pen_and_curves : TEXCOORD3;
    nointerpolation float nearness : TEXCOORD4;
};
"""

LABEL_VERTEX_SLANG = f"""
{_PUSH_CONSTANTS_SLANG}

struct Row {{
    [[vk::location(0)]] float4 at_and_size : LABEL_AT;
    [[vk::location(1)]] float4 box : LABEL_BOX;
    [[vk::location(2)]] float4 pen_pulled_and_curves : LABEL_PEN;
}};

Seen main(Row row, uint corner : SV_VulkanVertexID) {{
    Seen seen;
    float4 at = float4(row.at_and_size.xyz, 1.0);
    float size = row.at_and_size.w;
    float along = dot(view.forward, at.xyz) - view.eye_along;
    seen.at = float2(0.0, 0.0);
    seen.pixel = float2(1.0, 1.0);
    seen.box = row.box;
    seen.pen_and_curves = float3(row.pen_pulled_and_curves.x, row.pen_pulled_and_curves.zw);
    seen.nearness = 0.0;
    if (size <= 0.0 || along <= view.near || along >= view.far) {{
        // Not in front of the eye: past the near side of the clip space, so nothing is drawn.
        seen.position = float4(0.0, 0.0, -1.0, 1.0);
        return seen;
    }}
    float4 clip = float4(dot(at, view.clip_columns[0]), dot(at, view.clip_columns[1]), 0.0,
                         dot(at, view.clip_columns[3]));
    // How far an em reaches in clip space; the picture's rows run down.
    float2 em = size * float2(length(view.clip_columns[0].xyz), -length(view.clip_columns[1].xyz));
    seen.pixel = 2.0 * clip.w / (abs(em) * view.picture);
    // The box and a pixel past it, for its soft edge.
    float2 share = float2(corner == 1u || corner == 2u || corner == 4u ? 1.0 : 0.0,
                          corner == 2u || corner == 4u || corner == 5u ? 1.0 : 0.0);
    seen.at = lerp(row.box.xy - seen.pixel, row.box.zw + seen.pixel, share);
    clip.xy += seen.at * em;
    // Drawn as standing before the copy it is beside, which never hides it.
    float pulled_along = max(along - row.pen_pulled_and_curves.y, view.near * 1.0001);
    seen.nearness = (1.0 / pulled_along - 1.0 / view.far) / (1.0 / view.near - 1.0 / view.far);
    float4 pulled = float4(at.xyz - view.forward * (along - pulled_along), 1.0);
    clip.z = (1.0 - dot(pulled, view.clip_columns[2]) / dot(pulled, view.clip_columns[3])) * clip.w;
    seen.position = clip;
    return seen;
}}
"""

#: How much of a pixel a character's outline or a plate covers.
LABEL_COVERAGE_SLANG = f"""
// Rows across a pixel that the curves are counted along.
static const int ROWS_ACROSS_A_PIXEL = 8;

// How much of the pixel reaching `pixel` about `at` the outline of `count` curves from `first`
// covers.
float outline_coverage(float2 at, float2 pixel, int first, int count) {{
    float crossed[ROWS_ACROSS_A_PIXEL];
    for (int row = 0; row < ROWS_ACROSS_A_PIXEL; row++) crossed[row] = 0.0;
    for (int index = first; index < first + count; index++) {{
        int texel = index * 2;
        float4 ends = curve_texel(texel);
        float lowest = min(ends.y, ends.w);
        float highest = max(ends.y, ends.w);
        if (highest <= at.y - 0.5 * pixel.y || lowest >= at.y + 0.5 * pixel.y) continue;
        float2 middle = curve_texel(texel + 1).xy;
        // Past the pixel's right side the curve covers none of it.
        if (min(min(ends.x, ends.z), middle.x) >= at.x + 0.5 * pixel.x) continue;
        float climbs = ends.w > ends.y ? 1.0 : -1.0;
        float rise = middle.y - ends.y;
        float bend = ends.y - 2.0 * middle.y + ends.w;
        for (int row = 0; row < ROWS_ACROSS_A_PIXEL; row++) {{
            float y = at.y + ((float(row) + 0.5) / float(ROWS_ACROSS_A_PIXEL) - 0.5) * pixel.y;
            if ((ends.y > y) == (ends.w > y)) continue;
            // The one share of the way along the curve it crosses the row at.
            float risen = y - ends.y;
            float root = sqrt(max(rise * rise + bend * risen, 0.0));
            float share = saturate(risen / (rise + climbs * root));
            float x = lerp(lerp(ends.x, middle.x, share), lerp(middle.x, ends.z, share), share);
            crossed[row] += climbs * saturate((at.x - x) / pixel.x + 0.5);
        }}
    }}
    float covered = 0.0;
    for (int row = 0; row < ROWS_ACROSS_A_PIXEL; row++) covered += saturate(abs(crossed[row]));
    return covered / float(ROWS_ACROSS_A_PIXEL);
}}

// How much of the pixel the plate filling `box` covers.
float plate_coverage(float2 at, float2 pixel, float4 box) {{
    float2 past = abs(at - 0.5 * (box.xy + box.zw)) - 0.5 * (box.zw - box.xy) + {PLATE_CORNER!r};
    float outside = length(max(past, 0.0)) + min(max(past.x, past.y), 0.0) - {PLATE_CORNER!r};
    return saturate(0.5 - outside / pixel.y);
}}
"""

LABEL_FRAGMENT_SLANG = f"""
{_PUSH_CONSTANTS_SLANG}

[[vk::binding(0, 0)]] Sampler2D {CURVES_BINDING};
float4 curve_texel(int texel) {{
    return {CURVES_BINDING}.Load(int3(texel % {CURVES_WIDTH}, texel / {CURVES_WIDTH}, 0));
}}
THE_SCENE_NEARNESS_READ
{LABEL_COVERAGE_SLANG}
// Whether the picture takes light rather than the display's encoded values.
static const bool SCENE_LINEAR = THE_SCENE_LINEAR;

// What of the pixel the label covers, premultiplied, for the blend to lay over the picture.
float4 label_over(Seen seen) {{
    if (scene_stands_before(seen)) discard;
    int count = int(seen.pen_and_curves.z);
    if (count == 0) {{
        float plate = plate_coverage(seen.at, seen.pixel, seen.box) * 0.7;
        return float4(float3(SCENE_LINEAR ? 0.004 : 0.05) * plate, plate);
    }}
    float2 from_the_pen = float2(seen.at.x - seen.pen_and_curves.x, seen.at.y - THE_BASELINE);
    float covered = outline_coverage(from_the_pen, seen.pixel, int(seen.pen_and_curves.y), count);
    if (covered <= 0.0) discard;
    return float4(covered, covered, covered, covered);
}}
THE_ENTRY_POINT
"""

#: The stage camera's pictures hide a label where the scene is nearer, as its depth pass found.
_HIDDEN_BY_THE_NEARNESS = f"""
[[vk::binding(1, 0)]] Sampler2D {SCENE_NEARNESS_BINDING};
bool scene_stands_before(Seen seen) {{
    // The scene may be drawn smaller than the picture the label is laid over.
    uint width, height;
    {SCENE_NEARNESS_BINDING}.GetDimensions(width, height);
    int2 at = int2(seen.position.xy / view.picture * float2(float(width), float(height)));
    return {SCENE_NEARNESS_BINDING}.Load(int3(at, 0)).r > seen.nearness;
}}
"""
#: The editor view's hides it by its depth attachment.
_HIDDEN_BY_THE_DEPTH_TEST = "bool scene_stands_before(Seen seen) { return false; }"

_PICTURE_ENTRY_POINT = "float4 main(Seen seen) : SV_Target0 { return label_over(seen); }"
#: A label takes the video it covers out of the video mask.
_PICTURE_AND_VIDEO_MASK_ENTRY_POINT = """
struct PictureAndVideoMask {
    float4 picture : SV_Target0;
    float4 video_mask : SV_Target1;
};
PictureAndVideoMask main(Seen seen) {
    PictureAndVideoMask drawn;
    drawn.picture = label_over(seen);
    drawn.video_mask = float4(0.0, 0.0, 0.0, drawn.picture.a);
    return drawn;
}
"""


@dataclass(frozen=True)
class Glyphs:
    """The outlines labels are drawn with, in ems, as `GLYPHS_FILE` holds them."""

    index_of: "dict[str, int]"
    advances: "numpy.ndarray"
    boxes: "numpy.ndarray"
    first_curves: "numpy.ndarray"
    curve_counts: "numpy.ndarray"
    curves: "numpy.ndarray"
    capital_height: float

    @property
    def baseline(self) -> float:
        """How far over the place a label stands at its text's baseline is."""
        return PLATE_OVER_THE_COPY + PLATE_REACH_UP

    def texels(self) -> "tuple[bytes, int]":
        """The curves' texture's texels, row after row, and how many rows they are."""
        rows = -(-2 * len(self.curves) // CURVES_WIDTH)
        texels = numpy.zeros((rows * CURVES_WIDTH, 4), dtype="<f4")
        texels[0 : 2 * len(self.curves) : 2] = self.curves[:, [0, 1, 4, 5]]
        texels[1 : 2 * len(self.curves) : 2, :2] = self.curves[:, 2:4]
        return texels.tobytes(), rows


@cache
def label_glyphs() -> Glyphs:
    with numpy.load(GLYPHS_FILE) as held:
        return Glyphs(
            {chr(character): index for index, character in enumerate(held["characters"].tolist())},
            held["advances"],
            held["boxes"],
            held["first_curves"],
            held["curve_counts"],
            held["curves"],
            float(held["capital_height"]),
        )


def text_drawn(label: str) -> str:
    """`label` as one line: its runs of white space as one space each, its marks joined to their
    letters, and an ellipsis in place of what is past `MOST_CHARACTERS_OF_A_LABEL`."""
    line = unicodedata.normalize("NFC", " ".join(label.split()))
    return line if len(line) <= MOST_CHARACTERS_OF_A_LABEL else line[: MOST_CHARACTERS_OF_A_LABEL - 1].rstrip() + "…"


def laid_out(label: str) -> "numpy.ndarray":
    """The rows of `label`'s plate and then its characters, without where the label stands: the
    last eight floats of each, as `LABEL_INPUT` reads them. None for a label with no text."""
    glyphs, text = label_glyphs(), text_drawn(label)
    if not text:
        return numpy.zeros((0, 8), dtype="<f4")
    drawn = numpy.array([glyphs.index_of.get(character, 0) for character in text])
    advances = glyphs.advances[drawn]
    across = float(advances.sum())
    pens = numpy.concatenate([[0.0], numpy.cumsum(advances)[:-1]]) - across / 2.0
    rows = numpy.zeros((1 + len(drawn), 8), dtype="<f4")
    half = across / 2.0 + PLATE_REACH_ACROSS
    top = glyphs.baseline + glyphs.capital_height + PLATE_REACH_UP
    rows[0, 0:4] = (-half, PLATE_OVER_THE_COPY, half, top)
    rows[1:, 0:4] = glyphs.boxes[drawn]
    rows[1:, [0, 2]] += pens[:, None]
    rows[1:, [1, 3]] += glyphs.baseline
    rows[1:, 4] = pens
    rows[1:, 6], rows[1:, 7] = glyphs.first_curves[drawn], glyphs.curve_counts[drawn]
    # A space has no outline, and a row of no curves is a plate.
    return rows[numpy.concatenate([[True], glyphs.curve_counts[drawn] > 0])]


@dataclass(frozen=True)
class LabeledCopies:
    """The labels of a picture: each one's text, where it stands, its text's size and how far
    before that place it is drawn as standing."""

    texts: "list[str]"
    at: "numpy.ndarray"
    sizes: "numpy.ndarray"
    pulled: "numpy.ndarray"


def labels_beside(
    copies: ObjectCopies, box: "tuple[Sequence[float], Sequence[float]]", up_axis: int
) -> LabeledCopies:
    """Each label of `copies`, standing over the middle of the top of its copy of the object
    filling `box`, its lowest and highest corners, where `up_axis` runs up."""
    texts = copies.labels[: copies.count]
    labeled = [index for index, text in enumerate(texts) if text]
    values = numpy.frombuffer(copies.numbers, dtype="<f4").reshape(copies.count, NUMBERS_PER_COPY)[labeled]
    sides = numpy.array(box, dtype=numpy.float64) * values[:, None, 3:6]
    lowest, highest = sides.min(axis=1), sides.max(axis=1)
    at = (lowest + highest) / 2.0
    at[:, up_axis] = highest[:, up_axis]
    return LabeledCopies(
        [texts[index] for index in labeled],
        at + values[:, 0:3],
        numpy.full(len(labeled), copies.label_size),
        numpy.linalg.norm(highest - lowest, axis=1) / 2.0,
    )


def label_push_constants(view: Any, extent: "tuple[int, int]") -> bytes:
    """The block the labels read for a picture of `extent` drawn through `view`."""
    clip_columns, eye, forward, near, far, _ = view
    return struct.pack(
        LABEL_PUSH_CONSTANT_FORMAT,
        *clip_columns,
        *forward,
        sum(along * at for along, at in zip(forward, eye)),
        near,
        far,
        *extent,
    )


class _RowsOfAPicture:
    """The rows one picture's labels are drawn from, written only when they change."""

    def __init__(self) -> None:
        self.buffer: Any = None
        self.count = 0
        self._written = b""

    def write(self, gpu: Any, rows: "numpy.ndarray") -> None:
        # A picture that has drawn labels goes on drawing them, so its passes stay as they are
        # while labels come and go: with none, it draws one of no size.
        data = rows.tobytes() if len(rows) else bytes(4 * FLOATS_PER_ROW)
        self.count = max(len(rows), 1)
        if self.buffer is None or self.buffer.byte_size < len(data):
            # Room for twice what is needed, as labels come and go; the engine frees the one let
            # go of once no draw reads it.
            self.buffer = gpu.create_geometry_buffer(data, ["vertex"], 2 * len(data))
        elif data != self._written:
            self.buffer.write(data)
        self._written = data


class SceneLabels:
    """The labels of a Scene Render's instanced copies, laid over each of its pictures."""

    #: The pictures labels are laid over, each seen from an eye of its own.
    STAGE_CAMERA = "stage camera"
    EDITOR_VIEW = "editor view"

    def __init__(self, gpu: Any) -> None:
        def kernel(label: str, formats: "list[str]", in_the_editor: bool = False, linear: bool = False) -> Any:
            return gpu.create_graphics_kernel(
                color_attachment_formats=formats,
                color_blend=COLOR_BLEND,
                vertex_source=LABEL_VERTEX_SLANG,
                fragment_source=LABEL_FRAGMENT_SLANG.replace("THE_BASELINE", repr(label_glyphs().baseline))
                .replace("THE_SCENE_NEARNESS_READ", _HIDDEN_BY_THE_DEPTH_TEST if in_the_editor else _HIDDEN_BY_THE_NEARNESS)
                .replace("THE_SCENE_LINEAR", "true" if linear else "false")
                .replace("THE_ENTRY_POINT", _PICTURE_AND_VIDEO_MASK_ENTRY_POINT if linear else _PICTURE_ENTRY_POINT),
                vertex_input=[LABEL_INPUT],
                push_constant_size=struct.calcsize(LABEL_PUSH_CONSTANT_FORMAT),
                label=label,
                **({"depth_test": "greater", "depth_write": False} if in_the_editor else {}),
            )

        self._picture = kernel("scene-render-labels", [RENDER_TEXTURE_FORMAT])
        self._linear = kernel("scene-render-labels-scene-linear", [SCENE_LINEAR_FORMAT, VIDEO_MASK_FORMAT], linear=True)
        self._editor = kernel("scene-render-labels-editor-view", [RENDER_TEXTURE_FORMAT], in_the_editor=True)
        self._curves: Any = None
        self._layouts: "OrderedDict[str, numpy.ndarray]" = OrderedDict()
        self._labels: "list[LabeledCopies]" = []
        self._rows: "dict[str, _RowsOfAPicture]" = {}
        self._warned_past_the_most = False

    def take_up(self, textures: Any, added: "Sequence[AddedObject]", copies: "Sequence[ObjectCopies]") -> None:
        """Lay the labels of `copies`, each those of the instanced object of `added` it names,
        over the pictures drawn from now on, where `textures` lays the objects out."""
        self._labels = []
        labeled = {each.name: each for each in copies if any(each.labels)}
        if not labeled:
            return
        names = [object_.name for object_ in added if object_.instanced and object_.part is None]
        for name, box in zip(names, textures.instanced_boxes):
            each = labeled.get(name)
            if each is not None and box is not None:
                self._labels.append(labels_beside(each, box, 2 if textures.z_up else 1))

    def _layout(self, label: str) -> "numpy.ndarray":
        held = self._layouts.pop(label, None)
        self._layouts[label] = laid_out(label) if held is None else held
        if len(self._layouts) > _LAYOUTS_KEPT:
            self._layouts.popitem(last=False)
        return self._layouts[label]

    def _rows_seen(self, forward: "Sequence[float]") -> "numpy.ndarray":
        """The rows of every label, the farthest along `forward` first, so a nearer label lies over
        one behind it."""
        layouts = [self._layout(text) for each in self._labels for text in each.texts]
        if not layouts:
            return numpy.zeros((0, FLOATS_PER_ROW), dtype="<f4")
        at = numpy.concatenate([each.at for each in self._labels])
        sizes = numpy.concatenate([each.sizes for each in self._labels])
        pulled = numpy.concatenate([each.pulled for each in self._labels])
        order = numpy.argsort(-(at @ numpy.asarray(forward, dtype=numpy.float64)), kind="stable")
        lengths = numpy.array([len(layouts[index]) for index in order])
        # Of more than are drawn, the nearest are.
        left_out = int(numpy.searchsorted(-numpy.cumsum(lengths[::-1])[::-1], -MOST_ROWS))
        if left_out and not self._warned_past_the_most:
            self._warned_past_the_most = True
            log.warning(
                f"Scene Render draws the nearest labels of its scene up to {MOST_ROWS:,} characters in all"
            )
        order, lengths = order[left_out:], lengths[left_out:]
        if not len(order):
            return numpy.zeros((0, FLOATS_PER_ROW), dtype="<f4")
        of_label = numpy.repeat(order, lengths)
        rows = numpy.empty((len(of_label), FLOATS_PER_ROW), dtype="<f4")
        rows[:, 0:3], rows[:, 3] = at[of_label], sizes[of_label]
        rows[:, 4:] = numpy.concatenate([layouts[index] for index in order])
        rows[:, 9] = pulled[of_label]
        return rows

    def _curves_held(self, gpu: Any) -> Any:
        if self._curves is None:
            texels, rows = label_glyphs().texels()
            held = gpu.acquire_texture(
                CURVES_WIDTH, rows, CURVES_FORMAT, COPIED_INTO_AND_SAMPLED_USAGE, stays_in_the_node=True
            )
            try:
                TexelsCopiedInOnTheGpu().fill(gpu, held, texels, numpy.float32)
            except BaseException:
                held.close()
                raise
            self._curves = held
        return self._curves

    def _drawn(self, gpu: Any, picture: str, view: Any) -> "dict[str, Any] | None":
        """What a draw of the labels over `picture`, seen through `view`, takes beside its targets
        and push constants; `None` for a picture that has never had one."""
        if not any(each.texts for each in self._labels) and picture not in self._rows:
            return None
        rows = self._rows.setdefault(picture, _RowsOfAPicture())
        rows.write(gpu, self._rows_seen(view[2]))
        return {
            "bindings": {CURVES_BINDING: self._curves_held(gpu)},
            "vertex_buffers": [rows.buffer],
            "vertex_count": _CORNERS_OF_A_BOX,
        }

    def let_go_of(self, picture: str) -> None:
        """Hold the rows of `picture` no more, as it is drawn no more."""
        self._rows.pop(picture, None)

    def _counts(self, picture: str) -> Counts:
        """How many rows a draw of `picture`'s labels draws, which may change from frame to frame."""
        return Counts({"instance_count": self._rows[picture].count, "first_instance": 0})

    def passes(
        self, gpu: Any, view: Any, extent: "tuple[int, int]", render_area: Any, nearness: Any, render: Any,
        scene_linear: Any, video_mask: Any, camera: str = STAGE_CAMERA,
    ) -> "list[FramePass]":
        """The passes laying the labels over the `render` of `camera`, and over its `scene_linear`
        and its `video_mask`, each of `render_area`, seen through `view` at `extent` where the
        scene is as near as `nearness` says."""
        drawn = self._drawn(gpu, camera, view)
        if drawn is None:
            return []
        drawn["bindings"][SCENE_NEARNESS_BINDING] = nearness
        drawn.update(extent=render_area, push_constants=PerFrame(label_push_constants(view, extent)))
        return [
            FramePass(LABELS_TIMING, kernel, {**drawn, "draw_counts": self._counts(camera), "color_targets": targets, "keep": targets})
            for kernel, targets in ((self._picture, [render]), (self._linear, [scene_linear, video_mask]))
        ]

    def editor_view_passes(self, gpu: Any, view: Any, extent: "tuple[int, int]", picture: Any, depth: Any, render_area: Any) -> "list[FramePass]":
        """The pass laying the labels over the editor's `picture` of `extent`, each frame's `render_area`,
        whose scene drew `depth`."""
        drawn = self._drawn(gpu, self.EDITOR_VIEW, view)
        if drawn is None:
            return []
        return [
            FramePass(
                LABELS_TIMING,
                self._editor,
                {
                    **drawn,
                    "draw_counts": self._counts(self.EDITOR_VIEW),
                    "extent": render_area,
                    "push_constants": PerFrame(label_push_constants(view, extent)),
                    "color_targets": [picture],
                    "depth_target": depth,
                    "keep": [picture, depth],
                },
            )
        ]
