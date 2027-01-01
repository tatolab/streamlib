# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""What an installed distribution says of the folder and commit it came from."""

from __future__ import annotations

import json
import subprocess
import time
from importlib import metadata
from pathlib import Path
from typing import Any, Optional

import pytest

from tatolab.runtime._where_a_distribution_was_installed_from import (
    where_a_distribution_was_installed_from,
)


def a_distribution(tmp_path: Path, direct_url: Optional[str]) -> metadata.Distribution:
    dist_info = tmp_path / "acme_blur-1.0.0.dist-info"
    dist_info.mkdir()
    (dist_info / "METADATA").write_text("Metadata-Version: 2.1\nName: acme-blur\nVersion: 1.0.0\n")
    if direct_url is not None:
        (dist_info / "direct_url.json").write_text(direct_url)
    return metadata.Distribution.at(dist_info)


def where_it_came_from(distribution: metadata.Distribution) -> "dict[str, Any]":
    return where_a_distribution_was_installed_from(distribution, time.monotonic() + 60)


def naming_the_folder(folder: Path, editable: bool) -> str:
    return json.dumps({"url": folder.as_uri(), "dir_info": {"editable": editable}})


def installed_from(tmp_path: Path, folder: Path) -> "dict[str, Any]":
    return where_it_came_from(a_distribution(tmp_path, naming_the_folder(folder, editable=True)))


def git(folder: Path, *arguments: str) -> str:
    identity = ["-c", "user.name=Test", "-c", "user.email=test@example.com"]
    return subprocess.run(
        ["git", *identity, *arguments], cwd=folder, check=True, capture_output=True, text=True
    ).stdout.strip()


@pytest.fixture
def committed_folder(tmp_path: Path) -> Path:
    """A package's folder inside a repository of one commit, its path holding a space."""
    folder = tmp_path / "a repository" / "packages" / "acme-blur"
    folder.mkdir(parents=True)
    (folder / "blur.py").write_text("RADIUS = 1\n")
    git(folder, "init", "--quiet")
    git(folder, "add", ".")
    git(folder, "commit", "--quiet", "--no-gpg-sign", "-m", "one")
    return folder


def test_a_folder_is_stated_with_the_commit_its_repository_is_on(
    tmp_path: Path, committed_folder: Path, monkeypatch: pytest.MonkeyPatch
):
    monkeypatch.setenv("GIT_DIR", str(tmp_path / "another"))
    came_from = installed_from(tmp_path, committed_folder)
    monkeypatch.delenv("GIT_DIR")
    assert came_from == {
        "distribution_folder": str(committed_folder),
        "distribution_commit": git(committed_folder, "rev-parse", "HEAD"),
        "distribution_changed_since_its_commit": False,
    }


def test_a_folder_holding_changes_its_commit_does_not_says_so(
    tmp_path: Path, committed_folder: Path
):
    (committed_folder / "blur.py").write_text("RADIUS = 2\n")
    assert installed_from(tmp_path, committed_folder)["distribution_changed_since_its_commit"]


def test_a_folder_in_no_repository_or_gone_is_stated_alone(tmp_path: Path):
    gone = tmp_path / "gone"
    assert installed_from(tmp_path, gone) == {"distribution_folder": str(gone)}


def test_a_copy_installed_from_a_folder_does_not_state_the_commit_the_folder_is_on_now(
    tmp_path: Path, committed_folder: Path
):
    copied = a_distribution(tmp_path, naming_the_folder(committed_folder, editable=False))
    assert where_it_came_from(copied) == {"distribution_folder": str(committed_folder)}


def test_git_is_not_asked_once_the_time_for_it_is_spent(tmp_path: Path, committed_folder: Path):
    editable = a_distribution(tmp_path, naming_the_folder(committed_folder, editable=True))
    assert where_a_distribution_was_installed_from(editable, time.monotonic()) == {
        "distribution_folder": str(committed_folder)
    }


def test_a_distribution_installed_from_a_repository_states_the_commit(tmp_path: Path):
    direct_url = {
        "url": "https://example.com/acme/blur.git",
        "vcs_info": {"vcs": "git", "commit_id": "0123abcd"},
    }
    assert where_it_came_from(a_distribution(tmp_path, json.dumps(direct_url))) == {"distribution_commit": "0123abcd"}


@pytest.mark.parametrize(
    "direct_url",
    [None, "not json", "[]", '{"url": "file:///acme.whl", "archive_info": {}}', '{"dir_info": {}}'],
)
def test_a_distribution_that_names_neither_states_nothing(
    tmp_path: Path, direct_url: Optional[str]
):
    assert where_it_came_from(a_distribution(tmp_path, direct_url)) == {}
