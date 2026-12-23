# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The pictures a node names for one import of its frame program, frame after frame: which one each
frame read, and which to name again.

A picture of a node on another rate that the GPU still writes is not waited for: the frame reads
the picture before it, and only the frame that ran says so. The node hands on each picture once,
under its own time, and names the one passed over again in its next run.

A copy of `tatolab.sdk.PicturesNamedForOneImport`: these nodes run on SDKs from before it.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

import tatolab.sdk

__all__ = ["FrameProgramRefused", "PictureRead", "PicturesNamedForOneImport"]

#: What a refused frame of a program raises. The SDK is the project's own and may be older than
#: these nodes; the runtime raises a `RuntimeError` where it has no such class.
FrameProgramRefused: "type[RuntimeError]" = getattr(tatolab.sdk, "FrameProgramRefused", RuntimeError)


@dataclass(frozen=True)
class PictureRead:
    """The picture one frame read, by what a node writes with what it drew from it."""

    timestamp_ns: int
    color: Any
    #: Whether an earlier frame read it already, a newer one named since being passed over: what
    #: was drawn from it is handed on already.
    is_read_again: bool


class PicturesNamedForOneImport:
    """The pictures named for one import since the one it read last, that one among them."""

    def __init__(self) -> None:
        # What each was captured at and its color, by its surface id, oldest first: not the
        # picture itself, which would keep its producer's slot.
        self._named: "dict[str, tuple[int, Any]]" = {}
        self._read_last: "str | None" = None
        self._named_last: Any = None
        # The newest picture named, held while no frame has read it.
        self._not_read: Any = None

    def picture_to_name(self, newest: Any) -> Any:
        """The picture a run draws: `newest`, the one it read from its input, or where nothing
        newer arrived, the one named before that no frame read, the GPU having yet to finish it or
        its frame having been dropped; `None` with neither."""
        if newest is not None:
            self._not_read = None
            return newest
        return self._not_read

    def name(self, frame: Any, imported: Any, picture: Any) -> None:
        """Have the import `imported` of `frame`, a program's frame still open, read `picture`."""
        # Taken out first, so a slot its pool reuses is named last again.
        self._named.pop(picture.surface_id, None)
        self._named[picture.surface_id] = (picture.timestamp_ns, picture.color)
        self._named_last = self._not_read = picture
        frame.import_frame(imported, picture.surface_id)

    def the_frame_failed(self) -> None:
        """Name the picture named last no more: its frame raised an `Exception`, and may each time
        it names it. A frame dropped at the frames-in-flight budget raises none, so its picture is
        named again."""
        self._not_read = None

    def picture_read_by(self, frame: Any, imported: Any) -> PictureRead:
        """The picture the import `imported` of `frame`, which ran, read: the one named last, or
        one before it. The frame of a runtime older than these nodes may not say, and is taken to
        have read the one named."""
        named = self._named_last.surface_id
        says_what_it_read = getattr(frame, "surface_id_read_by", None)
        read = named if says_what_it_read is None else says_what_it_read(imported)
        if read is None:
            self._not_read = None
            raise RuntimeError("a frame that ran read no picture for its import")
        if read == named:
            self._not_read = None
        is_read_again = read != named and read == self._read_last
        self._read_last = read
        for earlier in list(self._named):
            if earlier == read:
                break
            del self._named[earlier]
        timestamp_ns, color = self._named[read]
        return PictureRead(timestamp_ns, color, is_read_again)
