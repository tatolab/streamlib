#!/usr/bin/env python3
# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
"""Write the outlines Scene Render draws labels with, from an Inter font file.

Each character's outline becomes quadratic curves that each only climb or only fall, so a row
across a glyph crosses each at most once, as the labels' shader counts them. Digits are Inter's
tabular ones, all as wide, so a label whose number changes keeps its width.

It writes `packages/tatolab-scene/python/tatolab/scene/label_glyphs.npz`, whose lengths are in ems:

- `characters`: the code point of each glyph, rising, the first 0 for the box drawn for a
  character the file does not hold;
- `advances`: how far each moves the pen on;
- `boxes`: each outline's left, bottom, right and top;
- `first_curves` and `curve_counts`: which curves draw each;
- `curves`: each curve's start, middle and end points, x then y;
- `capital_height`: how high a capital letter stands.

The outlines are Inter's, under the SIL Open Font License 1.1, which `packages/tatolab-scene`'s
third-party notices carry. It takes fonttools and numpy:

    python3 scripts/outline_label_glyphs.py path/to/Inter-Medium.otf
"""

import argparse
from pathlib import Path

import numpy
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.ttLib import TTFont

REPOSITORY = Path(__file__).resolve().parents[1]
GLYPHS = REPOSITORY / "packages" / "tatolab-scene" / "python" / "tatolab" / "scene" / "label_glyphs.npz"

#: The characters outlined, where the font holds them: Latin, Greek and Cyrillic letters with
#: their marks, punctuation, currency signs, arrows and common mathematical signs.
RANGES = (
    (0x20, 0x7E),
    (0xA0, 0x17F),
    (0x18F, 0x18F),
    (0x192, 0x192),
    (0x1A0, 0x1B0),
    (0x218, 0x21B),
    (0x370, 0x3FF),
    (0x400, 0x4FF),
    (0x1E00, 0x1EFF),
    (0x2010, 0x2044),
    (0x2070, 0x209F),
    (0x20A0, 0x20BF),
    (0x2100, 0x214F),
    (0x2190, 0x21FF),
    (0x2200, 0x22FF),
    (0x25A0, 0x25FF),
    (0x2713, 0x2717),
)
#: How far a quadratic curve may lie from the font's cubic one, in ems.
FARTHEST_FROM_THE_FONT = 1.0 / 4096.0

Point = tuple[float, float]
Curve = tuple[Point, Point, Point]


def between(start: Point, end: Point, share: float) -> Point:
    return (start[0] + (end[0] - start[0]) * share, start[1] + (end[1] - start[1]) * share)


def climbing_or_falling(curve: Curve) -> "list[Curve]":
    """`curve` cut where it turns from climbing to falling or back, leaving out what is level."""
    start, middle, end = curve
    if start[1] == middle[1] == end[1]:
        return []
    bend = start[1] - 2.0 * middle[1] + end[1]
    turns_at = (start[1] - middle[1]) / bend if bend else 0.0
    if not 1e-6 < turns_at < 1.0 - 1e-6:
        return [curve]
    first, last = between(start, middle, turns_at), between(middle, end, turns_at)
    # Level where it turns, so neither half reaches past the turn.
    turn = between(first, last, turns_at)
    return [
        half
        for half in ((start, (first[0], turn[1]), turn), (turn, (last[0], turn[1]), end))
        if numpy.float32(half[0][1]) != numpy.float32(half[2][1])
    ]


def curves_of(font: TTFont, name: str) -> "list[Curve]":
    """The outline of the glyph `name` as curves that each only climb or only fall, in ems."""
    em = font["head"].unitsPerEm
    glyphs = font.getGlyphSet()
    recording = DecomposingRecordingPen(glyphs)
    glyphs[name].draw(Cu2QuPen(recording, FARTHEST_FROM_THE_FONT * em, all_quadratic=True))
    curves: "list[Curve]" = []
    began = at = (0.0, 0.0)

    def draw(middle: Point, end: Point) -> None:
        nonlocal at
        start_em, middle_em, end_em = (
            (float(numpy.float32(x / em)), float(numpy.float32(y / em))) for x, y in (at, middle, end)
        )
        curves.extend(climbing_or_falling((start_em, middle_em, end_em)))
        at = end

    for command, points in recording.value:
        if command == "moveTo":
            began = at = points[0]
        elif command == "lineTo":
            draw(between(at, points[0], 0.5), points[0])
        elif command == "qCurveTo":
            *handles, last = points
            for handle, following in zip(handles, handles[1:]):
                draw(handle, between(handle, following, 0.5))
            draw(handles[-1], last)
        elif command == "closePath" and at != began:
            draw(between(at, began, 0.5), began)
    return curves


def tabular(font: TTFont) -> "dict[str, str]":
    """The glyph the font's `tnum` feature puts in place of each it changes."""
    table = font["GSUB"].table
    lookups = {
        index
        for record in table.FeatureList.FeatureRecord
        if record.FeatureTag == "tnum"
        for index in record.Feature.LookupListIndex
    }
    replaced: "dict[str, str]" = {}
    for index in sorted(lookups):
        for subtable in table.LookupList.Lookup[index].SubTable:
            replaced.update(getattr(getattr(subtable, "ExtSubTable", subtable), "mapping", {}))
    return replaced


def main() -> None:
    arguments = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    arguments.add_argument("font", type=Path, help="Inter's Medium weight, as an .otf or .ttf file")
    arguments.add_argument("--output", type=Path, default=GLYPHS)
    chosen = arguments.parse_args()
    font = TTFont(chosen.font)
    em, named, digits = font["head"].unitsPerEm, font.getBestCmap(), tabular(font)
    drawn = [(0, ".notdef")]
    for first, last in RANGES:
        for character in range(first, last + 1):
            if character in named:
                name = named[character]
                drawn.append((character, digits.get(name, name) if chr(character).isdigit() else name))
    advances, boxes, first_curves, counts, curves = [], [], [], [], []
    for _, name in drawn:
        outline = curves_of(font, name)
        points = numpy.array(outline, dtype="<f4").reshape(-1, 2)
        # A curve bent past its ends still stays within its three points.
        boxes.append([*points.min(axis=0), *points.max(axis=0)] if outline else [0.0] * 4)
        advances.append(font["hmtx"][name][0] / em)
        first_curves.append(len(curves))
        counts.append(len(outline))
        curves.extend(outline)
    numpy.savez_compressed(
        chosen.output,
        characters=numpy.array([character for character, _ in drawn], dtype="<u4"),
        advances=numpy.array(advances, dtype="<f4"),
        boxes=numpy.array(boxes, dtype="<f4"),
        first_curves=numpy.array(first_curves, dtype="<u4"),
        curve_counts=numpy.array(counts, dtype="<u4"),
        curves=numpy.array(curves, dtype="<f4").reshape(-1, 6),
        capital_height=numpy.float32(font["OS/2"].sCapHeight / em),
    )
    print(f"{len(drawn)} glyphs, {len(curves)} curves, {chosen.output.stat().st_size} bytes")


if __name__ == "__main__":
    main()
