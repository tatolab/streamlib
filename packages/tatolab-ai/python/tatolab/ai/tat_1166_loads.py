# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: synthetic torch loads with random weights, each a list of chunks run in order."""

from __future__ import annotations

import json
import os
from typing import Any, Callable

SPEC_FILE = os.path.expanduser("~/worktrees/scratch/tat-1166/loads.json")


class Load:
    """One step is `chunks` run in order; each chunk hands its state to the next, the last to the next step."""

    def __init__(self, kind: str, spec: "dict[str, Any]") -> None:
        import torch
        import torch.nn as nn

        torch.manual_seed(1166)
        torch.backends.cuda.matmul.allow_tf32 = True
        self.kind, self.spec, device = kind, spec, "cuda"
        if kind == "B":
            n = spec["n"]
            self.weights = [torch.randn(n, n, device=device, dtype=torch.float32) / n**0.5 for _ in range(2)]
            self.state = torch.randn(n, n, device=device, dtype=torch.float32)
            self.into = torch.empty_like(self.state)
            self.chunks: "list[Callable[[], None]]" = [self._multiply(i) for i in range(spec["layers"])]
            return
        dtype = torch.float32 if kind == "D" else torch.float16
        width, tokens, batch = spec["width"], spec["tokens"], spec["batch"]

        class Block(nn.Module):
            def __init__(self) -> None:
                super().__init__()
                self.norm1, self.norm2 = nn.LayerNorm(width), nn.LayerNorm(width)
                self.qkv, self.out = nn.Linear(width, 3 * width), nn.Linear(width, width)
                self.up, self.down = nn.Linear(width, 4 * width), nn.Linear(4 * width, width)

            def forward(self, x: Any) -> Any:
                b, t, w = x.shape
                q, k, v = self.qkv(self.norm1(x)).view(b, t, 3, w // 64, 64).permute(2, 0, 3, 1, 4)
                x = x + self.out(nn.functional.scaled_dot_product_attention(q, k, v).transpose(1, 2).reshape(b, t, w))
                return x + self.down(nn.functional.gelu(self.up(self.norm2(x))))

        self.blocks = nn.ModuleList(Block() for _ in range(spec["layers"])).to(device=device, dtype=dtype)
        self.state = torch.randn(batch, tokens, width, device=device, dtype=dtype)
        self.start = self.state.clone()
        if kind == "D":
            self.blocks.train()
            per = spec["layers_per_chunk"]
            groups = [self.blocks[i : i + per] for i in range(0, spec["layers"], per)]
            self.optimizers = [torch.optim.AdamW(group.parameters(), lr=1e-5) for group in groups]
            self.target = torch.randn_like(self.state)
            self.entered: "list[Any]" = [None] * len(groups)
            self.left: "list[Any]" = [None] * len(groups)
            last = len(groups) - 1
            self.chunks = [
                *(self._train_forward(groups, i) for i in range(len(groups))),
                *(self._train_backward(i, i == last) for i in reversed(range(len(groups)))),
                *(self._train_step(i) for i in range(len(groups))),
            ]
            return
        self.blocks.eval()
        per = spec["layers_per_chunk"]
        self.chunks = [self._forward(i, min(i + per, spec["layers"])) for i in range(0, spec["layers"], per)]

    def _multiply(self, index: int) -> "Callable[[], None]":
        def run() -> None:
            import torch

            torch.matmul(self.state, self.weights[index % 2], out=self.into)
            self.state, self.into = self.into, self.state

        return run

    def _forward(self, first: int, last: int) -> "Callable[[], None]":
        def run() -> None:
            import torch

            with torch.inference_mode():
                x = (self.start if self.kind == "A" else self.state) if first == 0 else self.passing
                for block in self.blocks[first:last]:
                    x = block(x)
                self.passing = x
                if last == len(self.blocks):
                    # C feeds each step the one before, scaled so it never grows without bound.
                    self.state = x / x.float().std().to(x.dtype)

        return run

    def _train_forward(self, groups: Any, index: int) -> "Callable[[], None]":
        def run() -> None:
            x = (self.start if index == 0 else self.left[index - 1]).detach().requires_grad_(True)
            self.entered[index] = x
            for block in groups[index]:
                x = block(x)
            self.left[index] = x

        return run

    def _train_backward(self, index: int, is_last: bool) -> "Callable[[], None]":
        def run() -> None:
            if is_last:
                (self.left[index] - self.target).square().mean().backward()
            else:
                self.left[index].backward(self.entered[index + 1].grad)

        return run

    def _train_step(self, index: int) -> "Callable[[], None]":
        def run() -> None:
            self.optimizers[index].step()
            self.optimizers[index].zero_grad(set_to_none=True)

        return run


def load_of(kind: str) -> Load:
    with open(SPEC_FILE) as file:
        return Load(kind, json.load(file)[kind]["spec"])
