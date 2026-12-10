# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only
# no-print-in-python ignores this file: stdout carries the one JSON document the runtime
# parses; neither stream is a log event.

"""The entry the runtime runs in a project's own interpreter to list what its OpenColorIO config
offers by name, for a client to offer as choices.

The runtime starts it as `<venv python> -I -m tatolab.stream._colour_config_listing_entry` with
the project directory as the working directory. stdout carries exactly one JSON object: the
config the project names, as `{"config": ..., "listing": {...}}` with `colour_config_listing`'s
names, or `{"config": ..., "failed_because": ...}` where it does not open. The exit code is 0
either way.
"""

from __future__ import annotations

import json
import os
import sys
from typing import Any

from .colour_config import colour_config_listing, open_colour_config, the_projects_colour_config

__all__ = ["main", "the_listing_of_the_projects_colour_config"]


def the_listing_of_the_projects_colour_config(project_directory: str) -> "dict[str, Any]":
    """The document the entry prints for the project at `project_directory`."""
    named = the_projects_colour_config(project_directory).name
    try:
        config = open_colour_config(named, project_directory)
    except ValueError as why:
        return {"config": named, "failed_because": str(why)}
    return {"config": named, "listing": colour_config_listing(config)}


def main() -> int:
    sys.stdout.write(json.dumps(the_listing_of_the_projects_colour_config(os.getcwd())))
    sys.stdout.write("\n")
    sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
