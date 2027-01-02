# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The NDI library a person installed on this machine, opened when a node first sends through it.

Tatolab ships no part of NDI. The layouts and signatures below are the sending half of NDI's
published C interface.
"""

from __future__ import annotations

import ctypes
import os
import sys
from collections.abc import Mapping
from pathlib import Path
from typing import Any

from tatolab.sdk import DeviceRefused

NDI_WEBSITE = "https://ndi.video"

NDI_RUNTIME_DIRECTORY_VARIABLES = ("NDI_RUNTIME_DIR_V6", "NDI_RUNTIME_DIR_V5")
"""The variables NDI's installer names its library's directory in, newest first."""

WINDOWS_MACHINE_ENVIRONMENT_KEY = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"

MACOS_LIBRARY_DIRECTORY = "/usr/local/lib"
"""Where NDI's installer puts its library on macOS, which has no machine-wide variables."""

FRAME_FORMAT_PROGRESSIVE = 1
SYNTHESIZE_THE_TIMECODE = 2**63 - 1


def four_character_code(characters: bytes) -> int:
    """`characters` as NDI names a pixel format: four ASCII bytes, the first lowest."""
    return int.from_bytes(characters, "little")


FOUR_CHARACTER_CODE_UYVY = four_character_code(b"UYVY")


class NdiSource(ctypes.Structure):
    """`NDIlib_source_t`."""

    _fields_ = [("ndi_name", ctypes.c_char_p), ("url_address", ctypes.c_char_p)]


class NdiSenderSettings(ctypes.Structure):
    """`NDIlib_send_create_t`."""

    _fields_ = [
        ("ndi_name", ctypes.c_char_p),
        ("groups", ctypes.c_char_p),
        ("clock_video", ctypes.c_bool),
        ("clock_audio", ctypes.c_bool),
    ]


class NdiVideoFrame(ctypes.Structure):
    """`NDIlib_video_frame_v2_t`."""

    _fields_ = [
        ("width", ctypes.c_int),
        ("height", ctypes.c_int),
        ("four_character_code", ctypes.c_uint32),
        ("frame_rate_numerator", ctypes.c_int),
        ("frame_rate_denominator", ctypes.c_int),
        ("picture_aspect_ratio", ctypes.c_float),
        ("frame_format", ctypes.c_int),
        ("timecode", ctypes.c_int64),
        ("rows", ctypes.c_void_p),
        ("bytes_per_row", ctypes.c_int),
        ("metadata", ctypes.c_char_p),
        ("timestamp", ctypes.c_int64),
    ]


def the_machines_environment_now() -> "Mapping[str, str]":
    """Where Windows keeps the variables an installer sets, which a process already running
    never receives; empty on other systems."""
    variables: "dict[str, str]" = {}
    if sys.platform == "win32":
        import winreg

        with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, WINDOWS_MACHINE_ENVIRONMENT_KEY) as key:
            for variable in NDI_RUNTIME_DIRECTORY_VARIABLES:
                try:
                    value, _ = winreg.QueryValueEx(key, variable)
                except FileNotFoundError:
                    continue
                variables[variable] = winreg.ExpandEnvironmentStrings(value)
    return variables


def places_the_ndi_library_may_be(
    platform: str, *environments: "Mapping[str, str]"
) -> "list[str]":
    """Each path or bare name to open the NDI library by, in the order to try them: the
    directories the first of `environments` names come first."""
    if platform == "win32":
        names = ["Processing.NDI.Lib.x64.dll"]
    elif platform == "darwin":
        names = ["libndi.dylib"]
    else:
        names = ["libndi.so.6", "libndi.so.5"]
    directories = [
        environment[variable]
        for environment in environments
        for variable in NDI_RUNTIME_DIRECTORY_VARIABLES
        if environment.get(variable)
    ]
    if platform == "darwin":
        directories.append(MACOS_LIBRARY_DIRECTORY)
    return [str(Path(directory) / name) for directory in directories for name in names] + names


def _with_its_signatures(library: Any) -> Any:
    """`library` with the signature of each function this module calls."""
    sender = ctypes.c_void_p
    for name, result, arguments in (
        ("NDIlib_initialize", ctypes.c_bool, []),
        ("NDIlib_version", ctypes.c_char_p, []),
        ("NDIlib_send_create", sender, [ctypes.POINTER(NdiSenderSettings)]),
        ("NDIlib_send_destroy", None, [sender]),
        ("NDIlib_send_get_source_name", ctypes.POINTER(NdiSource), [sender]),
        ("NDIlib_send_get_no_connections", ctypes.c_int, [sender, ctypes.c_uint32]),
        ("NDIlib_send_send_video_async_v2", None, [sender, ctypes.POINTER(NdiVideoFrame)]),
    ):
        function = getattr(library, name)
        function.restype = result
        function.argtypes = arguments
    return library


def open_ndi_library(places: "list[str] | None" = None) -> Any:
    """The NDI library, ready to send.

    Raises [`DeviceRefused`] where this machine has none, so the node shows it as missing and
    the runtime tries again by itself once it is installed.
    """
    failures: "list[str]" = []
    if places is None:
        places = places_the_ndi_library_may_be(
            sys.platform, os.environ, the_machines_environment_now()
        )
    for place in places:
        try:
            library = _with_its_signatures(ctypes.CDLL(place))
        except (OSError, AttributeError) as failure:
            failures.append(f"{place}: {failure}")
            continue
        if not library.NDIlib_initialize():
            raise RuntimeError(f"the NDI library at {place} does not run on this machine's processor")
        return library
    raise DeviceRefused(
        "missing",
        "NDI® is not installed on this machine. Install the NDI runtime from "
        f"{NDI_WEBSITE}; sending starts once it is there. Tried " + "; ".join(failures),
    )
