# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""RTMP publish for StreamLib: `RtmpPublisher`.

An extension wheel that links no engine crate. The node runs in its own node interpreter like
any other Python node, and is defined here so its type is `tatolab.rtmp:RtmpPublisher`. The
connection is this wheel's Rust, on a thread of its own, so a slow network never holds a frame up.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Annotated

from tatolab.sdk import (
    Description,
    EncodedAudio,
    EncodedCodecs,
    EncodedVideo,
    Input,
    InputPin,
    Label,
    Message,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    computed,
    log,
    node,
)
from tatolab.sdk.stream_facts import PacketsStreamFacts, PortStreamFacts

from . import _rtmp_native

__all__ = ["RtmpLiveStreamFailed", "RtmpPublisher", "ServerUrlNotSet", "StreamKeyNotSet"]

#: One live stream carries at most one video track and one audio track.
HIGHEST_TRACKS_IN_ONE_LIVE_STREAM = 2

#: The codec-string prefixes of H.264 with its parameter sets inline, and out of band. Either is
#: read for parameter sets at each keyframe.
H264_CODEC_STRING_PREFIXES = ("avc1.", "avc3.")
AAC_CODEC_STRING_PREFIX = "mp4a.40."


class ServerUrlNotSet(ValueError):
    """`server_url` is empty, and the live stream is sent to the server it names."""


class StreamKeyNotSet(ValueError):
    """`stream_key` is empty, and the server tells whose live stream it is by it."""


class RtmpLiveStreamFailed(RuntimeError):
    """The live stream did not open or was cut; it is tried again on its own."""


PublishedTracks = InputPin[
    Annotated[
        Annotated[EncodedVideo, EncodedCodecs("h264")]
        | Annotated[EncodedAudio, EncodedCodecs("aac")],
        StreamDelivery("ordered"),
        Description("H.264 video and AAC audio, one track per link"),
    ]
]
"""The `tracks` pin of the publisher: H.264 video or AAC audio, one track per inbound link."""


def aac_configuration_from_upstream_stream_facts(
    upstream_stream_facts: "PortStreamFacts | None", inbound_link: str
) -> "_rtmp_native.AacConfiguration | None":
    """The configuration of the AAC track `inbound_link` carries, or `None` when it carries H.264;
    refused by name when it carries anything else."""
    if not isinstance(upstream_stream_facts, PacketsStreamFacts):
        raise ValueError(
            f"RtmpPublisher: `{inbound_link}` states no codec. Connect an H264Encoder or an "
            f"AacEncoder output, or a node that states its port's stream facts."
        )
    codec = upstream_stream_facts.rfc6381_codec or ""
    if codec.startswith(H264_CODEC_STRING_PREFIXES):
        return None
    if not codec.startswith(AAC_CODEC_STRING_PREFIX):
        raise ValueError(
            f"RtmpPublisher: `{inbound_link}` carries codec {codec!r}, and RTMP carries H.264 "
            f"video and AAC audio. Encode it with an H264Encoder or an AacEncoder."
        )
    configuration_hex = upstream_stream_facts.codec_configuration_hex
    sample_rate = upstream_stream_facts.sample_rate
    channel_count = upstream_stream_facts.channel_count
    if not configuration_hex or sample_rate is None or channel_count is None:
        raise ValueError(
            f"RtmpPublisher: `{inbound_link}` carries AAC but does not state its configuration, "
            f"sample rate and channel count, which a server needs to play it."
        )
    return _rtmp_native.AacConfiguration(
        bytes.fromhex(configuration_hex), sample_rate, channel_count
    )


