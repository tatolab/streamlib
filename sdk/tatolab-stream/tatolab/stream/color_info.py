# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""An image's colour description: its H.273 axes, and the colour space it is in by name."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Literal

__all__ = ["ColorInfo"]

Primaries = Literal[
    "bt2020", "bt470_bg", "bt470_m", "bt709", "ebu3213", "film",
    "smpte170m", "smpte240m", "smpte428", "smpte431", "smpte432",
]
Transfer = Literal[
    "arib_std_b67", "bt1361", "bt2020_ten_bit", "bt2020_twelve_bit", "bt709",
    "gamma22", "gamma28", "linear", "log100", "log100_sqrt10", "smpte170m",
    "smpte2084", "smpte240m", "smpte428", "srgb", "xvycc",
]
Matrix = Literal[
    "bt2020_cl", "bt2020_ncl", "bt470_bg", "bt709", "chroma_cl", "chroma_ncl",
    "fcc", "ictcp", "identity", "smpte170m", "smpte2085", "smpte240m", "ycgco",
]
Range = Literal["full", "limited"]


@dataclass(frozen=True)
class ColorInfo:
    """H.273 / ITU-T VUI four-tuple, and the colour space by name. ``None`` means unspecified.

    ``space`` names the colour space a picture's pixels are in, as OCIO's ACES studio config
    names it: ``"ACEScg"``, ``"Linear Rec.709 (sRGB)"``, ``"sRGB - Display"``,
    ``"S-Log3 S-Gamut3.Cine"`` and the rest of that config's colour spaces. A picture written
    naming another raises, listing the names it can carry. An 8-bit RGB picture that names
    none, its transfer sRGB or unspecified, reads as ``"sRGB - Display"``. An input whose pixel
    formats are all 8-bit refuses a float picture, one in a linear colour space, or one in a
    colour space this runtime cannot name, as it arrives.
    """

    primaries: Primaries | None = None
    transfer: Transfer | None = None
    matrix: Matrix | None = None
    range: Range | None = None
    space: str | None = None
