# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`FrameProgramRefused` carries why the engine refused a frame program and what it refused."""

import pickle

from tatolab.sdk import FrameProgramRefused


def test_a_refusal_names_its_program_and_carries_its_reason_and_resource() -> None:
    refusal = FrameProgramRefused("blur", "the GPU refused a texture", "light")
    assert isinstance(refusal, RuntimeError)
    assert str(refusal) == 'frame program "blur": the GPU refused a texture'
    assert (refusal.program, refusal.reason, refusal.refused_resource) == (
        "blur",
        "the GPU refused a texture",
        "light",
    )
    assert FrameProgramRefused("blur", "past the arena").refused_resource is None


def test_a_refusal_pickles_with_its_reason() -> None:
    refused = pickle.loads(pickle.dumps(FrameProgramRefused("blur", "past the arena", "light")))
    assert isinstance(refused, FrameProgramRefused)
    assert (refused.reason, refused.refused_resource) == ("past the arena", "light")
    assert str(refused) == 'frame program "blur": past the arena'
