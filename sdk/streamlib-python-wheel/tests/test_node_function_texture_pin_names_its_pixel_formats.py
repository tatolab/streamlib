# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A Texture input pin hands the runtime the pixel formats it declares with each read, so an
8-bit pin is refused a float or linear picture as it arrives rather than reading it as display
colour; a pin declaring none, or reading another type, names none."""

from __future__ import annotations

from typing import Annotated, Any, cast

from tatolab.runtime._class_node_bound_pins import bind_the_pins_of_a_class_node
from tatolab.stream import (
    Audio,
    InputPin,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    node,
)


@node(execution="manual")
def Reader(
    *,
    display: InputPin[Annotated[Texture, TexturePixelFormats("rgba8_unorm", "bgra8_unorm"), StreamDelivery("newest")]],
    any_picture: InputPin[Annotated[Texture, StreamDelivery("newest")]],
    sound: InputPin[Annotated[Audio, StreamDelivery("ordered")]],
) -> None: ...


class InputsRecordingEachRead:
    def __init__(self) -> None:
        self.reads: "list[tuple[str, Any]]" = []

    def read(self, port: str, *, kinds: Any = None, pixel_formats: Any = None) -> Any:
        self.reads.append((port, pixel_formats))
        return None

    def read_message(self, port: str, *, kinds: Any = None, pixel_formats: Any = None) -> Any:
        self.reads.append((port, pixel_formats))
        return None


def test_each_texture_pin_names_the_formats_it_declares_with_its_read():
    inputs = InputsRecordingEachRead()
    pins: "dict[str, Any]" = cast(
        Any,
        bind_the_pins_of_a_class_node(
            Reader.members, link_data_access=cast(Any, None), inputs=cast(Any, inputs), outputs=cast(Any, None), node_id="reader-1"
        ),
    )
    pins["display"].read()
    pins["display"].read_message()
    pins["any_picture"].read()
    pins["sound"].read()

    assert inputs.reads == [
        ("display", ["rgba8_unorm", "bgra8_unorm"]),
        ("display", ["rgba8_unorm", "bgra8_unorm"]),
        ("any_picture", None),
        ("sound", None),
    ]
