# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Windows is told of the wheel's Visual C++ runtime where there is one."""

import os
import sys
from pathlib import Path

import pytest

from tatolab.runtime._bundled_visual_cpp_runtime import (
    have_windows_find_the_bundled_visual_cpp_runtime,
)


@pytest.fixture
def directories_windows_searches(monkeypatch: pytest.MonkeyPatch) -> list[str]:
    searched: list[str] = []
    monkeypatch.setattr(os, "add_dll_directory", searched.append, raising=False)
    return searched


def test_windows_searches_the_bundled_runtimes_directory(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, directories_windows_searches: list[str]
):
    monkeypatch.setattr(sys, "platform", "win32")

    have_windows_find_the_bundled_visual_cpp_runtime(tmp_path)

    assert directories_windows_searches == [str(tmp_path)]


def test_a_wheel_carrying_no_runtime_changes_nothing(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, directories_windows_searches: list[str]
):
    monkeypatch.setattr(sys, "platform", "win32")

    have_windows_find_the_bundled_visual_cpp_runtime(tmp_path / "not-staged")

    assert directories_windows_searches == []


@pytest.mark.parametrize("platform", ["darwin", "linux"])
def test_no_other_system_is_told(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, directories_windows_searches: list[str], platform: str
):
    monkeypatch.setattr(sys, "platform", platform)

    have_windows_find_the_bundled_visual_cpp_runtime(tmp_path)

    assert directories_windows_searches == []
