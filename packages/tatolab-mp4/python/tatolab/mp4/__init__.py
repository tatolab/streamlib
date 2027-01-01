# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""MP4 files of a show for StreamLib: `Mp4TakeWriter`.

An extension wheel that links no engine crate. The node runs in its own node interpreter like
any other Python node, and is defined here so its type is `tatolab.mp4:Mp4TakeWriter`. The file is
written by this wheel's Rust, on a thread of its own, so a slow disk never holds a frame up.
"""

from __future__ import annotations

import itertools
import sys
import threading
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Annotated, NamedTuple

from tatolab.sdk import (
    Description,
    EncodedCodecs,
    EncodedVideo,
    Input,
    InputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    computed,
    log,
    node,
)
from tatolab.sdk.stream_facts import PacketsStreamFacts, PortStreamFacts

from . import _mp4_native

__all__ = ["Mp4TakeWriter", "TakeNameIsNotAFileName"]

#: The codec by the first part of its RFC 6381 string, its parameter sets inline or not.
CODEC_OF_EACH_RFC6381_PREFIX = {"avc1": "h264", "avc3": "h264", "hvc1": "h265", "hev1": "h265"}

#: The characters a file's name cannot hold on one of the systems a take is opened on.
CHARACTERS_NO_FILE_NAME_HOLDS = frozenset('<>:"/\\|?*')

#: The pictures kept for a take to start from, unless a keyframe opens fewer. An encoder asked for
#: keyframes further apart than this holds has each take start at the next one.
MOST_BYTES_KEPT_SINCE_A_KEYFRAME = 64 * 1024 * 1024


class TakeNameIsNotAFileName(ValueError):
    """`take_name` is empty or holds a character a file's name cannot."""


class EncodedPicture(NamedTuple):
    """One picture as its encoder published it."""

    codec: str
    access_unit: bytes
    timestamp_ns: int
    keyframe: bool


def codec_from_upstream_stream_facts(
    upstream_stream_facts: "PortStreamFacts | None", inbound_link: str
) -> str:
    """The codec `inbound_link` carries, `"h264"` or `"h265"`, or a refusal naming the link."""
    rfc6381_codec = (
        upstream_stream_facts.rfc6381_codec
        if isinstance(upstream_stream_facts, PacketsStreamFacts)
        else None
    )
    codec = CODEC_OF_EACH_RFC6381_PREFIX.get((rfc6381_codec or "").split(".")[0])
    if codec is None:
        carries = f"carries codec {rfc6381_codec!r}" if rfc6381_codec else "states no codec"
        raise ValueError(
            f"Mp4TakeWriter: `{inbound_link}` {carries}, and a take holds H.264 or H.265 video. "
            f"Connect an H264Encoder or an H265Encoder output."
        )
    return codec


def folder_of_the_takes(folder: str, project_directory: str) -> Path:
    """Where takes go: `folder`, from the project's own folder when it is relative, or `Tatolab`
    in the person's folder of videos when it is empty."""
    if folder.strip():
        return Path(project_directory) / Path(folder.strip()).expanduser()
    return Path.home() / ("Movies" if sys.platform == "darwin" else "Videos") / "Tatolab"


def file_stem_of_a_take(take_name: str, started_at: datetime) -> str:
    """The file's name, less its `.mp4`: `take_name` and when the take started."""
    name = take_name.strip()
    if not name or any(
        character in CHARACTERS_NO_FILE_NAME_HOLDS or ord(character) < 32 for character in name
    ):
        raise TakeNameIsNotAFileName(
            f"Mp4TakeWriter: `take_name` is {take_name!r}, and it is the start of a file's name, "
            f"so it takes some text with none of {' '.join(sorted(CHARACTERS_NO_FILE_NAME_HOLDS))}"
        )
    return f"{name} {started_at:%Y-%m-%d %H.%M.%S}"


class _Take:
    """One take, from `write_take` turned on until it is turned off."""

    _numbers = itertools.count()

    def __init__(self, folder: Path, take_name: str) -> None:
        self.number = next(self._numbers)
        self._writer = _mp4_native.Mp4TakeWriter(
            folder, file_stem_of_a_take(take_name, datetime.now())
        )

    def write(self, picture: EncodedPicture, *, wait_for_room: bool) -> None:
        self._writer.write_picture(
            picture.codec,
            picture.access_unit,
            picture.timestamp_ns,
            keyframe=picture.keyframe,
            wait_for_room=wait_for_room,
        )

    @property
    def trouble(self) -> "str | None":
        return self._writer.trouble

    def log_notices(self) -> None:
        for level, message in self._writer.take_notices():
            (log.warn if level == "warn" else log.info)(f"Mp4TakeWriter: {message}")

    def end(self) -> None:
        """Write what still waits for the disk, and say what the take's file holds."""
        self._writer.close()
        self.log_notices()


