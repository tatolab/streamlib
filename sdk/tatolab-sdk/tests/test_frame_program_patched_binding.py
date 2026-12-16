# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A frame program's draw takes patched bytes as a uniform-buffer binding, as the protocol types
`FrameProgramDeclaration.draw` and `FrameProgramDeclaration.patched`; pyright holds the typed
call below to them."""

from __future__ import annotations

from typing import Any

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


class RecordingDeclaration:
    """Stands in for a declaration: records what `patched` makes and what `draw` takes."""

    def __init__(self) -> None:
        self.drawn: "list[dict[str, Any]]" = []

    def patched(self, data: bytes, value: Any, at: "list[int]") -> "tuple[bytes, Any, list[int]]":
        return (data, value, at)

    def draw(self, kernel: Any, **arguments: Any) -> None:
        self.drawn.append({"kernel": kernel, **arguments})


def test_a_draw_takes_patched_bytes_as_a_uniform_buffer_binding():
    declaration, kernel, eye = RecordingDeclaration(), object(), object()

    draw_with_the_eye_patched_in(declaration, kernel, eye)  # pyright: ignore[reportArgumentType]

    (drawn,) = declaration.drawn
    assert drawn["bindings"] == {"pixelCB": (bytes(544), eye, [16, 288])}
