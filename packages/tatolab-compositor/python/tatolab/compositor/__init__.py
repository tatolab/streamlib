# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Video compositing nodes for Tatolab projects, built on the public compute-kernel surface."""

from .alpha_over_compositor import AlphaOverCompositor as AlphaOverCompositor
from .alpha_over_compositor import AlphaOverLayer as AlphaOverLayer
from .picture_switcher import PictureSwitcher as PictureSwitcher
from .picture_switcher import SwitchedPicture as SwitchedPicture

__all__ = [
    "AlphaOverCompositor",
    "AlphaOverLayer",
    "PictureSwitcher",
    "SwitchedPicture",
]
