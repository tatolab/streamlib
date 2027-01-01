# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""AAC encode for StreamLib: `AacEncoder`.

An extension wheel that links no engine crate. The node runs in its own node interpreter like
any other Python node, and is defined here so its type is `tatolab.aac:AacEncoder`.
"""

from __future__ import annotations

from typing import Annotated, Callable

import numpy

from tatolab.sdk import (
    Audio,
    AudioWindowContract,
    Description,
    EncodedAudio,
    EncodedCodecs,
    Input,
    InputPin,
    Label,
    NumberRange,
    OutputPin,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    computed,
    log,
    node,
)
from tatolab.sdk.stream_facts import PacketsStreamFacts

from . import _aac_native

__all__ = ["AacEncoder"]

AAC_SAMPLE_RATE_HZ = 48_000
#: Per-channel samples in one AAC-LC access unit.
SAMPLES_IN_ONE_ACCESS_UNIT = 1024
#: AAC-LC, as RFC 6381 spells it.
AAC_LC_RFC6381_CODEC_STRING = "mp4a.40.2"


@node.meta(
    description=(
        "Encodes audio to AAC-LC, the sound RTMP and MP4 carry.\n\n"
        "`audio` is resampled to 48 kHz and framed to 1024 samples in the source's own channel "
        "count, one to six; more is refused by name. `encoded_audio` publishes one bare access "
        "unit per message, with no ADTS header, each opening its own group and stamped with the "
        "instant of the first sample it decodes to. The port's stream facts carry `mp4a.40.2`, "
        "the rate, the channel count and the `AudioSpecificConfig`.\n\n"
        "The encoder runs a few windows behind its input, under a tenth of a second."
    ),
    conversion=True,
)
@node(scheduling="high")
def AacEncoder(
    *,
    bitrate_bps: Input[
        Annotated[
            int,
            NumberRange(minimum=32_000, maximum=512_000),
            Description("Target bitrate in bits per second, over all channels."),
            Label("Bitrate (bits/s)"),
        ]
    ] = Input(160_000),
    audio: InputPin[
        Annotated[
            Audio,
            StreamDelivery("ordered"),
            AudioWindowContract(
                sample_rate=AAC_SAMPLE_RATE_HZ,
                dtype="f32",
                window_size=SAMPLES_IN_ONE_ACCESS_UNIT,
                hop=SAMPLES_IN_ONE_ACCESS_UNIT,
            ),
            Description("Audio to encode, in the source's own channel count"),
        ]
    ],
    encoded_audio: OutputPin[
        Annotated[
            EncodedAudio,
            EncodedCodecs("aac"),
            Description("AAC-LC access units, one per message"),
        ]
    ],
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Audio windows in, AAC access units out.

    `bitrate_bps` is live: a new value starts a new encoder of it.
    """
    encoding = computed(lambda: _AacEncoding(bitrate_bps.get()))
    channel_count_refused: "int | None" = None

    def encode_each_window(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal channel_count_refused
        del frame_ctx
        encoder = encoding.get().native
        while (window := audio.read()) is not None:
            if window.channel_count == channel_count_refused:
                continue
            interleaved_samples = numpy.ascontiguousarray(numpy.from_dlpack(window).T)
            try:
                access_units = encoder.encode_one_window(
                    interleaved_samples.ravel(), window.channel_count, window.timestamp_ns
                )
            except ValueError:
                # Raised once for a channel count, not once a window.
                channel_count_refused = window.channel_count
                raise
            channel_count_refused = None
            owed = encoder.take_stream_facts_owed_to_the_port()
            if owed is not None:
                channel_count, codec_configuration_hex = owed
                encoded_audio.set_stream_facts(
                    PacketsStreamFacts(
                        rfc6381_codec=AAC_LC_RFC6381_CODEC_STRING,
                        sample_rate=AAC_SAMPLE_RATE_HZ,
                        channel_count=channel_count,
                        codec_configuration_hex=codec_configuration_hex,
                    )
                )
            for access_unit, timestamp_ns in access_units:
                encoded_audio.write(access_unit, timestamp_ns=timestamp_ns, starts_group=True)

    return encode_each_window


class _AacEncoding:
    """One encoder of a bitrate, which says how much it encoded when it is closed."""

    def __init__(self, bitrate_bps: int) -> None:
        self.native = _aac_native.AudioWindowToAacAccessUnitEncoder(bitrate_bps)

    def close(self) -> None:
        log.info(
            "AacEncoder: encoder closed", access_units_encoded=self.native.access_units_encoded
        )
