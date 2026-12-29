# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A value read with `read_message()` keeps the stamp its writer gave it.

A String travels as its stored form and a value of a named type as the bytes it packs, so each
is written and read by its own path. The pins are bound as a helper binds them, on real links.
"""

from __future__ import annotations

import os
from collections.abc import Iterator
from dataclasses import dataclass
from typing import Any

import pytest

from tatolab.runtime import _engine
from tatolab.runtime._class_node_bound_pins import bind_the_pins_of_a_class_node
from tatolab.runtime._node_the_wheel_hosts import link_input_data_reader_of, link_output_data_writer_of
from tatolab.sdk import InputPin, OutputPin, node
from tatolab.sdk._named_pin_type_declaration import named_pin_type

pytestmark = pytest.mark.usefixtures(
    "private_iceoryx2_domain_for_this_test_process",
    "log_records_this_process_sends_its_stand_in_parent",
)

FRAME_STAMP_NS = 1_700_000_000


@named_pin_type(description="How many faces a picture shows.")
@dataclass(frozen=True)
class FacesCounted:
    how_many: int

    def to_bytes(self) -> bytes:
        return self.how_many.to_bytes(4, "little")

    @classmethod
    def from_bytes(cls, payload: bytes) -> FacesCounted:
        return cls(int.from_bytes(payload, "little"))


@node(execution="manual")
def SaysWhatItFound(*, caption_out: OutputPin[str], faces_out: OutputPin[FacesCounted]) -> None:
    """Writes a String and a value of a named type."""


@node(execution="manual")
def ReadsWhatWasFound(*, caption_in: InputPin[str], faces_in: InputPin[FacesCounted]) -> None:
    """Reads a String and a value of a named type."""


@pytest.fixture
def linked_pins(request: pytest.FixtureRequest) -> Iterator[dict[str, Any]]:
    """The pins of a `SaysWhatItFound` wired into a `ReadsWhatWasFound`, by name."""
    unique = f"stampedvalue{os.getpid()}_{abs(hash(request.node.name))}"
    notify = f"{unique}_dest/notify"
    writer = _engine.open_node_link_data_access_for_helper_process()
    reader = _engine.open_node_link_data_access_for_helper_process()
    for kind in ("caption", "faces"):
        channel = f"{unique}/{kind}"
        reader.wire_input_link(
            f"{kind}_in", channel, channel, notify, "read_next_in_order", 8, 8, 2, 2, f"L-{kind}"
        )
        writer.wire_output_link(f"{kind}_out", channel, notify, 1024, 1 << 20, 8, 2, 2, f"L-{kind}")
    pins: dict[str, Any] = {}
    for node_function, access in ((SaysWhatItFound, writer), (ReadsWhatWasFound, reader)):
        context = _engine.open_runtime_context_full_access_for_helper_process(
            access, "runtime-under-test", node_function.__name__
        )
        pins |= bind_the_pins_of_a_class_node(
            node_function.members,
            link_data_access=access,
            inputs=link_input_data_reader_of(context),
            outputs=link_output_data_writer_of(context),
            node_id=node_function.__name__,
        )
    yield pins


@pytest.mark.parametrize(
    ("kind", "value"), [("caption", "two faces"), ("faces", FacesCounted(how_many=2))]
)
def test_a_value_arrives_with_the_stamp_it_was_written_with(
    linked_pins: dict[str, Any], kind: str, value: object
) -> None:
    linked_pins[f"{kind}_out"].write(value, timestamp_ns=FRAME_STAMP_NS)

    message = linked_pins[f"{kind}_in"].read_message()

    assert (message.payload, message.timestamp_ns) == (value, FRAME_STAMP_NS)
    assert linked_pins[f"{kind}_in"].read_message() is None


@pytest.mark.parametrize(
    ("kind", "value"), [("caption", "two faces"), ("faces", FacesCounted(how_many=2))]
)
def test_a_value_written_without_a_stamp_is_stamped_with_project_time(
    linked_pins: dict[str, Any], kind: str, value: object
) -> None:
    linked_pins[f"{kind}_out"].write(value)

    message = linked_pins[f"{kind}_in"].read_message()

    assert message.payload == value
    assert message.timestamp_ns > 0
