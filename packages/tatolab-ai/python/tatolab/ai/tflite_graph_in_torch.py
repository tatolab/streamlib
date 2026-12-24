# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A float32 TFLite model's graph, run op by op in torch on whichever device its weights are on,
so a MediaPipe model reads a frame where the engine left it, on the GPU.

Tensors keep TFLite's NHWC layout between ops, so a reshape, a transpose or a reduction means
what the graph says; a convolution or a resize views its input as NCHW for torch and its answer
back as NHWC. Only the ops `TFLITE_OPS_RUN_IN_TORCH` names run: a model that uses any other is
refused when it loads, naming the op.
"""

from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import numpy
import torch

__all__ = [
    "TFLITE_OPS_RUN_IN_TORCH",
    "TfliteGraphInTorch",
    "TfliteModelNotRunInTorch",
    "same_padding",
]

#: The TFLite builtin ops a graph may use, by their schema names.
TFLITE_OPS_RUN_IN_TORCH = (
    "ADD",
    "CONV_2D",
    "DEPTHWISE_CONV_2D",
    "MUL",
    "RESHAPE",
    "RESIZE_BILINEAR",
    "RESIZE_NEAREST_NEIGHBOR",
    "SOFTMAX",
    "SUM",
    "TRANSPOSE",
    "TRANSPOSE_CONV",
)

_TFLITE_FLOAT32 = 0
_TFLITE_INT32 = 2
_TFLITE_PADDING_SAME = 0


class TfliteModelNotRunInTorch(Exception):
    """A TFLite model this runner cannot run: an op, an op's option, a constant's type or a graph
    shape it has no torch for."""


def same_padding(
    extent: int, kernel: int, stride: int, dilation: int = 1
) -> tuple[int, int]:
    """TFLite's SAME padding before and after one axis of `extent`: the output is
    `ceil(extent / stride)` long, and an odd total puts the extra pixel after."""
    output_extent = -(-extent // stride)
    total = max((output_extent - 1) * stride + (kernel - 1) * dilation + 1 - extent, 0)
    return total // 2, total - total // 2


@dataclass(frozen=True)
class ConvolutionOptions:
    """A CONV_2D's or a DEPTHWISE_CONV_2D's options."""

    stride_h: int
    stride_w: int
    dilation_h: int
    dilation_w: int
    same_padding: bool
    fused_activation: int


@dataclass(frozen=True)
class TransposeConvolutionOptions:
    """A TRANSPOSE_CONV's options."""

    stride_h: int
    stride_w: int
    same_padding: bool
    fused_activation: int


@dataclass(frozen=True)
class ElementwiseOptions:
    """An ADD's or a MUL's options."""

    fused_activation: int


@dataclass(frozen=True)
class SoftmaxOptions:
    beta: float


@dataclass(frozen=True)
class SumOptions:
    keep_dims: bool


TfliteOperatorOptions = (
    ConvolutionOptions
    | TransposeConvolutionOptions
    | ElementwiseOptions
    | SoftmaxOptions
    | SumOptions
    | None
)


@dataclass(frozen=True)
class TfliteGraphOperator:
    """One op of the graph: its schema name, the graph indices of the tensors it reads and
    writes, and the options it runs with."""

    name: str
    inputs: tuple[int, ...]
    outputs: tuple[int, ...]
    options: TfliteOperatorOptions


#: The fused activations a graph may use: none, ReLU, ReLU clamped to -1..1, ReLU6 and tanh.
_FUSED_ACTIVATIONS_RUN_IN_TORCH = (0, 1, 2, 3, 4)


def _fused_activation_of(name: str, options: Any) -> int:
    """The fused activation of op `name`, refused when the model loads if it has no torch."""
    fused_activation = options.FusedActivationFunction()
    if fused_activation not in _FUSED_ACTIVATIONS_RUN_IN_TORCH:
        raise TfliteModelNotRunInTorch(
            f"{name} with fused activation {fused_activation}"
        )
    return fused_activation


