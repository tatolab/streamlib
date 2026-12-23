# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""One project per tensor scenario: a Python tensor producer and its consumer,
each in a node interpreter of its own, the surface id crossing between
them."""

from typing import Any

from tatolab.sdk import CompBuilder, graph_generator
from tensor_storage_buffer_probes import (
    FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD,
    MINIMUM_INTERVAL_BETWEEN_HELD_TENSOR_PUBLISHES_NS,
    POOL_ROTATION_DEPTH,
    HeldTensorRereadingSink,
    PublishedTensorReadingSink,
    TensorPinPublishingSource,
    TensorPinReadingSink,
    TensorStorageBufferKernelBindingProbe,
    TensorStorageBufferPublishingSource,
    WritesOrderedDuringACudaGraphCaptureProbe,
)


def _wire_the_publishing_source_into(
    comp_builder: CompBuilder,
    source_input_values: dict[str, Any],
    sink_class: type,
    sink_input_values: dict[str, Any] | None = None,
) -> None:
    source = comp_builder.add(TensorStorageBufferPublishingSource, input_values=source_input_values)
    sink = comp_builder.add(sink_class, input_values=sink_input_values)
    comp_builder.connect(
        source.output("tensors_to_downstream"), sink.input("tensors_from_upstream")
    )


@graph_generator
def a_written_tensor_is_read_by_another_process(comp_builder: CompBuilder) -> None:
    """Exactly the pool's depth of tensors, so no slot is republished while
    the consumer may still be resolving it."""
    _wire_the_publishing_source_into(
        comp_builder,
        {"tensor_name": "model_input", "frames_to_publish": POOL_ROTATION_DEPTH},
        PublishedTensorReadingSink,
        {"tensor_name": "model_input"},
    )


@graph_generator
def an_odd_shaped_tensor_round_trips(comp_builder: CompBuilder) -> None:
    _wire_the_publishing_source_into(
        comp_builder,
        {"tensor_name": "odd", "frames_to_publish": POOL_ROTATION_DEPTH},
        PublishedTensorReadingSink,
        {"tensor_name": "odd"},
    )


@graph_generator
def a_reader_resolving_a_different_id_sees_different_values(comp_builder: CompBuilder) -> None:
    _wire_the_publishing_source_into(
        comp_builder,
        {"tensor_name": "model_input", "frames_to_publish": POOL_ROTATION_DEPTH},
        PublishedTensorReadingSink,
        {"tensor_name": "model_input", "resolve_the_previous_frames_id": True},
    )


@graph_generator
def a_held_tensor_is_never_rewritten(comp_builder: CompBuilder) -> None:
    _wire_the_publishing_source_into(
        comp_builder,
        {
            "tensor_name": "model_input",
            "frames_to_publish": FRAMES_PUBLISHED_WHILE_THE_FIRST_IS_HELD + 1,
            "minimum_interval_between_publishes_ns": (
                MINIMUM_INTERVAL_BETWEEN_HELD_TENSOR_PUBLISHES_NS
            ),
        },
        HeldTensorRereadingSink,
    )


@graph_generator
def a_kernel_binds_a_tensor_by_surface_id(comp_builder: CompBuilder) -> None:
    """One node interpreter, no link: the probe acquires its tensors and reports from
    `setup`."""
    comp_builder.add(TensorStorageBufferKernelBindingProbe)


@graph_generator
def a_tensor_on_a_typed_pin_is_read_in_place(comp_builder: CompBuilder) -> None:
    source = comp_builder.add(TensorPinPublishingSource)
    sink = comp_builder.add(TensorPinReadingSink)
    comp_builder.connect(source.output("tensor"), sink.input("tensor"))


@graph_generator
def writes_are_ordered_during_a_cuda_graph_capture(comp_builder: CompBuilder) -> None:
    comp_builder.add(WritesOrderedDuringACudaGraphCaptureProbe)


PROJECT_BY_SCENARIO = {
    "a_written_tensor_is_read_by_another_process": (
        a_written_tensor_is_read_by_another_process
    ),
    "an_odd_shaped_tensor_round_trips": an_odd_shaped_tensor_round_trips,
    "a_reader_resolving_a_different_id_sees_different_values": (
        a_reader_resolving_a_different_id_sees_different_values
    ),
    "a_held_tensor_is_never_rewritten": a_held_tensor_is_never_rewritten,
    "a_kernel_binds_a_tensor_by_surface_id": a_kernel_binds_a_tensor_by_surface_id,
    "a_tensor_on_a_typed_pin_is_read_in_place": a_tensor_on_a_typed_pin_is_read_in_place,
    "writes_are_ordered_during_a_cuda_graph_capture": (
        writes_are_ordered_during_a_cuda_graph_capture
    ),
}

