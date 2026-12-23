# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The pictures a node names for one import of its frame program: which one each frame read, by its
own time and color, on a runtime that is older than the nodes too."""

from __future__ import annotations

from types import SimpleNamespace
from typing import Any

import pytest
import tatolab.sdk

from core_nodes._pictures_named_for_one_import import FrameProgramRefused, PictureRead, PicturesNamedForOneImport


def a_picture(surface_id: str, timestamp_ns: int) -> SimpleNamespace:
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


def read_naming(pictures: PicturesNamedForOneImport, picture: Any, reading: str) -> PictureRead:
    frame = Frame(reading)
    pictures.name(frame, "picture", picture)
    assert frame.named == picture.surface_id
    return pictures.picture_read_by(frame, "picture")


def test_each_frame_read_a_picture_of_its_own_time_and_color():
    """Mental-revert: answer the time or color of the picture named, and the second frame's are
    those of a picture it did not read."""
    pictures = PicturesNamedForOneImport()

    assert read_naming(pictures, a_picture("a", 1), "a") == PictureRead(1, "color of 1", False)
    assert read_naming(pictures, a_picture("b", 2), "a") == PictureRead(1, "color of 1", True)
    assert pictures.picture_to_name(None).surface_id == "b"
    assert read_naming(pictures, a_picture("c", 3), "b") == PictureRead(2, "color of 2", False)
    assert read_naming(pictures, pictures.picture_to_name(None), "c") == PictureRead(3, "color of 3", False)
    assert pictures.picture_to_name(None) is None


def test_a_surface_named_again_is_the_newest_named():
    """`a` is named again while `b` is awaited, in a frame that is dropped.

    Mental-revert: leave `a` where it was first named, and the frame that reads `b` forgets it, so
    the one that reads it after raises `KeyError`."""
    pictures = PicturesNamedForOneImport()
    read_naming(pictures, a_picture("a", 1), "a")
    read_naming(pictures, a_picture("b", 2), "a")
    pictures.name(Frame("never ran"), "picture", a_picture("a", 3))

    assert read_naming(pictures, a_picture("c", 4), "b").timestamp_ns == 2
    assert read_naming(pictures, a_picture("d", 5), "a").timestamp_ns == 3


def test_a_frame_that_does_not_say_what_it_read_read_the_picture_named():
    """Mental-revert: ask every frame, and a node that meets a runtime older than it fails on each
    picture."""
    pictures = PicturesNamedForOneImport()
    frame = SimpleNamespace(import_frame=lambda imported, surface_id: None)
    for timestamp_ns in (1, 2):
        pictures.name(frame, "picture", a_picture(f"picture {timestamp_ns}", timestamp_ns))
        assert pictures.picture_read_by(frame, "picture").timestamp_ns == timestamp_ns
        assert pictures.picture_to_name(None) is None


def test_a_frame_that_read_nothing_raises_and_its_picture_is_not_named_again():
    """Mental-revert: take the picture named for the one read, and a node hands on a picture no
    frame drew."""
    pictures = PicturesNamedForOneImport()
    frame = SimpleNamespace(import_frame=lambda imported, surface_id: None, surface_id_read_by=lambda imported: None)
    pictures.name(frame, "picture", a_picture("a", 1))

    with pytest.raises(RuntimeError, match="read no picture"):
        pictures.picture_read_by(frame, "picture")
    assert pictures.picture_to_name(None) is None


def test_a_refused_program_is_known_by_the_sdks_class():
    assert FrameProgramRefused is tatolab.sdk.FrameProgramRefused
