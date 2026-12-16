# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame program's draw takes patched bytes as a uniform-buffer binding, as the protocol types
`FrameProgramDeclaration.draw` and `FrameProgramDeclaration.patched`: pyright holds the typed
call below to them."""

from __future__ import annotations

from tatolab.sdk import FrameProgramDeclaration, FrameProgramValue, GraphicsKernel


def draw_with_the_eye_patched_in(
    declaration: FrameProgramDeclaration, kernel: GraphicsKernel, eye: FrameProgramValue
) -> None:
    """A draw whose uniform buffer `pixelCB` is declared once with `eye` written into it at bytes
    16 and 288 every frame."""
    declaration.draw(
        kernel,
        bindings={"pixelCB": declaration.patched(bytes(544), eye, [16, 288])},
        color_targets=["target"],
        extent=(64, 32),
        vertex_count=3,
    )

