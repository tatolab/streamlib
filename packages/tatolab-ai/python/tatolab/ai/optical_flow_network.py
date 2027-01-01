# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""RAFT as a torch module that takes two pictures and answers one tensor, the shape a model is
compiled in. Imports torch, so a node's module imports it only once the node runs."""

from __future__ import annotations

from typing import Any

import torch
from torch.nn import functional
from torchvision.models.optical_flow.raft import CorrBlock

from .optical_flow_values import RAFT_FLOW_UPDATES

__all__ = ["OpticalFlowNetwork"]

#: How many of RAFT's input pixels one value of its features stands for, along each side.
_PIXELS_PER_FEATURE = 8


class OpticalFlowNetwork(torch.nn.Module):
    """Answers how far each pixel moved from the first picture to the second, `[1, 2, h, w]`
    in the pictures' pixels, for pictures laid out NCHW.

    torchvision's RAFT keeps the last call's correlations on itself and scales up the answer of
    every refinement. A module to compile holds nothing of a call, and the node reads the last
    answer alone, so RAFT's parts are run here.
    """

    def __init__(self, raft: Any) -> None:
        super().__init__()
        self.feature_encoder = raft.feature_encoder
        self.context_encoder = raft.context_encoder
        self.update_block = raft.update_block
        self.correlation_levels = raft.corr_block.num_levels
        self.correlation_radius = raft.corr_block.radius
        # On the module, as a compiled form is kept under a name made from a module's own values.
        self.flow_updates = RAFT_FLOW_UPDATES

    def forward(self, first: torch.Tensor, second: torch.Tensor) -> torch.Tensor:
        first_features, second_features = self.feature_encoder(
            torch.cat([first, second])
        ).chunk(2)
        correlations = CorrBlock(
            num_levels=self.correlation_levels, radius=self.correlation_radius
        )
        correlations.build_pyramid(first_features, second_features)

        context_features = self.context_encoder(first)
        hidden_channels = self.update_block.hidden_state_size
        hidden = torch.tanh(context_features[:, :hidden_channels])
        context = functional.relu(context_features[:, hidden_channels:])

        height, width = first_features.shape[-2:]
        down, right = torch.meshgrid(
            torch.arange(height, device=first.device),
            torch.arange(width, device=first.device),
            indexing="ij",
        )
        start = torch.stack([right, down])[None].to(first.dtype)
        position = start
        for _ in range(self.flow_updates):
            correlated = correlations.index_pyramid(centroids_coords=position)
            hidden, step = self.update_block(hidden, context, correlated, position - start)
            position = position + step
        return _PIXELS_PER_FEATURE * functional.interpolate(
            position - start,
            size=tuple(first.shape[-2:]),
            mode="bilinear",
            align_corners=True,
        )
