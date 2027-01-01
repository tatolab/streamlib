# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The pictures a node names for one import of its frame program: which one each frame read, by its
own time and color, on a runtime that is older than this SDK too."""

from __future__ import annotations

from types import SimpleNamespace
from typing import Any

import pytest

from tatolab.sdk import PictureRead, PicturesNamedForOneImport


# Stands in for the texture a frame program declared; the pictures only hand it on.
IMPORTED: Any = "picture"


def a_picture(surface_id: str, timestamp_ns: int) -> Any:
    return SimpleNamespace(surface_id=surface_id, timestamp_ns=timestamp_ns, color=f"color of {timestamp_ns}")


class Frame:
    """A program's frame whose import read `read`."""

    def __init__(self, read: str) -> None:
        self.read = read
        self.named: "str | None" = None

    def import_frame(self, imported: str, surface_id: str) -> None:
        assert imported == "picture"
        self.named = surface_id

    def surface_id_read_by(self, imported: str) -> str:
        assert imported == "picture"
        return self.read


def a_read(timestamp_ns: int, is_read_again: bool) -> PictureRead:
    color: Any = f"color of {timestamp_ns}"
    return PictureRead(timestamp_ns, color, is_read_again)


def the_picture_to_name(pictures: PicturesNamedForOneImport) -> Any:
    return pictures.picture_to_name(None)


def read_naming(pictures: PicturesNamedForOneImport, picture: Any, reading: str) -> PictureRead:
    frame: Any = Frame(reading)
    pictures.name(frame, IMPORTED, picture)
    assert frame.named == picture.surface_id
    return pictures.picture_read_by(frame, IMPORTED)


def test_each_frame_read_a_picture_of_its_own_time_and_color():
    """Mental-revert: answer the time or color of the picture named, and the second frame's are
    those of a picture it did not read."""
    pictures = PicturesNamedForOneImport()

    assert read_naming(pictures, a_picture("a", 1), "a") == a_read(1, False)
    assert read_naming(pictures, a_picture("b", 2), "a") == a_read(1, True)
    assert the_picture_to_name(pictures).surface_id == "b"
    assert read_naming(pictures, a_picture("c", 3), "b") == a_read(2, False)
    assert read_naming(pictures, the_picture_to_name(pictures), "c") == a_read(3, False)
    assert the_picture_to_name(pictures) is None


def test_a_surface_named_again_is_the_newest_named():
    """`a` is named again while `b` is awaited, in a frame that is dropped.

    Mental-revert: leave `a` where it was first named, and the frame that reads `b` forgets it, so
    the one that reads it after raises `KeyError`."""
    pictures = PicturesNamedForOneImport()
    read_naming(pictures, a_picture("a", 1), "a")
    read_naming(pictures, a_picture("b", 2), "a")
    never_ran: Any = Frame("never ran")
    pictures.name(never_ran, IMPORTED, a_picture("a", 3))

    assert read_naming(pictures, a_picture("c", 4), "b").timestamp_ns == 2
    assert read_naming(pictures, a_picture("d", 5), "a").timestamp_ns == 3


def test_a_frame_that_does_not_say_what_it_read_read_the_picture_named():
    """Mental-revert: ask every frame, and a node on a runtime older than the SDK fails on each
    picture."""
    pictures = PicturesNamedForOneImport()
    frame: Any = SimpleNamespace(import_frame=lambda imported, surface_id: None)
    for timestamp_ns in (1, 2):
        pictures.name(frame, IMPORTED, a_picture(f"picture {timestamp_ns}", timestamp_ns))
        assert pictures.picture_read_by(frame, IMPORTED).timestamp_ns == timestamp_ns
        assert the_picture_to_name(pictures) is None


def test_a_frame_that_read_nothing_raises_and_its_picture_is_not_named_again():
    """Mental-revert: take the picture named for the one read, and a node hands on a picture no
    frame drew."""
    pictures = PicturesNamedForOneImport()
    frame: Any = SimpleNamespace(import_frame=lambda imported, surface_id: None, surface_id_read_by=lambda imported: None)
    pictures.name(frame, IMPORTED, a_picture("a", 1))

    with pytest.raises(RuntimeError, match="read no picture"):
        pictures.picture_read_by(frame, IMPORTED)
    assert the_picture_to_name(pictures) is None
