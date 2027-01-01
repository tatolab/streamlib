# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The folder and the Git commit an installed distribution came from, as its
`direct_url.json` and that folder's repository state them."""

from __future__ import annotations

import json
import os
import subprocess
import time
from importlib import metadata
from typing import Any
from urllib.parse import urlsplit
from urllib.request import url2pathname

#: How long every `git` of one describe may take together: the engine stops a
#: describe that takes 15 seconds, and each package's commit is worth less than it.
SECONDS_GIT_MAY_TAKE_IN_ALL = 3.0


def where_a_distribution_was_installed_from(
    distribution: metadata.Distribution, ask_git_until: float
) -> "dict[str, Any]":
    """`distribution_commit`, `distribution_folder` and
    `distribution_changed_since_its_commit`, each only where it is known: none
    for a distribution an index served. A folder's commit is the one it is on
    now, so only an editable install, which runs the folder's own code, has one.
    `git` is asked until `time.monotonic()` is `ask_git_until`."""
    try:
        direct_url = json.loads(distribution.read_text("direct_url.json") or "{}")
        if "vcs_info" in direct_url:
            return {"distribution_commit": str(direct_url["vcs_info"]["commit_id"])}
        if "dir_info" not in direct_url:
            return {}
        folder = url2pathname(urlsplit(direct_url["url"]).path)
        runs_the_folders_own_code = direct_url["dir_info"].get("editable") is True
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return {}
    if not runs_the_folders_own_code:
        return {"distribution_folder": folder}
    return {"distribution_folder": folder, **_the_commit_a_folder_is_on(folder, ask_git_until)}


def _the_commit_a_folder_is_on(folder: str, ask_git_until: float) -> "dict[str, Any]":
    try:
        commit = _what_git_prints(folder, ask_git_until, "rev-parse", "--verify", "HEAD")
        changes = _what_git_prints(folder, ask_git_until, "status", "--porcelain", "--", ".")
    except (OSError, subprocess.SubprocessError):
        return {}
    return {
        "distribution_commit": commit,
        "distribution_changed_since_its_commit": changes != "",
    }


def _what_git_prints(folder: str, ask_git_until: float, *arguments: str) -> str:
    """What `git` prints of the repository holding `folder`, whatever repository
    this process's own environment names."""
    seconds_left = ask_git_until - time.monotonic()
    if seconds_left <= 0:
        raise subprocess.TimeoutExpired("git", 0)
    environment = {
        name: value for name, value in os.environ.items() if not name.startswith("GIT_")
    }
    return subprocess.run(
        ["git", "--no-optional-locks", *arguments],
        cwd=folder,
        env=environment,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=True,
        encoding="utf-8",
        errors="replace",
        timeout=seconds_left,
    ).stdout.strip()