class _LiveStream:
    """One live stream to one address, fed from the `tracks` pin of the node running it."""

    def __init__(self, server_url: str, stream_key: str, inbound_links: "list[str]") -> None:
        if not server_url.strip():
            raise ServerUrlNotSet(
                "RtmpPublisher: `server_url` is not set; it takes the server URL the service "
                "gives for a live stream"
            )
        if not stream_key.strip():
            raise StreamKeyNotSet(
                "RtmpPublisher: `stream_key` is not set; it takes the stream key the service "
                "gives for a live stream"
            )
        if not inbound_links:
            raise ValueError(
                "RtmpPublisher: nothing is connected to `tracks`, so there is nothing to publish. "
                "Connect an H264Encoder or an AacEncoder output to it."
            )
        if len(inbound_links) > HIGHEST_TRACKS_IN_ONE_LIVE_STREAM:
            raise ValueError(
                f"RtmpPublisher: {len(inbound_links)} links feed `tracks` "
                f"({', '.join(sorted(inbound_links))}), and one live stream carries one video and "
                f"one audio track. Use one publisher per live stream."
            )
        self._address = _rtmp_native.RtmpIngestAddress(server_url, stream_key)
        self._inbound_links = inbound_links
        self._links_awaiting_a_group_start = set(inbound_links)
        self._link_by_medium: "dict[str, str]" = {}
        self._publisher: "_rtmp_native.LiveStreamPublisher | None" = None

    def publish(self, tracks: PublishedTracks, message: "Message[EncodedVideo | EncodedAudio]") -> None:
        """Queue `message` to be sent, unless its link waits for the start of a group."""
        inbound_link = message.inbound_link
        configuration = aac_configuration_from_upstream_stream_facts(
            tracks.upstream_stream_facts(inbound_link=inbound_link), inbound_link
        )
        self._claim_the_medium("video" if configuration is None else "audio", inbound_link)
        if message.lost_since_last_read:
            log.warn(
                f"RtmpPublisher: `{inbound_link}` lost {message.lost_since_last_read} messages; "
                f"it goes on where it can next be decoded"
            )
            self._links_awaiting_a_group_start.add(inbound_link)
        if inbound_link in self._links_awaiting_a_group_start:
            if not message.starts_group:
                return
            self._links_awaiting_a_group_start.discard(inbound_link)

        if self._publisher is None:
            carries_both = len(self._inbound_links) == HIGHEST_TRACKS_IN_ONE_LIVE_STREAM
            self._publisher = _rtmp_native.LiveStreamPublisher(
                self._address,
                video=carries_both or configuration is None,
                audio=carries_both or configuration is not None,
            )
        access_unit = bytes(message.payload.payload)
        if configuration is None:
            self._publisher.publish_picture(
                access_unit, message.timestamp_ns, message.starts_group
            )
        else:
            self._publisher.publish_sound(access_unit, message.timestamp_ns, configuration)

    def report(self) -> None:
        """Log what the live stream did since the last call, and raise what it failed with."""
        if self._publisher is None:
            return
        for level, message in self._publisher.take_notices():
            (log.warn if level == "warn" else log.info)(f"RtmpPublisher: {message}")
        failure = self._publisher.take_failure()
        if failure is not None:
            raise RtmpLiveStreamFailed(f"RtmpPublisher: {failure}")

    def close(self) -> None:
        """End the live stream, and say how much of it was sent."""
        if self._publisher is None:
            return
        self._publisher.close()
        pictures_sent, sounds_sent = self._publisher.media_sent
        log.info(
            "RtmpPublisher: live stream ended",
            pictures_sent=pictures_sent,
            sounds_sent=sounds_sent,
        )

    def _claim_the_medium(self, medium: str, inbound_link: str) -> None:
        claimed_by = self._link_by_medium.setdefault(medium, inbound_link)
        if claimed_by != inbound_link:
            raise ValueError(
                f"RtmpPublisher: `{inbound_link}` and `{claimed_by}` both carry {medium}, and one "
                f"live stream carries one {medium} track. Use one publisher per live stream."
            )


@node.meta(
    description=(
        "Sends a live stream to TikTok, YouTube, Twitch or any other RTMP server.\n\n"
        "Wire an `H264Encoder` and an `AacEncoder` into `tracks`, and give it the server URL and "
        "the stream key the service shows for a live stream. The stream starts with the first "
        "keyframe. When the connection drops, the node says so and dials again, waiting 1 to 15 "
        "seconds, and the stream goes on from the newest keyframe. When the network cannot keep up, "
        "waiting media is dropped so the stream stays live.\n\n"
        "A stream key lets anyone who has it stream to the account. One typed into `stream_key` "
        "is saved in the project; wire `stream_key` from a node that reads it from elsewhere to "
        "keep it out."
    ),
)
@node(paced_by_real_time=True)
def RtmpPublisher(
    *,
    server_url: Input[
        Annotated[
            str,
            Description(
                "The server URL the service gives, `rtmp://` or `rtmps://`. Until it is set the "
                "node shows `ServerUrlNotSet` and publishes nothing."
            ),
            Label("Server URL"),
        ]
    ] = Input(""),
    stream_key: Input[
        Annotated[
            str,
            Description(
                "The stream key the service gives. It lets anyone who has it stream to the "
                "account, and is saved in the project unless it is wired in."
            ),
        ]
    ] = Input(""),
    tracks: PublishedTracks,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Encoded video and audio in, one live stream out.

    `server_url` and `stream_key` are live: a new value starts a live stream at the new address,
    and the one before it ends.
    """
    # Read once, as the node is set up: the links are wired before it is.
    inbound_links = tracks.inbound_link_names()
    live_stream = computed(lambda: _LiveStream(server_url.get(), stream_key.get(), inbound_links))

    def publish_each_message(ctx: RuntimeContextLimitedAccess) -> None:
        del ctx
        publishing = live_stream.get()
        while (message := tracks.read_message()) is not None:
            publishing.publish(tracks, message)
        publishing.report()

    return publish_each_message
