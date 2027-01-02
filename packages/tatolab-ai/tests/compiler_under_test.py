# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A stand-in for a compiler, for a model on the CPU: what it builds answers the model's own
answer plus a set amount, so a test can tell the compiled form from PyTorch's and see it refused."""

from __future__ import annotations

import os
import time
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

NAME = "compiler under test"
SUFFIX = ".built"

#: Each build adds a line here, read from the environment as builds run in other processes.
BUILDS_FILE_VARIABLE = "TATOLAB_TEST_BUILDS_FILE"
#: How the build goes: how far answers lie from PyTorch's, `fail`, or `hang`.
BUILD_VARIABLE = "TATOLAB_TEST_BUILD"
#: Why the GPU is too old, where a test says it is.
GPU_TOO_OLD_VARIABLE = "TATOLAB_TEST_GPU_TOO_OLD"


def why_the_gpu_is_too_old() -> str | None:
    return os.environ.get(GPU_TOO_OLD_VARIABLE)


def missing_packages() -> list[str]:
    return []


def built_for() -> list[str]:
    return [NAME]


def build(
    model: Any,
    example_inputs: Sequence[Any],
    directory: Path,
    built: Path,
    tell_share_done: Callable[[float], None],
) -> None:
    import torch

    with open(os.environ[BUILDS_FILE_VARIABLE], "a") as builds:
        builds.write(f"{os.getpid()}\n")
    how = os.environ[BUILD_VARIABLE]
    if len({id(tensor) for tensor in example_inputs}) != len(example_inputs):
        raise ValueError("an export takes one tensor given twice for a single input")
    print("a library's own words, not JSON", flush=True)
    tell_share_done(0.5)
    if how == "fail":
        raise ValueError("an operator it can't build")
    while how == "hang":
        time.sleep(0.05)
    # Every model under test scales its input, so what it answers to ones says all of it.
    with torch.no_grad():
        answer = model(*example_inputs)
    scale = (answer[0] if isinstance(answer, tuple) else answer)[0].item()
    torch.save((scale, float(how)), built)


def loaded(
    kept_form: Path, input_forms: Sequence[tuple[Any, Any, Any]]
) -> Callable[[Sequence[Any]], tuple[Any, ...]]:
    import torch

    scale, answers_off_by = torch.load(kept_form)

    def run(inputs: Sequence[Any]) -> tuple[Any, ...]:
        return (inputs[0] * scale + answers_off_by,)

    return run
