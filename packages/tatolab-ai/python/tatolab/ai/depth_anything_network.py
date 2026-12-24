# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Depth Anything as a torch module that takes one tensor and answers one, the shape a model is
compiled in. Imports torch, so a node's module imports it only once the node runs."""

from __future__ import annotations

from typing import Any

import torch

__all__ = ["DepthAnythingNetwork"]


class DepthAnythingNetwork(torch.nn.Module):
    """Answers relative inverse depth, larger nearer, for pictures laid out NCHW."""

    def __init__(self, depth_anything: Any) -> None:
        super().__init__()
        self.depth_anything = depth_anything

    def forward(self, pixel_values: torch.Tensor) -> torch.Tensor:
        return self.depth_anything(pixel_values=pixel_values).predicted_depth