def _activation(fused_activation: int) -> Callable[[Any], Any]:
    functional = torch.nn.functional
    if fused_activation == 0:
        return lambda tensor: tensor
    if fused_activation == 1:
        return functional.relu
    if fused_activation == 2:
        return lambda tensor: tensor.clamp(-1.0, 1.0)
    if fused_activation == 3:
        return functional.relu6
    if fused_activation == 4:
        return torch.tanh
    raise TfliteModelNotRunInTorch(f"fused activation {fused_activation}")


class TfliteGraphInTorch(torch.nn.Module):
    """The first subgraph of the float32 TFLite model at `model_path`, its weights on `device`
    as `dtype`. Calling it with the graph's one input, NHWC, on any device, answers its one
    output, NHWC, on `device`."""

    def __init__(self, model_path: Path, device: Any, dtype: Any) -> None:
        import tflite as tflite_schema

        super().__init__()
        # The schema's generated readers answer `None` for a table the file leaves out, and a
        # well-formed model leaves out none this reads.
        tflite: Any = tflite_schema
        model_bytes = model_path.read_bytes()
        model = tflite.Model.GetRootAsModel(model_bytes, 0)
        graph = model.Subgraphs(0)
        op_names = {
            code: name
            for name, code in vars(tflite.BuiltinOperator).items()
            if not name.startswith("_")
        }
        if graph.InputsLength() != 1 or graph.OutputsLength() != 1:
            raise TfliteModelNotRunInTorch(
                f"{model_path.name} takes {graph.InputsLength()} inputs and answers "
                f"{graph.OutputsLength()} outputs, not one of each"
            )
        self._input = graph.Inputs(0)
        self._output = graph.Outputs(0)
        self._weight_name_by_graph_index: dict[int, str] = {}
        self._constant_by_graph_index: dict[int, numpy.ndarray] = {}
        for tensor_index in range(graph.TensorsLength()):
            tensor = graph.Tensors(tensor_index)
            buffer = model.Buffers(tensor.Buffer())
            if buffer.DataLength():
                data = buffer.DataAsNumpy().tobytes()
            elif buffer.Offset() > 1:
                data = model_bytes[buffer.Offset() : buffer.Offset() + buffer.Size()]
            else:
                continue
            shape = (
                tuple(int(side) for side in tensor.ShapeAsNumpy())
                if tensor.ShapeLength()
                else ()
            )
            if tensor.Type() == _TFLITE_FLOAT32:
                constant = numpy.frombuffer(data, dtype=numpy.float32).reshape(shape)
            elif tensor.Type() == _TFLITE_INT32:
                constant = numpy.frombuffer(data, dtype=numpy.int32).reshape(shape)
            else:
                raise TfliteModelNotRunInTorch(
                    f"{model_path.name} holds a constant of TFLite type {tensor.Type()}; only "
                    "float32 and int32 constants are read"
                )
            self._constant_by_graph_index[tensor_index] = constant
        self._operators: list[TfliteGraphOperator] = []
        for op_index in range(graph.OperatorsLength()):
            op = graph.Operators(op_index)
            code = model.OperatorCodes(op.OpcodeIndex())
            name = op_names.get(
                max(code.BuiltinCode(), code.DeprecatedBuiltinCode()), "CUSTOM"
            )
            if name not in TFLITE_OPS_RUN_IN_TORCH:
                raise TfliteModelNotRunInTorch(
                    f"{model_path.name} uses the TFLite op {name}, which has no torch here"
                )
            self._operators.append(
                TfliteGraphOperator(
                    name=name,
                    inputs=tuple(int(index) for index in op.InputsAsNumpy()),
                    outputs=tuple(int(index) for index in op.OutputsAsNumpy()),
                    options=_options_of(tflite, name, op.BuiltinOptions()),
                )
            )
        self._prepare_weights(device, dtype)

    def _prepare_weights(self, device: Any, dtype: Any) -> None:
        """Each float32 constant as torch takes it: a convolution's filter in torch's layout,
        the rest as they are, on `device` as `dtype`. int32 constants, the shapes,
        permutations and axes ops read, stay numpy."""
        filter_layout_of: dict[int, str] = {}
        for operator in self._operators:
            if operator.name == "CONV_2D":
                filter_layout_of[operator.inputs[1]] = "conv"
            elif operator.name == "DEPTHWISE_CONV_2D":
                filter_layout_of[operator.inputs[1]] = "depthwise"
            elif operator.name == "TRANSPOSE_CONV":
                filter_layout_of[operator.inputs[1]] = "transpose_conv"
        for tensor_index, constant in self._constant_by_graph_index.items():
            if constant.dtype != numpy.float32:
                continue
            layout = filter_layout_of.get(tensor_index)
            if layout == "conv":
                # [out, height, width, in] to [out, in, height, width].
                constant = constant.transpose(0, 3, 1, 2)
            elif layout in ("depthwise", "transpose_conv"):
                # Depthwise [1, height, width, channels] to [channels, 1, height, width];
                # transpose [out, height, width, in] to [in, out, height, width].
                constant = constant.transpose(3, 0, 1, 2)
            weight_name = f"weight_{tensor_index}"
            self.register_buffer(
                weight_name,
                torch.from_numpy(numpy.array(constant, order="C")).to(
                    device=device, dtype=dtype
                ),
            )
            self._weight_name_by_graph_index[tensor_index] = weight_name

    def forward(self, nhwc_input: Any) -> Any:
        functional = torch.nn.functional
        constant_of = self._constant_by_graph_index
        tensor_by_graph_index: dict[int, Any] = {
            index: getattr(self, name)
            for index, name in self._weight_name_by_graph_index.items()
        }
        # Where the weights are now, as a module may be moved once it is made.
        weight = next(self.buffers())
        tensor_by_graph_index[self._input] = nhwc_input.to(
            device=weight.device, dtype=weight.dtype
        )

        def as_nchw(tensor: Any) -> Any:
            return tensor.permute(0, 3, 1, 2)

        def as_nhwc(tensor: Any) -> Any:
            return tensor.permute(0, 2, 3, 1)

        def optional_input(operator: TfliteGraphOperator, position: int) -> Any:
            if len(operator.inputs) > position and operator.inputs[position] >= 0:
                return tensor_by_graph_index[operator.inputs[position]]
            return None

        for operator in self._operators:
            inputs = operator.inputs
            options = operator.options
            if isinstance(options, ConvolutionOptions):
                source = as_nchw(tensor_by_graph_index[inputs[0]])
                weight = tensor_by_graph_index[inputs[1]]
                if options.same_padding:
                    top, bottom = same_padding(
                        source.shape[2],
                        weight.shape[2],
                        options.stride_h,
                        options.dilation_h,
                    )
                    left, right = same_padding(
                        source.shape[3],
                        weight.shape[3],
                        options.stride_w,
                        options.dilation_w,
                    )
                    if top or bottom or left or right:
                        source = functional.pad(source, (left, right, top, bottom))
                answer = functional.conv2d(
                    source,
                    weight,
                    optional_input(operator, 2),
                    stride=(options.stride_h, options.stride_w),
                    dilation=(options.dilation_h, options.dilation_w),
                    groups=source.shape[1]
                    if operator.name == "DEPTHWISE_CONV_2D"
                    else 1,
                )
                answer = _activation(options.fused_activation)(as_nhwc(answer))
            elif isinstance(options, TransposeConvolutionOptions):
                output_shape = constant_of[inputs[0]]
                answer = functional.conv_transpose2d(
                    as_nchw(tensor_by_graph_index[inputs[2]]),
                    tensor_by_graph_index[inputs[1]],
                    optional_input(operator, 3),
                    stride=(options.stride_h, options.stride_w),
                )
                height, width = int(output_shape[1]), int(output_shape[2])
                top = (answer.shape[2] - height) // 2 if options.same_padding else 0
                left = (answer.shape[3] - width) // 2 if options.same_padding else 0
                answer = answer[:, :, top : top + height, left : left + width]
                answer = _activation(options.fused_activation)(as_nhwc(answer))
            elif isinstance(options, ElementwiseOptions):
                left_value = tensor_by_graph_index[inputs[0]]
                right_value = tensor_by_graph_index[inputs[1]]
                answer = (
                    left_value + right_value
                    if operator.name == "ADD"
                    else left_value * right_value
                )
                answer = _activation(options.fused_activation)(answer)
            elif isinstance(options, SoftmaxOptions):
                answer = torch.softmax(
                    tensor_by_graph_index[inputs[0]] * options.beta, dim=-1
                )
            elif isinstance(options, SumOptions):
                axes = [int(axis) for axis in numpy.atleast_1d(constant_of[inputs[1]])]
                answer = tensor_by_graph_index[inputs[0]].sum(
                    dim=axes, keepdim=options.keep_dims
                )
            elif operator.name == "RESHAPE":
                shape = [int(side) for side in constant_of[inputs[1]]]
                answer = tensor_by_graph_index[inputs[0]].reshape(shape)
            elif operator.name == "TRANSPOSE":
                permutation = [int(axis) for axis in constant_of[inputs[1]]]
                answer = tensor_by_graph_index[inputs[0]].permute(permutation)
            else:
                size = [int(side) for side in constant_of[inputs[1]]]
                source = as_nchw(tensor_by_graph_index[inputs[0]])
                if operator.name == "RESIZE_BILINEAR":
                    answer = functional.interpolate(
                        source, size=size, mode="bilinear", align_corners=False
                    )
                else:
                    answer = functional.interpolate(
                        source, size=size, mode="nearest-exact"
                    )
                answer = as_nhwc(answer)
            tensor_by_graph_index[operator.outputs[0]] = answer
        return tensor_by_graph_index[self._output]


