# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
# pyright: reportUnnecessaryTypeIgnoreComment=true

"""What pyright takes as a frame program draw's binding, checked by pyright alone and never run.

Patched bytes are a binding a draw takes; a number is none of what a binding names, so the draw
binding one is refused. The refusal is expected through an ignore comment that this file makes an
error once it is unneeded: a binding type that accepts any object fails the check.
"""

from tatolab.sdk import FrameProgramDeclaration, FrameProgramPatchedBytes, GraphicsKernel


def a_draw_binding_patched_bytes(
    declaration: FrameProgramDeclaration, kernel: GraphicsKernel, patched: FrameProgramPatchedBytes
) -> None:
    declaration.draw(kernel, bindings={"pixelCB": patched}, color_targets=["target"], extent=(1, 1))


def a_draw_binding_a_number(declaration: FrameProgramDeclaration, kernel: GraphicsKernel) -> None:
    declaration.draw(
        kernel,
        bindings={"pixelCB": 42},  # pyright: ignore[reportArgumentType]
        color_targets=["target"],
        extent=(1, 1),
    )
