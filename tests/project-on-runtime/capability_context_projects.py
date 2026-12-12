# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The projects `test_capability_contexts.py` starts on `tatolabd`.

A context probe reports from its own hooks, so its project is the probe alone;
a timestamp or worker-thread scenario is a source into the sink that reports
what it read.
"""

from tatolab.sdk import CompBuilder, graph_generator

import capability_context_probes
from zero_argument_process_node import ZeroArgumentProcess


def _add_a_source_into_a_reporting_sink(
    comp_builder: CompBuilder, source_class: type, reporting_sink_class: type
) -> None:
    source = comp_builder.add(source_class)
    sink = comp_builder.add(reporting_sink_class)
    comp_builder.connect(source.output("bags_to_downstream"), sink.input("bags_from_upstream"))


@graph_generator
def setup_context_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.SetupContextProbe)


@graph_generator
def process_context_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.ProcessContextProbe)


@graph_generator
def fields_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.FieldsProbe)


@graph_generator
def time_probe_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.TimeProbe)


@graph_generator
def context_stasher_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.ContextStasher)


@graph_generator
def pixel_buffer_acquirer_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.PixelBufferAcquirer)


@graph_generator
def repeated_pixel_buffer_acquirer_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.RepeatedPixelBufferAcquirer)


@graph_generator
def worker_thread_privileged_constructor_alone(comp_builder: CompBuilder) -> None:
    comp_builder.add(capability_context_probes.WorkerThreadPrivilegedConstructor)


@graph_generator
def one_fields_probe_with_gain_and_label(comp_builder: CompBuilder) -> None:
    """A `FieldsProbe` added with a gain and a label."""
    comp_builder.add(
        capability_context_probes.FieldsProbe, input_values={"gain": 2.5, "label": "left"}
    )


@graph_generator
def an_explicitly_stamped_source_into_a_timestamp_collecting_sink(
    comp_builder: CompBuilder,
) -> None:
    _add_a_source_into_a_reporting_sink(
        comp_builder,
        capability_context_probes.ExplicitlyStampedSource,
        capability_context_probes.TimestampCollectingSink,
    )


@graph_generator
def a_default_stamped_source_into_a_timestamp_collecting_sink(
    comp_builder: CompBuilder,
) -> None:
    _add_a_source_into_a_reporting_sink(
        comp_builder,
        capability_context_probes.DefaultStampedSource,
        capability_context_probes.TimestampCollectingSink,
    )


@graph_generator
def a_worker_thread_source_into_a_worker_thread_bag_sink(comp_builder: CompBuilder) -> None:
    _add_a_source_into_a_reporting_sink(
        comp_builder,
        capability_context_probes.WorkerThreadSource,
        capability_context_probes.WorkerThreadBagSink,
    )


@graph_generator
def zero_argument_process(comp_builder: CompBuilder) -> None:
    """The one node whose `process` takes no ctx."""
    comp_builder.add(ZeroArgumentProcess)
