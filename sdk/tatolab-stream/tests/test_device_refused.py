# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`DeviceRefused` carries why a device refused a build and the words naming it."""

import pickle

import pytest

from tatolab.stream import DeviceRefused, WhyTheDeviceRefused


@pytest.mark.parametrize("why", ["missing", "busy", "not_permitted", "list_not_read"])
def test_a_device_refusal_carries_its_reason_and_words(why: WhyTheDeviceRefused) -> None:
    refusal = DeviceRefused(why, "/dev/video0 refused")
    assert (refusal.why, refusal.words, str(refusal)) == (
        why,
        "/dev/video0 refused",
        "/dev/video0 refused",
    )
    assert isinstance(refusal, OSError)


def test_a_reason_no_device_refuses_for_is_refused() -> None:
    with pytest.raises(ValueError, match="'missing', 'busy', 'not_permitted' or 'list_not_read'"):
        DeviceRefused("unplugged", "/dev/video0 refused")  # type: ignore[arg-type]


def test_a_refusal_pickles_with_its_reason() -> None:
    refused = pickle.loads(pickle.dumps(DeviceRefused("busy", "/dev/video0 is in use")))
    assert isinstance(refused, DeviceRefused)
    assert (refused.why, refused.words, str(refused)) == (
        "busy",
        "/dev/video0 is in use",
        "/dev/video0 is in use",
    )
