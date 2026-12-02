# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`DeviceRefused` carries why a device refused a build and the words naming it."""

import pytest

from tatolab.stream import DeviceRefused, WhyTheDeviceRefused


@pytest.mark.parametrize("why", ["missing", "busy", "not_permitted"])
def test_a_device_refusal_carries_its_reason_and_words(why: WhyTheDeviceRefused) -> None:
    refusal = DeviceRefused(why, "/dev/video0 refused")
    assert (refusal.why, refusal.words, str(refusal)) == (
        why,
        "/dev/video0 refused",
        "/dev/video0 refused",
    )
    assert isinstance(refusal, OSError)


def test_a_reason_no_device_refuses_for_is_refused() -> None:
    with pytest.raises(ValueError, match="'missing', 'busy' or 'not_permitted'"):
        DeviceRefused("unplugged", "/dev/video0 refused")  # type: ignore[arg-type]
