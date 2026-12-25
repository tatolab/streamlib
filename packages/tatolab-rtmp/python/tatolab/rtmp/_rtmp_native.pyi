# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-rtmp`, as the wheel's Python sees it.

Hand-written and gated against the compiled module by stubtest. The engine never calls anything
here.
"""

from typing import Literal, final

# pyo3 builds this from what the module registers, so the stub carries it too.
__all__ = ["AacConfiguration", "LiveStreamPublisher", "RtmpIngestAddress"]

@final
class RtmpIngestAddress:
    """Where a live stream is sent."""

    def __new__(cls, server_url: str, stream_key: str) -> RtmpIngestAddress:
        """Refuses an address nothing can be sent to, saying why."""

    @property
    def host(self) -> str: ...

@final
class AacConfiguration:
    """The configuration a track of AAC is decoded with."""

    def __new__(
        cls, audio_specific_config: bytes, sample_rate: int, channel_count: int
    ) -> AacConfiguration: ...

@final
class LiveStreamPublisher:
    """One live stream, kept going by a thread of its own until it is closed."""

    def __new__(
        cls, address: RtmpIngestAddress, *, video: bool, audio: bool
    ) -> LiveStreamPublisher: ...
    def publish_picture(self, access_unit: bytes, timestamp_ns: int, keyframe: bool) -> None:
        """Queue one H.264 access unit in Annex B form."""

    def publish_sound(
        self, access_unit: bytes, timestamp_ns: int, configuration: AacConfiguration
    ) -> None:
        """Queue one AAC access unit with no ADTS header."""

    @property
    def not_live_because(self) -> str | None:
        """Why the live stream failed to open or was cut, until the server takes it again."""

    def take_notices(self) -> list[tuple[Literal["info", "warn"], str]]:
        """What the publisher did since the last call, as `(level, message)`."""

    @property
    def is_live(self) -> bool: ...
    @property
    def media_sent(self) -> tuple[int, int]:
        """The pictures and the sounds sent so far."""

    def close(self) -> None:
        """End the live stream, telling the server so."""
