# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What a performance recording's file holds, read back from Perfetto's trace format."""

from __future__ import annotations

import struct
from collections import Counter
from dataclasses import dataclass
from typing import Any

# The numbers Perfetto's trace format gives the fields a recording's packets hold.
PACKETS_OF_A_TRACE = 1
EVENT_OF_A_PACKET = 11
INTERNED_NAMES_OF_A_PACKET = 12
TRACK_OF_A_PACKET = 60
FACT_NAMES_INTERNED = 3
NUMBER_OF_A_TRACK_OR_NAME = 1
TEXT_OF_A_TRACK_OR_NAME = 2
FACTS_OF_AN_EVENT = 4
NAME_OF_A_FACT = 1
KIND_OF_AN_EVENT = 9
TRACK_OF_AN_EVENT = 11
A_SLICE_BEGINS = 1


def protobuf_fields_of(message: bytes) -> "dict[int, list[Any]]":
    """The varint, double and length-delimited fields of a protobuf message, each number's in order."""

    def varint_at(place: int) -> "tuple[int, int]":
        value = shift = 0
        while True:
            byte = message[place]
            value |= (byte & 0x7F) << shift
            place, shift = place + 1, shift + 7
            if not byte & 0x80:
                return value, place

    fields: "dict[int, list[Any]]" = {}
    place = 0
    while place < len(message):
        key, place = varint_at(place)
        if key & 7 == 1:
            fields.setdefault(key >> 3, []).append(struct.unpack_from("<d", message, place)[0])
            place += 8
            continue
        value, place = varint_at(place)
        if key & 7 == 2:
            fields.setdefault(key >> 3, []).append(message[place : place + value])
            place += value
        else:
            assert key & 7 == 0, f"the recording holds a field of wire type {key & 7}"
            fields.setdefault(key >> 3, []).append(value)
    return fields


@dataclass(frozen=True)
class RunsOnEachTrack:
    """How many slices begin on each track of a recording, by the track's name."""

    all_runs: "Counter[str]"
    #: Those carrying the tick they were for. A node run by each message as it arrives, such as one
    #: fed by a camera that does not drive the project's beat, has none.
    runs_on_a_tick: "Counter[str]"


def runs_on_each_track(recording: bytes) -> RunsOnEachTrack:
    """The slices of `recording`, counted on each track."""
    track_names: "dict[int, str]" = {}
    fact_names: "dict[int, str]" = {}
    all_runs: "Counter[str]" = Counter()
    runs_on_a_tick: "Counter[str]" = Counter()
    for packet in map(protobuf_fields_of, protobuf_fields_of(recording)[PACKETS_OF_A_TRACE]):
        for track in map(protobuf_fields_of, packet.get(TRACK_OF_A_PACKET, [])):
            track_names[track[NUMBER_OF_A_TRACK_OR_NAME][0]] = track[TEXT_OF_A_TRACK_OR_NAME][
                0
            ].decode()
        for interned in map(protobuf_fields_of, packet.get(INTERNED_NAMES_OF_A_PACKET, [])):
            for name in map(protobuf_fields_of, interned.get(FACT_NAMES_INTERNED, [])):
                fact_names[name[NUMBER_OF_A_TRACK_OR_NAME][0]] = name[TEXT_OF_A_TRACK_OR_NAME][
                    0
                ].decode()
        for event in map(protobuf_fields_of, packet.get(EVENT_OF_A_PACKET, [])):
            facts = {
                fact_names[protobuf_fields_of(fact)[NAME_OF_A_FACT][0]]
                for fact in event.get(FACTS_OF_AN_EVENT, [])
            }
            if event[KIND_OF_AN_EVENT] != [A_SLICE_BEGINS]:
                continue
            track_name = track_names[event[TRACK_OF_AN_EVENT][0]]
            all_runs[track_name] += 1
            if "tick" in facts:
                runs_on_a_tick[track_name] += 1
    return RunsOnEachTrack(all_runs=all_runs, runs_on_a_tick=runs_on_a_tick)