def _options_of(tflite: Any, name: str, table: Any) -> TfliteOperatorOptions:
    """The options of op `name` this runner reads, refusing any it does not run."""

    def read(options_type: Any) -> Any:
        options = options_type()
        options.Init(table.Bytes, table.Pos)
        return options

    if name in ("CONV_2D", "DEPTHWISE_CONV_2D"):
        options = read(
            tflite.Conv2DOptions if name == "CONV_2D" else tflite.DepthwiseConv2DOptions
        )
        if name == "DEPTHWISE_CONV_2D" and options.DepthMultiplier() not in (0, 1):
            raise TfliteModelNotRunInTorch(
                f"DEPTHWISE_CONV_2D with depth multiplier {options.DepthMultiplier()}"
            )
        return ConvolutionOptions(
            stride_h=options.StrideH(),
            stride_w=options.StrideW(),
            dilation_h=options.DilationHFactor(),
            dilation_w=options.DilationWFactor(),
            same_padding=options.Padding() == _TFLITE_PADDING_SAME,
            fused_activation=_fused_activation_of(name, options),
        )
    if name == "TRANSPOSE_CONV":
        options = read(tflite.TransposeConvOptions)
        return TransposeConvolutionOptions(
            stride_h=options.StrideH(),
            stride_w=options.StrideW(),
            same_padding=options.Padding() == _TFLITE_PADDING_SAME,
            fused_activation=_fused_activation_of(name, options),
        )
    if name in ("ADD", "MUL"):
        options = read(tflite.AddOptions if name == "ADD" else tflite.MulOptions)
        return ElementwiseOptions(fused_activation=_fused_activation_of(name, options))
    if name == "SOFTMAX":
        return SoftmaxOptions(beta=read(tflite.SoftmaxOptions).Beta())
    if name == "SUM":
        return SumOptions(keep_dims=bool(read(tflite.ReducerOptions).KeepDims()))
    if name in ("RESIZE_BILINEAR", "RESIZE_NEAREST_NEIGHBOR"):
        options = read(
            tflite.ResizeBilinearOptions
            if name == "RESIZE_BILINEAR"
            else tflite.ResizeNearestNeighborOptions
        )
        if options.AlignCorners() or not options.HalfPixelCenters():
            raise TfliteModelNotRunInTorch(
                f"{name} without half-pixel centers, or with aligned corners"
            )
    return None
