# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

# torch and the compilers come with the node that calls this, never with the SDK.
# pyright: reportMissingImports=false

"""Compiles a PyTorch model for an NVIDIA GPU with TensorRT: exported to ONNX, built into an
engine for this GPU, and run on the tensors torch holds without a copy."""

from __future__ import annotations

import sys
from collections.abc import Callable, Sequence
from importlib.util import find_spec
from pathlib import Path
from typing import Any

NAME = "TensorRT"
SUFFIX = ".engine"

#: How long the builder searches for the fastest engine, 0 to 5. Measured on an RTX 3090, 1 builds
#: a depth model in 21 s instead of the default's 80 s for an engine 6 % slower, and 0 builds a
#: segmenter that runs seven times slower than PyTorch.
_OPTIMIZATION_LEVEL = 1

#: Where in the build each phase that reports useful steps begins and ends, as a share of it.
_SHARE_OF_THE_BUILD_BY_PHASE = {
    "Timing graph nodes": (0.0, 0.7),
    "Timing tensor reformats": (0.7, 1.0),
}

_PACKAGES = ("tensorrt", "onnx", "onnxscript")


#: The oldest CUDA generation TensorRT runs on, major then minor: the GTX 16 and RTX 20 series.
_OLDEST_CUDA_GENERATION = (7, 5)


def why_the_gpu_is_too_old() -> str | None:
    """Why TensorRT can't run on this GPU, or `None` where it can."""
    import torch

    major, minor = torch.cuda.get_device_capability()
    if (major, minor) >= _OLDEST_CUDA_GENERATION:
        return None
    oldest_major, oldest_minor = _OLDEST_CUDA_GENERATION
    return (
        f"{torch.cuda.get_device_name()} is too old for {NAME}: it is of CUDA generation "
        f"{major}.{minor}, and {NAME} runs on {oldest_major}.{oldest_minor} and newer"
    )


def missing_packages() -> list[str]:
    """The packages a build or a run needs that this environment lacks."""
    return [package for package in _PACKAGES if find_spec(package) is None]


def built_for() -> list[str]:
    """What an engine is tied to besides the model: this system, this GPU, and the versions of
    TensorRT and CUDA."""
    import tensorrt
    import torch

    return [
        NAME,
        tensorrt.__version__,
        f"level {_OPTIMIZATION_LEVEL}",
        sys.platform,
        torch.cuda.get_device_name(),
        str(torch.cuda.get_device_capability()),
        str(torch.version.cuda),
    ]


def build(
    model: Any,
    example_inputs: Sequence[Any],
    directory: Path,
    built: Path,
    tell_share_done: Callable[[float], None],
) -> None:
    """Build `model`'s engine for inputs like `example_inputs` into the file `built`."""
    import tensorrt
    import torch

    onnx_file = directory / "model.onnx"
    with torch.no_grad():
        torch.onnx.export(
            model,
            tuple(example_inputs),
            str(onnx_file),
            input_names=[f"input_{index}" for index in range(len(example_inputs))],
            dynamo=True,
            # Weights beside the graph, as a graph file holds 2 GB at most.
            external_data=True,
        )
    # The export's copy of the model leaves the GPU before the builder measures on it.
    model.cpu()
    torch.cuda.empty_cache()

    logger = tensorrt.Logger(tensorrt.Logger.ERROR)
    builder = tensorrt.Builder(logger)
    network = builder.create_network()
    parser = tensorrt.OnnxParser(network, logger)
    if not parser.parse(onnx_file.read_bytes(), path=str(onnx_file)):
        raise RuntimeError(
            "TensorRT can't read it: "
            + "; ".join(str(parser.get_error(index)) for index in range(parser.num_errors))
        )

    class ProgressOfTheTimedPhases(tensorrt.IProgressMonitor):
        """Tells how far the two phases are that take nearly all of a build. TensorRT may rename
        them, and a build then tells nothing. Each call answers `True` for the build to go on."""

        def __init__(self) -> None:
            tensorrt.IProgressMonitor.__init__(self)
            self.steps_by_phase: dict[str, int] = {}

        def phase_start(self, phase: str, parent: str | None, steps: int) -> bool:
            self.steps_by_phase[phase] = steps
            return True

        def step_complete(self, phase: str, step: int) -> bool:
            if phase in _SHARE_OF_THE_BUILD_BY_PHASE:
                begins, ends = _SHARE_OF_THE_BUILD_BY_PHASE[phase]
                done = min((step + 1) / max(self.steps_by_phase[phase], 1), 1.0)
                tell_share_done(round(begins + (ends - begins) * done, 3))
            return True

        def phase_finish(self, phase: str) -> None:
            pass

    config = builder.create_builder_config()
    config.builder_optimization_level = _OPTIMIZATION_LEVEL
    progress = ProgressOfTheTimedPhases()
    config.progress_monitor = progress
    engine = builder.build_serialized_network(network, config)
    if engine is None:
        raise RuntimeError("TensorRT could not build it")
    built.write_bytes(engine)


def loaded(
    kept_form: Path, input_forms: Sequence[tuple[Any, Any, Any]]
) -> Callable[[Sequence[Any]], tuple[Any, ...]]:
    """The engine kept in `kept_form`, as a function from the model's inputs to its answers."""
    import tensorrt
    import torch

    device = input_forms[0][2]
    runtime = tensorrt.Runtime(tensorrt.Logger(tensorrt.Logger.ERROR))
    engine = runtime.deserialize_cuda_engine(kept_form.read_bytes())
    if engine is None:
        # A file cut short by a full disk would otherwise be read again at every start.
        kept_form.unlink(missing_ok=True)
        raise RuntimeError(f"TensorRT did not load {kept_form}")
    dtype_of = {
        tensorrt.DataType.FLOAT: torch.float32,
        tensorrt.DataType.HALF: torch.float16,
        tensorrt.DataType.BF16: torch.bfloat16,
        tensorrt.DataType.INT64: torch.int64,
        tensorrt.DataType.INT32: torch.int32,
        tensorrt.DataType.INT8: torch.int8,
        tensorrt.DataType.UINT8: torch.uint8,
        tensorrt.DataType.BOOL: torch.bool,
    }
    names = [engine.get_tensor_name(index) for index in range(engine.num_io_tensors)]
    input_names = [f"input_{index}" for index in range(len(input_forms))]
    answers_made_as = [
        (name, tuple(engine.get_tensor_shape(name)), dtype_of[engine.get_tensor_dtype(name)])
        for name in names
        if engine.get_tensor_mode(name) == tensorrt.TensorIOMode.OUTPUT
    ]
    context = engine.create_execution_context()

    # `runtime` and `engine` are held for as long as the context made from them.
    def run(inputs: Sequence[Any], _held: Any = (runtime, engine)) -> tuple[Any, ...]:
        read = [tensor.contiguous() for tensor in inputs]
        for name, tensor in zip(input_names, read, strict=True):
            # An engine has no input for one the model never reads.
            if name in names:
                context.set_tensor_address(name, tensor.data_ptr())
        answers = []
        for name, shape, dtype in answers_made_as:
            answer = torch.empty(shape, dtype=dtype, device=device)
            context.set_tensor_address(name, answer.data_ptr())
            answers.append(answer)
        if not context.execute_async_v3(torch.cuda.current_stream(device).cuda_stream):
            raise RuntimeError("TensorRT did not run the model")
        return tuple(answers)

    return run
