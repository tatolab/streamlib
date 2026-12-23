# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`PicturesNamedForOneImport`, which picture each frame of a frame program read."""

from __future__ import annotations

from dataclasses import dataclass

from ._frame_program_protocol import FrameProgramFrame
from ._pass_list_protocol import PassListTexture
from .color_info import ColorInfo
from .image_frame import Texture

__all__ = ["PictureRead", "PicturesNamedForOneImport"]


@dataclass(frozen=True)
class PictureRead:
    """The picture one frame of a program read: the time and color a node writes what it drew from
    it with."""

    timestamp_ns: int
    color: ColorInfo
    #: Whether an earlier frame read it already, a newer one named since being passed over: what
    #: was drawn from it is handed on already.
    is_read_again: bool


class PicturesNamedForOneImport:
    """Which picture each frame of a program read for one of its imports, and which to name next.

    A frame does not wait for a picture of a node on another rate that the GPU still writes: it
    reads the picture before it, and only the frame that ran says so. Each run takes
    `picture_to_name(pin.read())`, calls `name` in the frame, and once the frame ran, writes what
    it drew with the time and color `picture_read_by` answers, unless that `is_read_again`. Each
    picture is then handed on once, under its own time, and one passed over is named again in the
    next run. A frame that raises an `Exception` is told to `the_frame_failed`."""

    def __init__(self) -> None:
        # Each picture named since the one read last, that one among them, oldest first: when it
        # was captured and its color, by its surface id. Not the picture itself, which would keep
        # its producer's slot.
        self._named: dict[str, tuple[int, ColorInfo]] = {}
        self._read_last: str | None = None
        self._named_last: str | None = None
        # The newest picture named, held while no frame has read it.
        self._not_read: Texture | None = None

    def picture_to_name(self, newest: Texture | None) -> Texture | None:
        """The picture a run draws: `newest`, the one it read from its input, or where nothing
        newer arrived, the one named before that no frame read, the GPU having yet to finish it or
        its frame having been dropped; `None` with neither."""
        if newest is not None:
            self._not_read = None
            return newest
        return self._not_read

    def name(self, frame: FrameProgramFrame, imported: PassListTexture, picture: Texture) -> None:
        """Have the import `imported` of `frame`, a program's frame still open, read `picture`."""
        # Taken out first, so a slot its pool reuses is named last again.
        self._named.pop(picture.surface_id, None)
        self._named[picture.surface_id] = (picture.timestamp_ns, picture.color)
        self._named_last = picture.surface_id
        self._not_read = picture
        frame.import_frame(imported, picture.surface_id)

    def the_frame_failed(self) -> None:
        """Name the picture named last no more: its frame raised an `Exception`, and may each time
        it names it. A frame dropped at the frames-in-flight budget raises none, so its picture is
        named again."""
        self._not_read = None

    def picture_read_by(self, frame: FrameProgramFrame, imported: PassListTexture) -> PictureRead:
        """The picture the import `imported` of `frame`, which ran, read: the one named last, or
        one before it. Raises `RuntimeError` for a frame that read none."""
        # The frame of a runtime older than this SDK does not say, and read the picture named.
        says_what_it_read = getattr(frame, "surface_id_read_by", None)
        read = self._named_last if says_what_it_read is None else says_what_it_read(imported)
        if read is None:
            self._not_read = None
            raise RuntimeError("a frame that ran read no picture for its import")
        if read == self._named_last:
            self._not_read = None
        is_read_again = read != self._named_last and read == self._read_last
        self._read_last = read
        for earlier in list(self._named):
            if earlier == read:
                break
            del self._named[earlier]
        timestamp_ns, color = self._named[read]
        return PictureRead(timestamp_ns, color, is_read_again)
