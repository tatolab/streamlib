# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The project `test_connection_wires.py` starts on `tatolabd`."""

from tatolab.sdk import GetVariable, SetVariable, CompBuilder, graph_generator

from connection_wire_nodes import Hub, Spoke

HUB_NAME = "the-hub"


@graph_generator
def a_hub_wired_into_one_spoke_and_through_a_variable_into_another(
    comp_builder: CompBuilder,
) -> None:
    hub = comp_builder.add(Hub, name=HUB_NAME)
    wired = comp_builder.add(Spoke, name="wired", input_values={"spoke": "wired"})
    comp_builder.connect(hub.output("connection"), wired.input("hub"))
    setter = comp_builder.add(SetVariable, input_values={"variable": "hub"})
    comp_builder.connect(hub.output("connection"), setter.input("value"))
    getter = comp_builder.add(GetVariable, input_values={"variable": "hub"})
    through_the_variable = comp_builder.add(
        Spoke, name="through-the-variable", input_values={"spoke": "variable"}
    )
    comp_builder.connect(getter.output("value"), through_the_variable.input("hub"))
