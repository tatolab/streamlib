# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A project that sends a port to a relay and reads it back there, through gateway nodes.

One gateway publishes the counting source's records as a track of its
broadcast; the track reaches its send through a graph variable. A second
gateway, its own connection to the same relay, reads that track with
`MoqTrackReceive` into a sink. Nothing joins the two halves but the relay.
`STREAMLIB_FIXTURE_RELAY_URL`, in the environment the project compiles in, names it.
"""

import os

from moq_gateway_nodes import CountingRecordsSource, ReportsEachRecordReceivedSink
from tatolab.moq import MoqGateway, MoqTrack, MoqTrackReceive, MoqTrackSend
from tatolab.sdk import GetVariable, SetVariable, CompBuilder, graph_generator

FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE = "STREAMLIB_FIXTURE_RELAY_URL"
SENDING_BROADCAST = "suite-gateway-sender"
RECEIVING_BROADCAST = "suite-gateway-receiver"
COUNT_TRACK = "counts"
#: The name a test renames `count_track`'s track to while the project plays.
RENAMED_COUNT_TRACK = "recounts"


@graph_generator
def counting_records_sent_to_the_relay_and_read_back(comp_builder: CompBuilder) -> None:
    relay_url = os.environ[FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE]
    source = comp_builder.add(CountingRecordsSource, name="counts")
    sending_gateway = comp_builder.add(
        MoqGateway,
        name="sending_gateway",
        input_values={"kind": "moq-relay", "relay_url": relay_url, "broadcast": SENDING_BROADCAST},
    )
    count_track = comp_builder.add(MoqTrack, name="count_track", input_values={"track": COUNT_TRACK})
    comp_builder.connect(sending_gateway.output("connection"), count_track.input("gateway"))
    set_the_track = comp_builder.add(SetVariable, input_values={"variable": "count_track"})
    comp_builder.connect(count_track.output("connection"), set_the_track.input("value"))
    get_the_track = comp_builder.add(GetVariable, input_values={"variable": "count_track"})
    send = comp_builder.add(MoqTrackSend, name="send")
    comp_builder.connect(get_the_track.output("value"), send.input("track"))
    receiving_gateway = comp_builder.add(
        MoqGateway,
        name="receiving_gateway",
        input_values={"kind": "moq-relay", "relay_url": relay_url, "broadcast": RECEIVING_BROADCAST},
    )
    receive = comp_builder.add(
        MoqTrackReceive,
        name="receive",
        input_values={"broadcast": f"{SENDING_BROADCAST}.hang", "track": COUNT_TRACK},
    )
    comp_builder.connect(receiving_gateway.output("connection"), receive.input("gateway"))
    sink = comp_builder.add(ReportsEachRecordReceivedSink, name="sink")

    comp_builder.connect(source.output("records_to_downstream"), send.input("content"))
    comp_builder.connect(receive.output("content"), sink.input("records_from_upstream"))


#: The receive node of `a_receive_reading_the_count_track_alone`, its `content` linked to nothing.
UNLINKED_RECEIVE = "receive_alone"


@graph_generator
def a_receive_reading_the_count_track_alone(comp_builder: CompBuilder) -> None:
    relay_url = os.environ[FIXTURE_RELAY_URL_ENVIRONMENT_VARIABLE]
    receiving_gateway = comp_builder.add(
        MoqGateway,
        name="receiving_gateway",
        input_values={"kind": "moq-relay", "relay_url": relay_url, "broadcast": RECEIVING_BROADCAST},
    )
    receive = comp_builder.add(
        MoqTrackReceive,
        name=UNLINKED_RECEIVE,
        input_values={"broadcast": f"{SENDING_BROADCAST}.hang", "track": COUNT_TRACK},
    )
    comp_builder.connect(receiving_gateway.output("connection"), receive.input("gateway"))
