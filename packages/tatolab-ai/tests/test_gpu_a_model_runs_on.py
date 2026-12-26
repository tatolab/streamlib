# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Which GPU a model runs on, and what a node says of a machine whose GPU can't run it."""

from __future__ import annotations

import sys
from types import SimpleNamespace

import pytest
from tatolab.ai.gpu_a_model_runs_on import gpu_a_model_runs_on

CUDA_DEVICE = SimpleNamespace(type="cuda")


def torch_that_finds(
    monkeypatch: pytest.MonkeyPatch,
    *,
    built_for: object,
    available: bool,
    capability: tuple[int, int] = (6, 1),
    architectures: tuple[str, ...] = (),
) -> None:
    monkeypatch.setitem(
        sys.modules,
        "torch",
        SimpleNamespace(
            __version__="2.15.0",
            accelerator=SimpleNamespace(
                current_accelerator=lambda check_available: (
                    built_for if available or not check_available else None
                )
            ),
            cuda=SimpleNamespace(
                get_arch_list=lambda: list(architectures),
                get_device_capability=lambda: capability,
                get_device_name=lambda: "NVIDIA GeForce GTX 1080",
            ),
        ),
    )


def test_a_gpu_the_build_holds_code_for_is_the_one(monkeypatch: pytest.MonkeyPatch) -> None:
    torch_that_finds(
        monkeypatch, built_for=CUDA_DEVICE, available=True, architectures=("sm_50", "sm_100")
    )
    assert gpu_a_model_runs_on("Estimate depth") is CUDA_DEVICE


def test_a_gpu_older_than_the_build_is_named(monkeypatch: pytest.MonkeyPatch) -> None:
    torch_that_finds(
        monkeypatch, built_for=CUDA_DEVICE, available=True, architectures=("sm_100", "sm_75")
    )
    with pytest.raises(RuntimeError) as refused:
        gpu_a_model_runs_on("Estimate depth")
    assert str(refused.value) == (
        "Estimate depth can't run here: NVIDIA GeForce GTX 1080 is of CUDA generation 6.1, and "
        "PyTorch 2.15.0 runs on 7.5 and newer"
    )


def test_a_build_for_the_cpu_alone_is_named(monkeypatch: pytest.MonkeyPatch) -> None:
    torch_that_finds(monkeypatch, built_for=None, available=False)
    with pytest.raises(RuntimeError, match="Estimate depth needs a GPU, .*runs on the CPU alone"):
        gpu_a_model_runs_on("Estimate depth")


def test_a_machine_with_no_gpu_for_the_build_is_told_so(monkeypatch: pytest.MonkeyPatch) -> None:
    torch_that_finds(monkeypatch, built_for=CUDA_DEVICE, available=False)
    with pytest.raises(RuntimeError, match="finds none it can use: it takes an NVIDIA GPU"):
        gpu_a_model_runs_on("Estimate depth")
