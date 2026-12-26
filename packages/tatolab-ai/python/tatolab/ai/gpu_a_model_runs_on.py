# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The GPU a model node's model runs on, or why there is none."""

from __future__ import annotations

from typing import Any

__all__ = ["gpu_a_model_runs_on"]


def gpu_a_model_runs_on(node_label: str) -> Any:
    """The `torch.device` a frame's DLPack capsule imports onto. Raises, saying what the machine
    lacks, where torch has no GPU or the GPU is older than the ones this torch runs on."""
    import torch

    device = torch.accelerator.current_accelerator(check_available=True)
    if device is None:
        raise RuntimeError(f"{node_label} needs a GPU, and {_why_torch_has_none(torch)}")
    if device.type == "cuda":
        too_old = _why_the_gpu_is_too_old(torch)
        if too_old is not None:
            raise RuntimeError(f"{node_label} can't run here: {too_old}")
    return device


def _why_torch_has_none(torch: Any) -> str:
    if torch.accelerator.current_accelerator(check_available=False) is None:
        return f"PyTorch {torch.__version__} is a build that runs on the CPU alone"
    return (
        f"PyTorch {torch.__version__} finds none it can use: it takes an NVIDIA GPU and its "
        "driver, or a Mac's own GPU"
    )


def _why_the_gpu_is_too_old(torch: Any) -> str | None:
    """`None` for a GPU this torch has code for. Its builds name each GPU generation they hold code
    for `sm_<major><minor>`, and run on every later one."""
    generations_built_for = [
        divmod(int(architecture.removeprefix("sm_")), 10)
        for architecture in torch.cuda.get_arch_list()
        if architecture.removeprefix("sm_").isdigit()
    ]
    generation = torch.cuda.get_device_capability()
    if not generations_built_for or tuple(generation) >= min(generations_built_for):
        return None
    oldest_major, oldest_minor = min(generations_built_for)
    return (
        f"{torch.cuda.get_device_name()} is of CUDA generation {generation[0]}.{generation[1]}, "
        f"and PyTorch {torch.__version__} runs on {oldest_major}.{oldest_minor} and newer"
    )
