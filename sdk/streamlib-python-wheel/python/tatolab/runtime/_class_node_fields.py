# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The value inputs of a running node function, each holding its input's current value.

A field holds the value its wire gave last while a wire feeds it, and the value set on it
otherwise: its stored value from the `setup` command, then each one `set_input_values` hands
over. A field of a slot a node function's pin group holds from a later time on takes the value
last handed over for it. A value arrives in its stored JSON form and is held in its Python
form, a `Color` for a Color, an `Asset` for an Asset.
"""

from __future__ import annotations

from collections.abc import Callable, Collection, Mapping
from typing import Any, Optional

from tatolab.stream import log
from tatolab.stream._class_node_declaration import NO_DEFAULT, ClassNodeMember
from tatolab.stream._node_context_protocols import LinkInputDataReader, NodeLinkDataAccess

from tatolab.runtime._class_node_bound_pins import (
    ValueReadAtAnInputPort,
    the_reader_of_a_value_at_an_input_port,
)
from tatolab.runtime._function_node_stored_values import the_value_a_body_takes

__all__ = ["ClassNodeFields"]


class ClassNodeFields:
    """The value each value input of one node function holds, followed from its wire or its set
    value."""

    def __init__(
        self,
        members: "tuple[ClassNodeMember, ...]",
        *,
        link_data_access: NodeLinkDataAccess,
        inputs: LinkInputDataReader,
        node_id: str,
        stored_input_values: "Optional[dict[str, Any]]",
        assign_field_values: "Callable[[Any, Mapping[str, object]], None]",
    ) -> None:
        """`assign_field_values` gives a running node each new value, by its port's name, written
        to its scope."""
        self._assign_field_values = assign_field_values
        self._link_data_access = link_data_access
        self._inputs = inputs
        self._node_id = node_id
        self._fields: "dict[str, ClassNodeMember]" = {}
        self._read_from_its_wire: "dict[str, ValueReadAtAnInputPort]" = {}
        self._stored_input_values = dict(stored_input_values or {})
        self._set_values: "dict[str, Any]" = {}
        self._each_held_from_its_wire: "set[str]" = set()
        self.hold_the_fields_of(members)

    def hold_the_fields_of(self, members: "tuple[ClassNodeMember, ...]") -> "dict[str, Any]":
        """Hold each field of `members` it does not hold yet, each followed from its wire or its
        set value as every field it holds is, and answer the set value of each, by its port's
        name: a slot a node function's pin group holds while it plays brings its fields."""
        held: "dict[str, ClassNodeMember]" = {}
        for member in members:
            if member.form != "field" or member.port in self._fields:
                continue
            self._fields[member.port] = member
            held[member.port] = member
            declared_pin_type: Any = member.pin_declaration["pin_type"]
            if member.a_setting or declared_pin_type["kind"] != "is":
                continue
            read = the_reader_of_a_value_at_an_input_port(
                declared_pin_type["pin_type"],
                link_data_access=self._link_data_access,
                inputs=self._inputs,
                node_id=self._node_id,
                input_port=member.port,
                bundle_class=member.bundle_class,
            )
            if read is not None:
                self._read_from_its_wire[member.port] = read
        set_values = self._python_forms_of(
            {port: value for port, value in self._stored_input_values.items() if port in held}
        )
        self._set_values.update(set_values)
        return set_values

    def values_to_build_with(self, *, fed_by_an_island: "Collection[str]" = ()) -> "dict[str, Any]":
        """The value each field is built with, by its port's name: the newest value its wire gave
        where a wire feeds it and gave one, else its set value, or its default when it has none.

        A wire's value is taken here, before the node's body runs, so a computed value reading
        the field is first built with it rather than built with the set value and again with the
        wire's. `fed_by_an_island` names the ports an island of function nodes feeds. A wire
        whose value does not read leaves its field the set value, and is read again at the
        node's next frame.
        """
        return {
            **self._set_values,
            **self._take_the_newest_value_each_wire_gives(
                fed_by_an_island, a_refused_read_waits_for_the_next_frame=True
            ),
        }

    def take_set_values(self, node_instance: object, stored_input_values: "dict[str, Any]") -> None:
        """Hold each of `stored_input_values` a field takes as its set value, and assign it to each field no wire feeds.

        `stored_input_values` is every value the node's unlinked inputs read, so a field it
        leaves out had its value taken off, and holds its default again.
        """
        self._stored_input_values = dict(stored_input_values)
        taken = self._python_forms_of(stored_input_values)
        for port, member in self._fields.items():
            if (
                port not in stored_input_values
                and port in self._set_values
                and not member.a_setting
                and member.default is not NO_DEFAULT
            ):
                del self._set_values[port]
                taken[port] = member.default
        self._set_values.update(
            {port: value for port, value in taken.items() if port in stored_input_values}
        )
        self._assign_field_values(
            node_instance,
            {port: value for port, value in taken.items() if port not in self._each_held_from_its_wire},
        )

    def take_each_new_value_a_wire_gives(
        self, node_instance: object, *, fed_by_an_island: "Collection[str]" = ()
    ) -> None:
        """Assign each field a wire feeds the newest value its wire gave, before the node's next `process`.

        A wire is a link, or the island of function nodes that `fed_by_an_island` names its
        port of, which is evaluated where the field is read.
        """
        given = self._take_the_newest_value_each_wire_gives(fed_by_an_island)
        if given:
            self._assign_field_values(node_instance, given)

    def _take_the_newest_value_each_wire_gives(
        self,
        fed_by_an_island: "Collection[str]",
        *,
        a_refused_read_waits_for_the_next_frame: bool = False,
    ) -> "dict[str, Any]":
        """The newest value each field's wire gave since it was last read, by its port's name;
        each field given one holds it from its wire from here on. A read that raises raises,
        unless `a_refused_read_waits_for_the_next_frame`, which logs it and leaves its field
        out."""
        given: "dict[str, Any]" = {}
        for port, read in self._read_from_its_wire.items():
            if not self._a_wire_feeds(port, fed_by_an_island):
                continue
            try:
                value = read()
            except Exception as wire_value_refused:
                if not a_refused_read_waits_for_the_next_frame:
                    raise
                log.warn(
                    "a value input's wire gave a value that does not read, so the node is built "
                    "with its set value and the wire is read again at its next frame",
                    input_port=port,
                    error=str(wire_value_refused),
                )
                continue
            if value is not None:
                given[port] = value
                self._each_held_from_its_wire.add(port)
        return given

    def hand_back_the_set_value_of(
        self, node_instance: object, port: str, *, fed_by_an_island: "Collection[str]" = ()
    ) -> None:
        """Assign the field of `port` its set value again, once the last wire feeding it is gone."""
        if port not in self._each_held_from_its_wire or self._a_wire_feeds(port, fed_by_an_island):
            return
        self._each_held_from_its_wire.discard(port)
        member = self._fields[port]
        value = self._set_values.get(port, member.default)
        self._assign_field_values(node_instance, {port: value})

    def _a_wire_feeds(self, port: str, fed_by_an_island: "Collection[str]") -> bool:
        return port in fed_by_an_island or bool(self._inputs.inbound_link_names(port))

    def _python_forms_of(self, stored_input_values: "dict[str, Any]") -> "dict[str, Any]":
        """Each of `stored_input_values` that names a field, in that field's Python form."""
        return {
            port: self._python_form_of(self._fields[port], stored_value)
            for port, stored_value in stored_input_values.items()
            if port in self._fields
        }

    def _python_form_of(self, member: ClassNodeMember, stored_value: Any) -> Any:
        what_it_is = f"`{self._node_id}`'s field `{member.attribute}`"
        if stored_value is None and member.pin_declaration.get("may_be_unset"):
            return None
        declared_pin_type: Any = member.pin_declaration["pin_type"]
        if declared_pin_type["kind"] != "is":
            return stored_value
        pin_type = declared_pin_type["pin_type"]
        if pin_type["type"] == "pin_type_choice":
            from tatolab.stream._pin_type_choice import PinTypeChoice

            if not isinstance(stored_value, dict):
                raise ValueError(f"{what_it_is} is {stored_value!r}, which names no pin type")
            chosen: Any = stored_value
            return PinTypeChoice.of_the_chosen_type(chosen)
        if pin_type["type"] == "node_reference":
            return stored_value
        if pin_type["type"] == "connection":
            return _the_node_a_connection_brings(pin_type["connection_type"], stored_value, what_it_is)
        return the_value_a_body_takes(pin_type, stored_value, what_it_is, member.bundle_class)


def _the_node_a_connection_brings(connection_type: str, stored_value: Any, what_it_is: str) -> Any:
    """The `Connection` naming the node a connection field's wire comes from, as the runtime stores it, `{"node": name}`."""
    from tatolab.stream._connection_type_declaration import the_connection_to

    node_name = stored_value.get("node") if isinstance(stored_value, dict) else None
    if not isinstance(node_name, str):
        raise ValueError(f"{what_it_is} is {stored_value!r}, which names no node a wire brings")
    return the_connection_to(connection_type, node_name)
