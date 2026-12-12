# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The clock a one-comp project of the suite runs on, named beside the comp's generator.

A comp names no clock: every comp runs on the one its project's `tatolab-project.json` names.
`runs_on_the_project_clock(...)` marks a suite `@graph_generator` with the clock the project
written for it names, and `project_runs_on_tatolabd` writes it into that project file.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any, TypeVar

#: The attribute a marked generator carries its project's clock under.
PROJECT_CLOCK_ATTRIBUTE = "__suite_project_clock__"

Generator = TypeVar("Generator", bound=Callable[..., Any])


def scaled_project_clock(
    scale: float, step_ns: "int | None" = None
) -> "dict[str, Any]":
    """A scaled clock as `tatolab-project.json` names it: `scale` project seconds per machine second."""
    clock: "dict[str, Any]" = {"mode": "scaled", "scale": float(scale)}
    if step_ns is not None:
        clock["step_ns"] = step_ns
    return clock


def stepped_project_clock(
    step_ns: int, *, pace: "float | None" = None, stop_after_steps: "int | None" = None
) -> "dict[str, Any]":
    """A stepped clock as `tatolab-project.json` names it."""
    return {
        "mode": "stepped",
        "step_ns": step_ns,
        "pace": None if pace is None else float(pace),
        "stop_after_steps": stop_after_steps,
    }


def runs_on_the_project_clock(
    clock: "dict[str, Any]",
) -> "Callable[[Generator], Generator]":
    """Mark a suite `@graph_generator` with the clock its one-comp project names."""

    def mark(generator: Generator) -> Generator:
        setattr(generator, PROJECT_CLOCK_ATTRIBUTE, clock)
        return generator

    return mark


def project_clock_of(generator: Callable[..., Any]) -> "dict[str, Any] | None":
    """The clock `generator`'s one-comp project names, or `None` for the machine's clock."""
    return getattr(generator, PROJECT_CLOCK_ATTRIBUTE, None)