class _TakesOfTheNode:
    """The take being written and those still ending, each of which ends on a thread of its own, so
    the next one starts at once however slow the disk."""

    def __init__(self) -> None:
        self._being_written: "_Take | None" = None
        self._ending: "list[threading.Thread]" = []

    def go_on_with(self, take: "_Take | None") -> "_Take | None":
        """End the take being written, and have `take` be the one that is."""
        ended, self._being_written = self._being_written, take
        self._ending = [thread for thread in self._ending if thread.is_alive()]
        if ended is not None:
            thread = threading.Thread(target=ended.end, name="mp4-take-ending")
            thread.start()
            self._ending.append(thread)
        return take

    def close(self) -> None:
        """End every take, as the node stops."""
        self.go_on_with(None)
        for thread in self._ending:
            thread.join()


class _PicturesSinceAKeyframe:
    """The newest keyframe and every picture after it, which a take turned on now starts with."""

    def __init__(self) -> None:
        self._pictures: "list[EncodedPicture]" = []
        self._bytes = 0

    def add(self, picture: EncodedPicture) -> None:
        if picture.keyframe:
            self.forget()
        elif not self._pictures:
            return
        self._pictures.append(picture)
        self._bytes += len(picture.access_unit)
        if self._bytes > MOST_BYTES_KEPT_SINCE_A_KEYFRAME:
            self.forget()

    def forget(self) -> None:
        self._pictures.clear()
        self._bytes = 0

    def __iter__(self):
        return iter(self._pictures)


@node.meta(
    description=(
        "Writes a show to an MP4 file while the project plays.\n\n"
        "Wire an `H264Encoder` or an `H265Encoder` into `encoded_video` and turn `write_take` on; "
        "turn it off to end the take. Each take is a new file, and never overwrites one. It starts "
        "at the last keyframe before it was turned on, and holds pictures and no sound.\n\n"
        "A crash or a power cut loses about the last second, and with a slow disk what still waited "
        "for it. A disk that is full or too slow shows "
        "here and never holds the project up. To write several cameras, use one of these for each."
    ),
)
@node()
def Mp4TakeWriter(
    *,
    write_take: Input[
        Annotated[bool, Description("On writes a take; off ends it. On again starts a new file.")]
    ] = Input(False),
    folder: Input[
        Annotated[
            str,
            Description(
                "Where takes go, made when it is missing. A relative folder is inside the project. "
                "Empty: `Tatolab` in your folder of videos."
            ),
        ]
    ] = Input(""),
    take_name: Input[
        Annotated[
            str, Description("What each file's name starts with; the date and time follow it.")
        ]
    ] = Input("take"),
    encoded_video: InputPin[
        Annotated[
            EncodedVideo,
            EncodedCodecs("h264", "h265"),
            StreamDelivery("ordered"),
            Description("H.264 or H.265 access units, as an encoder publishes them"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Encoded video in, one MP4 file a take out.

    Every input is live. A new `folder` or `take_name` while a take is written ends it and starts
    another. In a project that is stepped the node waits for the disk, so no picture is left out.
    """
    project_directory = ctx.project_directory

    takes = computed(_TakesOfTheNode)

    def the_take() -> "_Take | None":
        new_take = None
        if write_take.get():
            new_take = _Take(
                folder_of_the_takes(folder.get(), project_directory), take_name.get()
            )
        return takes.get().go_on_with(new_take)

    take = computed(the_take)
    pictures_since_a_keyframe = _PicturesSinceAKeyframe()
    number_of_the_take_written: "int | None" = None
    codec: "str | None" = None
    trouble_shown: "str | None" = None

    def write_each_picture(frame_ctx: RuntimeContextLimitedAccess) -> None:
        nonlocal number_of_the_take_written, codec, trouble_shown
        being_written = take.get()
        wait_for_room = frame_ctx.project_clock.mode == "stepped"

        if being_written is not None and being_written.number != number_of_the_take_written:
            number_of_the_take_written = being_written.number
            for picture in pictures_since_a_keyframe:
                being_written.write(picture, wait_for_room=wait_for_room)

        while (message := encoded_video.read_message()) is not None:
            if message.lost_since_last_read:
                log.warn(
                    f"Mp4TakeWriter: `{message.inbound_link}` lost {message.lost_since_last_read} "
                    f"pictures; the take goes on from the next keyframe"
                )
                codec = None
                pictures_since_a_keyframe.forget()
            if message.starts_group:
                codec = None
                codec = codec_from_upstream_stream_facts(
                    encoded_video.upstream_stream_facts(), message.inbound_link
                )
            if codec is None:
                continue
            picture = EncodedPicture(
                codec,
                bytes(message.payload.payload),
                message.timestamp_ns,
                message.starts_group,
            )
            pictures_since_a_keyframe.add(picture)
            if being_written is not None:
                being_written.write(picture, wait_for_room=wait_for_room)

        trouble = None
        if being_written is not None:
            being_written.log_notices()
            trouble = being_written.trouble
        if trouble != trouble_shown:
            trouble_shown = trouble
            if trouble is None:
                frame_ctx.report_ready()
            else:
                frame_ctx.report_not_ready(f"Mp4TakeWriter: {trouble}")

    return write_each_picture
