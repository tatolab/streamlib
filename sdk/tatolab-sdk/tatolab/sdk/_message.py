# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One message read off an input port, as an input pin's `read_message()` returns it."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Generic, TypeVar

__all__ = ["Message"]

_MessagePayload_co = TypeVar("_MessagePayload_co", covariant=True)


@dataclass(frozen=True)
class Message(Generic[_MessagePayload_co]):
    """One message read off an input port, with what the engine knows about it.

    `payload` is a `PortPayloadBorrow` of the bytes the producer wrote, or what
    `into.from_bytes` built from it. `timestamp_ns` is the producer's stamp. `starts_group` is the
    flag the producer wrote, so a reader can resume at a group's first message.
    `lost_since_last_read` counts the messages `inbound_link` lost between the
    previous message read from it and this one; each loss is counted once, and
    the cumulative count `graph` renders is never zeroed. `inbound_link` names
    the link the message arrived on, `{source node id}/{source output port}`, and is empty for
    a value no link brought: one the node's own process works out or its input is set to.
    """

    payload: _MessagePayload_co
    timestamp_ns: int
    starts_group: bool
    lost_since_last_read: int
    inbound_link: str
