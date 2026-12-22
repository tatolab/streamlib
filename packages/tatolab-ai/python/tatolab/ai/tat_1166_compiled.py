# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""TAT-1166 experiment: a model's network in a compiled form, called like the torch one it replaces."""

from __future__ import annotations

import os
import sys
from collections.abc import Callable
from typing import Any

from tatolab.sdk import log

SCRATCH = os.path.expanduser("~/worktrees/scratch/tat-1166")


def compiled_form_of(form: str, network: Callable[[Any], Any]) -> Callable[[Any], Any]:
    """`form` is "" for the network as it is, a torch.compile mode, or a saved TensorRT engine's path."""
    import torch

    if not form:
        return network
    if not form.endswith(".engine"):
        os.environ["TORCHINDUCTOR_CACHE_DIR"] = f"{SCRATCH}/torch-cache-in-node"
        compiled = torch.compile(network, mode=form)

        def run_compiled(tensor: Any) -> Any:
            torch.compiler.cudagraph_mark_step_begin()
            return compiled(tensor)

        log.info("TAT-1166 compiled form", form=form)
        return run_compiled
    sys.path.append(f"{SCRATCH}/tensorrt-venv/lib/python3.12/site-packages")
    import tensorrt

    with open(form, "rb") as file:
        engine = tensorrt.Runtime(tensorrt.Logger(tensorrt.Logger.WARNING)).deserialize_cuda_engine(file.read())
    context = engine.create_execution_context()
    dtypes = {tensorrt.DataType.FLOAT: torch.float32, tensorrt.DataType.HALF: torch.float16}
    tensors = {}
    for index in range(engine.num_io_tensors):
        name = engine.get_tensor_name(index)
        tensors[name] = torch.empty(tuple(engine.get_tensor_shape(name)), dtype=dtypes[engine.get_tensor_dtype(name)], device="cuda")
        context.set_tensor_address(name, tensors[name].data_ptr())
    given = tensors.pop("pixel_values")
    (answer,) = tensors.values()

    def run_engine(tensor: Any) -> Any:
        given.copy_(tensor)
        if not context.execute_async_v3(torch.cuda.current_stream().cuda_stream):
            raise RuntimeError("TensorRT did not run the engine")
        return answer

    run_engine.engine = engine  # type: ignore[attr-defined]
    log.info("TAT-1166 compiled form", form=form, tensorrt=tensorrt.__version__, dtype=str(given.dtype))
    return run_engine
