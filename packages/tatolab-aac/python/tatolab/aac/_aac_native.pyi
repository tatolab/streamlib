# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-aac`, as the wheel's Python sees it.

Hand-written and gated against the compiled module by stubtest. The engine never calls anything
here.
"""

from collections.abc import Buffer
from typing import final

# pyo3 builds this from what the module registers, so the stub carries it too.
__all__ = ["AudioWindowToAacAccessUnitEncoder"]

@final
class AudioWindowToAacAccessUnitEncoder:
    """Encodes windows of 1024 samples at 48 kHz into AAC-LC access units."""

    def __new__(cls, bitrate_bps: int) -> AudioWindowToAacAccessUnitEncoder: ...
    def encode_one_window(
        self, interleaved_samples: Buffer, channels: int, timestamp_ns: int
    ) -> list[tuple[bytes, int]]:
        """Every access unit one window of interleaved samples completes, as
        `(bytes, timestamp_ns)`."""

    def take_stream_facts_owed_to_the_port(self) -> tuple[int, str] | None:
        """The channel count and hex-encoded `AudioSpecificConfig` a new encoder owes the output
        port, once."""

    @property
    def access_units_encoded(self) -> int: ...
