# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per texture-ring scenario: a Python frame producer and its
consumer, each in a node interpreter of its own."""

from tatolab.sdk import CompBuilder, graph_generator
from texture_ring_producer_probes import (
    FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD,
    MINIMUM_INTERVAL_BETWEEN_HELD_FRAME_PUBLISHES_NS,
    RING_DEPTH,
    SLOTS_THE_RING_ROTATES_THROUGH_FOR_ONE_ORDERED_LINK,
    ClaimedFrameHoldingSink,
    PublishedFrameIdRecordingSink,
    PublishedFramePixelReadingSink,
    TextureRingPublishingVideoSource,
    UnclaimedFrameHoldingSink,
)


@graph_generator
def ring_rotation(comp_builder: CompBuilder) -> None:
    """One frame more than the ring rotates through with its one link, so the
    last one wraps onto the slot the first published from.

    The sink is here because an output port with no link refuses the write —
    a source alone is not a graph. It resolves nothing: frame 0's id is
    recycled by the wrap, and the sink's pixels are the other scenario's job.
    """
    source = comp_builder.add(
        TextureRingPublishingVideoSource,
        input_values={"frames_to_publish": SLOTS_THE_RING_ROTATES_THROUGH_FOR_ONE_ORDERED_LINK + 1},
    )
    sink = comp_builder.add(PublishedFrameIdRecordingSink)
    comp_builder.connect(
        source.output("frames_to_downstream"), sink.input("frames_from_upstream")
    )


@graph_generator
def published_frames_reach_a_downstream_consumer(comp_builder: CompBuilder) -> None:
    """Python source → Python sink, the direction nothing else covers.

    Exactly `RING_DEPTH` frames, so no slot is republished while the consumer
    may still be reading it — the ring's documented reuse would otherwise make
    the pixel assertion a race rather than a contract.
    """
    source = comp_builder.add(
        TextureRingPublishingVideoSource,
        input_values={"frames_to_publish": RING_DEPTH},
    )
    sink = comp_builder.add(PublishedFramePixelReadingSink)
    comp_builder.connect(
        source.output("frames_to_downstream"), sink.input("frames_from_upstream")
    )


def _add_a_source_holding_its_first_frame_downstream(
    comp_builder: CompBuilder, holding_sink_class: type
) -> None:
    source = comp_builder.add(
        TextureRingPublishingVideoSource,
        input_values={
            "frames_to_publish": FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD + 1,
            "minimum_interval_between_publishes_ns": (
                MINIMUM_INTERVAL_BETWEEN_HELD_FRAME_PUBLISHES_NS
            ),
        },
    )
    sink = comp_builder.add(holding_sink_class)
    comp_builder.connect(
        source.output("frames_to_downstream"), sink.input("frames_from_upstream")
    )


@graph_generator
def a_claimed_frame_holds_still(comp_builder: CompBuilder) -> None:
    """The consumer claims the first frame and holds it while the source
    publishes past the ring's whole rotation."""
    _add_a_source_holding_its_first_frame_downstream(comp_builder, ClaimedFrameHoldingSink)


@graph_generator
def an_unclaimed_frame_is_recycled(comp_builder: CompBuilder) -> None:
    """The same schedule with no claim: the first frame's slot is republished."""
    _add_a_source_holding_its_first_frame_downstream(comp_builder, UnclaimedFrameHoldingSink)


PROJECT_BY_SCENARIO = {
    "a_claimed_frame_holds_still": a_claimed_frame_holds_still,
    "an_unclaimed_frame_is_recycled": an_unclaimed_frame_is_recycled,
    "ring_rotation": ring_rotation,
    "published_frames_reach_a_downstream_consumer": (
        published_frames_reach_a_downstream_consumer
    ),
}

