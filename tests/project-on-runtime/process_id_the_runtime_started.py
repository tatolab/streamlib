# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The process ids the runtime knows this interpreter by."""

import os
import sys


def _runs_beneath_its_venvs_launcher() -> bool:
    """Whether a venv's `python.exe` started this interpreter: on Windows that file is a launcher,
    which runs the interpreter the venv was made from as its child."""
    return sys.platform == "win32" and sys.prefix != sys.base_prefix


def process_id_the_runtime_started() -> int:
    """The process the runtime started and logged to run this interpreter: this one, or on Windows
    the launcher above it."""
    return os.getppid() if _runs_beneath_its_venvs_launcher() else os.getpid()


def parent_of_the_process_the_runtime_started() -> int:
    """The parent of `process_id_the_runtime_started`."""
    if not _runs_beneath_its_venvs_launcher():
        return os.getppid()
    from platform_the_suite_runs_on import parent_process_id_of

    return parent_process_id_of(os.getppid())
