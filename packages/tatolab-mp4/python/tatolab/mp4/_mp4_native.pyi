# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The native half of `tatolab-mp4`, as the wheel's Python sees it.

Hand-written and gated against the compiled module by stubtest. The engine
never calls anything here.
"""

from os import PathLike
from pathlib import Path
from typing import final

# pyo3 builds this from what the module registers, so the stub carries it too.
__all__ = ["Mp4TakeWriter"]

@final
class Mp4TakeWriter:
    """One take, written by a thread of its own until it is closed."""

    def __new__(cls, folder: str | PathLike[str], file_stem: str) -> Mp4TakeWriter:
        """A take in a new file of `folder`, which is made when the first keyframe comes."""

    def write_picture(
        self,
        codec: str,
        access_unit: bytes,
        timestamp_ns: int,
        *,
        keyframe: bool,
        wait_for_room: bool,
    ) -> None:
        """Hand over one access unit of `codec`, `"h264"` or `"h265"`, in Annex B form."""

    @property
    def trouble(self) -> str | None:
        """Why some or all of the show is not reaching the file now, if it is not."""

    @property
    def file_being_written(self) -> Path | None:
        """The file being written now, once the first keyframe came."""

    def take_notices(self) -> list[tuple[str, str]]:
        """What the writer did since the last call, as `(level, message)`."""

    def close(self) -> None:
        """End the take, once everything handed over is on the disk."""
