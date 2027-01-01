# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The folder and the Git commit an installed distribution came from, as its
`direct_url.json` and that folder's repository state them."""

from __future__ import annotations

import json
import os
import subprocess
from importlib import metadata
from typing import Any
from urllib.parse import urlsplit
from urllib.request import url2pathname

_SECONDS_GIT_MAY_TAKE = 5


def where_a_distribution_was_installed_from(
    distribution: metadata.Distribution,
) -> "dict[str, Any]":
    """`distribution_commit`, `distribution_folder` and
    `distribution_changed_since_its_commit`, each only where it is known: none
    for a distribution an index served."""
    try:
        direct_url = json.loads(distribution.read_text("direct_url.json") or "{}")
        if "vcs_info" in direct_url:
            return {"distribution_commit": str(direct_url["vcs_info"]["commit_id"])}
        if "dir_info" not in direct_url:
            return {}
        folder = url2pathname(urlsplit(direct_url["url"]).path)
    except (OSError, ValueError, KeyError, TypeError):
        return {}
    return {"distribution_folder": folder, **_the_commit_a_folder_is_on(folder)}


def _the_commit_a_folder_is_on(folder: str) -> "dict[str, Any]":
    try:
        commit = _what_git_prints(folder, "rev-parse", "--verify", "HEAD")
        changes = _what_git_prints(folder, "status", "--porcelain", "--", ".")
    except (OSError, subprocess.SubprocessError):
        return {}
    return {
        "distribution_commit": commit,
        "distribution_changed_since_its_commit": changes != "",
    }


def _what_git_prints(folder: str, *arguments: str) -> str:
    """What `git` prints of the repository holding `folder`, whatever repository
    this process's own environment names."""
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
        timeout=_SECONDS_GIT_MAY_TAKE,
    ).stdout.strip()
