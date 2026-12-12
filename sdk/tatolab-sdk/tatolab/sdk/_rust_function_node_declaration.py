# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`node.rust_function(...)`: a function node a module wrote in Rust with `#[function_node]`.

The module's native half hands its Python half the declaration
`tatolab-module-sdk` builds, a dict. Reading it stamps the same declaration a
function under bare `@node` carries, with `language` `rust`, so the graph and the catalog
see one kind of node whichever language wrote it.
"""

from __future__ import annotations

import ctypes
import dataclasses
from collections.abc import Mapping
from typing import Any, Optional

from ._exposed_name_cast import ExposedNameCastsToNothingError, cast_exposed_name_to_url_safe
from ._function_node_declaration import (
    FUNCTION_NODE_KIND,
    NODE_DECLARATION_FUNCTION_SIGNATURE_STAMP,
    NODE_DECLARATION_FUNCTION_STATE_FIELDS_STAMP,
    NODE_DECLARATION_LANGUAGE_STAMP,
    UNREAD_MESSAGE_VALUE_TYPE,
    FunctionNode,
)

__all__ = ["RustFunctionNode", "RustFunctionNodeDeclaration"]

RUST_FUNCTION_NODE_LANGUAGE = "rust"


# The pin type of each value type an evaluate entry carries as one f64.
_PIN_TYPE_OF_EACH_NUMBER_VALUE_TYPE: "dict[str, dict[str, Any]]" = {
    "float": {"type": "float"},
    "int": {"type": "integer"},
    "bool": {"type": "boolean"},
}

# The value types a pin or an output port carries: the scalars, and a message handed on unread as a token.
_PORT_VALUE_TYPES = (*_PIN_TYPE_OF_EACH_NUMBER_VALUE_TYPE, UNREAD_MESSAGE_VALUE_TYPE)

#: The token an `UnreadMessage` pin holding no message carries: inputs are numbered from 1.
_NOTHING_AS_AN_UNREAD_MESSAGE_TOKEN = 0.0

# `ModuleHostTableFunctionNodeEvaluateEntry`: inputs, config, state, outputs, now.
_EVALUATE_ENTRY_C_SIGNATURE = ctypes.CFUNCTYPE(
    ctypes.c_int32,
    ctypes.POINTER(ctypes.c_double),
    ctypes.POINTER(ctypes.c_double),
    ctypes.POINTER(ctypes.c_double),
    ctypes.POINTER(ctypes.c_double),
    ctypes.c_int64,
)
_MODULE_HOST_TABLE_STATUS_OK = 0

# The module host table major whose evaluate entry `_EVALUATE_ENTRY_C_SIGNATURE` spells.
_MODULE_HOST_TABLE_ABI_MAJOR_OF_THE_EVALUATE_ENTRY_SIGNATURE = 1

# The largest integer magnitude an f64 holds exactly.
_LARGEST_INTEGER_AN_F64_HOLDS_EXACTLY = 2**53


@dataclasses.dataclass(frozen=True)
class RustFunctionNodeOutputPort:
    """An output port, the value it carries, and whether it may hand out nothing."""

    name: str
    value_type: str
    may_hand_out_nothing: bool


@dataclasses.dataclass(frozen=True)
class RustFunctionNodeRecordField:
    """A config or state field, with the value its record's `Default` gives it."""

    name: str
    value_type: str
    default: float


@dataclasses.dataclass(frozen=True)
class RustFunctionNodeInputPin:
    """An input pin, its value when nothing is wired to it, and whether it takes `None` holding nothing."""

    port: str
    value_type: str
    pin_default: Optional[float]
    takes_none: bool


@dataclasses.dataclass(frozen=True)
class RustFunctionNodeDeclaration:
    """What `#[function_node]` declares, read from the dict its module's native half hands over."""

    short_name: str
    description: str
    category: Optional[str]
    input_pins: "tuple[RustFunctionNodeInputPin, ...]"
    output_ports: "tuple[RustFunctionNodeOutputPort, ...]"
    config_fields: "tuple[RustFunctionNodeRecordField, ...]"
    state_fields: "tuple[RustFunctionNodeRecordField, ...]"
    project_time_parameter: Optional[str]
    state_parameter: Optional[str]
    config_parameter: Optional[str]
    evaluate_entry_address: int
    module_host_table_abi_major: int
    module_host_table_abi_minor: int


class RustFunctionNode(FunctionNode[..., Any]):
    """A `#[function_node]` Rust function: called through its evaluate entry, added to a comp as a node.

    Called with its input pins positionally or by port, its project time,
    state and config by its Rust parameters' names, and each config field,
    an input of the node, by its own name too. It answers its output (a
    dict by port when it has several), and when stateful the output and the
    state its next call takes, as a dict. An output that hands out nothing
    answers `None`, and an `UnreadMessage` output the very object its input
    was handed.
    """

    rust_function_node_declaration: RustFunctionNodeDeclaration

    def __init__(self, declaration: RustFunctionNodeDeclaration, module_name: str) -> None:
        self.rust_function_node_declaration = declaration
        self.__name__ = declaration.short_name
        self.__qualname__ = declaration.short_name
        self.__module__ = module_name
        self.__doc__ = declaration.description

    def __call__(self, *input_values: Any, **values_by_name: Any) -> Any:
        declaration = self.rust_function_node_declaration
        if declaration.module_host_table_abi_major != _MODULE_HOST_TABLE_ABI_MAJOR_OF_THE_EVALUATE_ENTRY_SIGNATURE:
            raise RuntimeError(
                f"{self.__name__} was built against module host table "
                f"{declaration.module_host_table_abi_major}.{declaration.module_host_table_abi_minor}, "
                f"whose evaluate entry this `tatolab-sdk` cannot call; it calls major "
                f"{_MODULE_HOST_TABLE_ABI_MAJOR_OF_THE_EVALUATE_ENTRY_SIGNATURE}"
            )
        arguments_by_name = dict(values_by_name)
        input_pins = declaration.input_pins
        if len(input_values) > len(input_pins):
            raise TypeError(
                f"{self.__name__} takes {len(input_pins)} input pins, and was handed "
                f"{len(input_values)} positionally"
            )
        for input_pin, input_value in zip(input_pins, input_values):
            if input_pin.port in arguments_by_name:
                raise TypeError(f"{self.__name__} was handed `{input_pin.port}` twice")
            arguments_by_name[input_pin.port] = input_value

        input_values_by_index = [arguments_by_name.pop(input_pin.port, None) for input_pin in input_pins]
        input_f64s = [
            _the_input_value(self.__name__, input_index, input_pin, input_value)
            for input_index, (input_pin, input_value) in enumerate(zip(input_pins, input_values_by_index))
        ]
        config_f64s = _record_values(
            self.__name__,
            declaration.config_fields,
            self._the_config_values(arguments_by_name),
        )
        state_f64s = _record_values(
            self.__name__,
            declaration.state_fields,
            _pop_the_parameter(arguments_by_name, declaration.state_parameter),
        )
        now_ns = _pop_the_parameter(arguments_by_name, declaration.project_time_parameter)
        if declaration.project_time_parameter is not None and now_ns is None:
            raise TypeError(
                f"{self.__name__} takes the project time as `{declaration.project_time_parameter}`, "
                f"and was handed none"
            )
        if arguments_by_name:
            raise TypeError(
                f"{self.__name__} takes no {', '.join(f'`{name}`' for name in sorted(arguments_by_name))}"
            )

        input_array = (ctypes.c_double * max(len(input_f64s), 1))(*input_f64s)
        config_array = (ctypes.c_double * max(len(config_f64s), 1))(*config_f64s)
        state_array = (ctypes.c_double * max(len(state_f64s), 1))(*state_f64s)
        output_ports = declaration.output_ports
        handed_out_flag_slot_by_output_index = _handed_out_flag_slot_by_output_index(output_ports)
        output_array = (ctypes.c_double * (len(output_ports) + len(handed_out_flag_slot_by_output_index)))()
        evaluate_entry = _EVALUATE_ENTRY_C_SIGNATURE(declaration.evaluate_entry_address)
        status = evaluate_entry(input_array, config_array, state_array, output_array, int(now_ns or 0))
        if status != _MODULE_HOST_TABLE_STATUS_OK:
            raise RuntimeError(f"{self.__name__}'s evaluate entry refused the call (status {status})")

        outputs = {
            output_port.name: self._the_value_an_output_took(
                output_port,
                output_array[index],
                handed_out_flag_slot_by_output_index.get(index),
                output_array,
                input_values_by_index,
            )
            for index, output_port in enumerate(output_ports)
        }
        output: Any = outputs["result"] if list(outputs) == ["result"] else outputs
        if declaration.state_parameter is None:
            return output
        next_state = {
            state_field.name: _from_f64(state_array[index], state_field.value_type)
            for index, state_field in enumerate(declaration.state_fields)
        }
        return output, next_state

    def _the_value_an_output_took(
        self,
        output_port: RustFunctionNodeOutputPort,
        written: float,
        handed_out_flag_slot: Optional[int],
        output_array: Any,
        input_values_by_index: "list[Any]",
    ) -> Any:
        if handed_out_flag_slot is not None and output_array[handed_out_flag_slot] == 0.0:
            return None
        if output_port.value_type != UNREAD_MESSAGE_VALUE_TYPE:
            return _from_f64(written, output_port.value_type)
        if written == _NOTHING_AS_AN_UNREAD_MESSAGE_TOKEN:
            return None
        named_input_index = int(written) - 1
        input_pins = self.rust_function_node_declaration.input_pins
        if (
            written != int(written)
            or not 0 <= named_input_index < len(input_pins)
            or input_pins[named_input_index].value_type != UNREAD_MESSAGE_VALUE_TYPE
        ):
            raise RuntimeError(
                f"{self.__name__} handed out {written} on `{output_port.name}`, which carries a "
                f"message it was handed, and names none of its `UnreadMessage` inputs"
            )
        return input_values_by_index[named_input_index]

    def _the_config_values(self, arguments_by_name: "dict[str, Any]") -> "dict[str, Any]":
        """The config record's values, each taken off `arguments_by_name`: from the record handed whole
        by its Rust parameter's name, and from each field handed as the input it is."""
        declaration = self.rust_function_node_declaration
        config_values = dict(_pop_the_parameter(arguments_by_name, declaration.config_parameter) or {})
        for config_field in declaration.config_fields:
            if config_field.name not in arguments_by_name:
                continue
            if config_field.name in config_values:
                raise TypeError(f"{self.__name__} was handed `{config_field.name}` twice")
            config_values[config_field.name] = arguments_by_name.pop(config_field.name)
        return config_values

    def __repr__(self) -> str:
        return f"<rust function node {self.__module__}:{self.__qualname__}>"


def declare_rust_function_node(
    native_declaration: Mapping[str, Any],
    *,
    module_name: str,
    declaration_stamps: "dict[str, str]",
) -> RustFunctionNode:
    """Read the declaration a module's native half built into a function node, refusing by name what is not one."""
    declaration = read_rust_function_node_declaration(native_declaration)
    function_node = RustFunctionNode(declaration, module_name)
    input_ports: "list[dict[str, Any]]" = []
    signature_inputs: "list[dict[str, Any]]" = []
    for input_pin in declaration.input_pins:
        input_port: "dict[str, Any]" = {
            "name": input_pin.port,
            "description": "",
            "delivery_profile": "newest",
            "pin_declaration": _the_pin_declaration_of_an_input(input_pin.value_type),
        }
        signature_input: "dict[str, Any]" = {
            "parameter": input_pin.port,
            "port": input_pin.port,
            "value_type": input_pin.value_type,
            "optional": input_pin.takes_none,
        }
        if input_pin.takes_none:
            signature_input["default"] = None
            input_port["pin_default"] = None
        elif input_pin.pin_default is not None:
            signature_input["default"] = _from_f64(input_pin.pin_default, input_pin.value_type)
            input_port["pin_default"] = signature_input["default"]
        input_ports.append(input_port)
        signature_inputs.append(signature_input)
    for config_field in declaration.config_fields:
        default = _from_f64(config_field.default, config_field.value_type)
        input_ports.append(
            {
                "name": config_field.name,
                "description": "",
                "delivery_profile": "newest",
                "pin_declaration": _the_pin_declaration_of_an_input(config_field.value_type),
                "pin_default": default,
            }
        )
        signature_inputs.append(
            {
                "parameter": config_field.name,
                "port": config_field.name,
                "value_type": config_field.value_type,
                "optional": False,
                "default": default,
            }
        )
    several_outputs = [output_port.name for output_port in declaration.output_ports] != ["result"]
    stamps: "dict[str, Any]" = {
        declaration_stamps["declared"]: True,
        declaration_stamps["kind"]: FUNCTION_NODE_KIND,
        NODE_DECLARATION_LANGUAGE_STAMP: RUST_FUNCTION_NODE_LANGUAGE,
        declaration_stamps["description"]: declaration.description,
        declaration_stamps["category"]: declaration.category,
        declaration_stamps["conversion"]: False,
        declaration_stamps["declared_by"]: "node.rust_function",
        declaration_stamps["input_ports"]: input_ports,
        declaration_stamps["output_ports"]: [
            {
                "name": output_port.name,
                "description": "",
                "pin_declaration": _the_pin_declaration_of_an_output(declaration, output_port),
            }
            for output_port in declaration.output_ports
        ],
        NODE_DECLARATION_FUNCTION_SIGNATURE_STAMP: {
            "inputs": signature_inputs,
            "outputs": [
                {
                    "port": output_port.name,
                    "field": output_port.name if several_outputs else None,
                    "value_type": output_port.value_type,
                    "may_hand_out_nothing": output_port.may_hand_out_nothing,
                }
                for output_port in declaration.output_ports
            ],
            "time_parameter": declaration.project_time_parameter,
            "state_parameter": declaration.state_parameter,
            "state_record_class": None,
            "config_parameter": declaration.config_parameter,
        },
        NODE_DECLARATION_FUNCTION_STATE_FIELDS_STAMP: [
            state_field.name for state_field in declaration.state_fields
        ],
    }
    for stamp, value in stamps.items():
        setattr(function_node, stamp, value)
    return function_node


def read_rust_function_node_declaration(native_declaration: Mapping[str, Any]) -> RustFunctionNodeDeclaration:
    """The declaration `native_declaration` carries, refused by name where it is not one `tatolab-module-sdk` built."""
    if not isinstance(native_declaration, Mapping):
        raise TypeError(
            f"node.rust_function takes the declaration a `#[function_node]` function's "
            f"`<function>_function_node_declaration().to_python_declaration(py)` builds, got "
            f"{native_declaration!r}"
        )
    reading = _NativeDeclarationReading(native_declaration)
    short_name = reading.text("short_name")
    if not short_name.isidentifier():
        raise ValueError(f"a Rust function node's short name {short_name!r} is not a Python identifier")
    ports_by_cast_name: "dict[str, str]" = {}
    input_pins = tuple(
        _an_input_pin(
            short_name,
            RustFunctionNodeInputPin(
                port=_a_port_name(short_name, input_pin.text("port"), ports_by_cast_name),
                value_type=input_pin.value_type(_PORT_VALUE_TYPES),
                pin_default=input_pin.optional_number("pin_default"),
                takes_none=input_pin.flag_absent_as_false("takes_none"),
            ),
        )
        for input_pin in reading.entries("input_pins")
    )
    config_fields = tuple(
        _a_config_field_named_apart_from_each_input(short_name, config_field, ports_by_cast_name)
        for config_field in reading.record_fields("config_fields")
    )
    project_time_parameter = reading.optional_text("project_time_parameter")
    state_parameter = reading.optional_text("state_parameter")
    config_parameter = reading.optional_text("config_parameter")
    _refuse_a_config_field_named_as_a_parameter(
        short_name, config_fields, (project_time_parameter, state_parameter, config_parameter)
    )
    ports_by_cast_name = {}
    output_ports = tuple(
        RustFunctionNodeOutputPort(
            name=_a_port_name(short_name, output_port.text("name"), ports_by_cast_name),
            value_type=output_port.value_type(_PORT_VALUE_TYPES),
            may_hand_out_nothing=output_port.flag_absent_as_false("may_hand_out_nothing"),
        )
        for output_port in reading.entries("output_ports")
    )
    if not output_ports:
        raise ValueError(f"Rust function node {short_name} declares no output")
    unread_message_input_count = sum(
        input_pin.value_type == UNREAD_MESSAGE_VALUE_TYPE for input_pin in input_pins
    )
    for output_port in output_ports:
        if output_port.value_type == UNREAD_MESSAGE_VALUE_TYPE and unread_message_input_count != 1:
            raise ValueError(
                f"{short_name}'s output `{output_port.name}` is an `UnreadMessage`, which takes the "
                f"pin type of the `UnreadMessage` input it hands on, and {short_name} takes "
                f"{unread_message_input_count} of them"
            )
    return RustFunctionNodeDeclaration(
        short_name=short_name,
        description=reading.text("description"),
        category=reading.text_absent_as_none("category"),
        input_pins=input_pins,
        output_ports=output_ports,
        config_fields=config_fields,
        state_fields=reading.record_fields("state_fields"),
        project_time_parameter=project_time_parameter,
        state_parameter=state_parameter,
        config_parameter=config_parameter,
        evaluate_entry_address=reading.whole_number("evaluate_entry_address"),
        module_host_table_abi_major=reading.whole_number("module_host_table_abi_major"),
        module_host_table_abi_minor=reading.whole_number("module_host_table_abi_minor"),
    )


class _NativeDeclarationReading:
    def __init__(self, entries_by_key: Mapping[str, Any]) -> None:
        self._entries_by_key = entries_by_key

    def _entry(self, key: str) -> Any:
        if key not in self._entries_by_key:
            raise ValueError(
                f"a Rust function node's declaration carries no `{key}`; it is built by "
                f"`tatolab-module-sdk`'s `#[function_node]`, at a version this `tatolab-sdk` reads"
            )
        return self._entries_by_key[key]

    def text(self, key: str) -> str:
        value = self._entry(key)
        if not isinstance(value, str):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not text")
        return value

    def optional_text(self, key: str) -> Optional[str]:
        value = self._entry(key)
        if value is not None and not isinstance(value, str):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not text or None")
        return value

    def text_absent_as_none(self, key: str) -> Optional[str]:
        value = self._entries_by_key.get(key)
        if value is not None and not isinstance(value, str):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not text")
        return value

    def whole_number(self, key: str) -> int:
        value = self._entry(key)
        if isinstance(value, bool) or not isinstance(value, int):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not a whole number")
        return value

    def optional_number(self, key: str) -> Optional[float]:
        value = self._entry(key)
        if value is None:
            return None
        if isinstance(value, bool) or not isinstance(value, (int, float)):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not a number")
        return float(value)

    def flag_absent_as_false(self, key: str) -> bool:
        value = self._entries_by_key.get(key, False)
        if not isinstance(value, bool):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not a bool")
        return value

    def value_type(self, value_types: "tuple[str, ...]" = tuple(_PIN_TYPE_OF_EACH_NUMBER_VALUE_TYPE)) -> str:
        value_type = self.text("value_type")
        if value_type not in value_types:
            raise ValueError(
                f"a Rust function node's value type {value_type!r} is none of {', '.join(value_types)}"
            )
        return value_type

    def entries(self, key: str) -> "list[_NativeDeclarationReading]":
        value = self._entry(key)
        if not isinstance(value, (list, tuple)) or not all(isinstance(entry, Mapping) for entry in value):
            raise ValueError(f"a Rust function node's `{key}` is {value!r}, not a list of entries")
        return [_NativeDeclarationReading(entry) for entry in value]

    def record_fields(self, key: str) -> "tuple[RustFunctionNodeRecordField, ...]":
        record_fields: "list[RustFunctionNodeRecordField]" = []
        for record_field in self.entries(key):
            default = record_field.optional_number("default")
            if default is None:
                raise ValueError(f"a Rust function node's `{key}` entry carries no default")
            record_fields.append(
                RustFunctionNodeRecordField(
                    name=record_field.text("name"),
                    value_type=record_field.value_type(),
                    default=default,
                )
            )
        return tuple(record_fields)


def _an_input_pin(short_name: str, input_pin: RustFunctionNodeInputPin) -> RustFunctionNodeInputPin:
    carries_an_unread_message = input_pin.value_type == UNREAD_MESSAGE_VALUE_TYPE
    if carries_an_unread_message and input_pin.pin_default is not None:
        raise ValueError(
            f"{short_name}'s input `{input_pin.port}` is an `UnreadMessage`, which takes no pin default"
        )
    if input_pin.takes_none and not carries_an_unread_message:
        raise ValueError(
            f"{short_name}'s input `{input_pin.port}` takes `None`, and only an `UnreadMessage` "
            f"input does in this release"
        )
    return input_pin


def _the_pin_declaration_of_an_input(value_type: str) -> "dict[str, Any]":
    """The pin an input carrying `value_type` declares: any type for an `UnreadMessage`, which
    hands on what its link brings, else the one number it reads."""
    if value_type == UNREAD_MESSAGE_VALUE_TYPE:
        return {"pin_type": {"kind": "any"}, "flow": "value"}
    return {"pin_type": {"kind": "is", "pin_type": _PIN_TYPE_OF_EACH_NUMBER_VALUE_TYPE[value_type]}, "flow": "value"}


def _the_pin_declaration_of_an_output(
    declaration: RustFunctionNodeDeclaration, output_port: RustFunctionNodeOutputPort
) -> "dict[str, Any]":
    """The pin an output declares: the number it writes, or the type of the one `UnreadMessage`
    input whose message it hands on."""
    if output_port.value_type != UNREAD_MESSAGE_VALUE_TYPE:
        return _the_pin_declaration_of_an_input(output_port.value_type)
    (followed_input_port,) = [
        input_pin.port
        for input_pin in declaration.input_pins
        if input_pin.value_type == UNREAD_MESSAGE_VALUE_TYPE
    ]
    return {"pin_type": {"kind": "same_as_input", "input_port_name": followed_input_port}, "flow": "value"}


def _handed_out_flag_slot_by_output_index(
    output_ports: "tuple[RustFunctionNodeOutputPort, ...]",
) -> "dict[int, int]":
    """The slot, past every output, where each output that may hand out nothing says whether it handed one out."""
    return {
        output_index: len(output_ports) + flag_index
        for flag_index, output_index in enumerate(
            index for index, output_port in enumerate(output_ports) if output_port.may_hand_out_nothing
        )
    }


def _a_port_name(short_name: str, spelling: str, ports_by_cast_name: "dict[str, str]") -> str:
    try:
        port_name = cast_exposed_name_to_url_safe(spelling)
    except ExposedNameCastsToNothingError as names_nothing:
        raise ValueError(f"{short_name} declares a port {spelling!r}: {names_nothing}") from names_nothing
    first_spelling = ports_by_cast_name.setdefault(port_name, spelling)
    if first_spelling != spelling:
        raise ValueError(
            f"{short_name} declares the ports {first_spelling!r} and {spelling!r}, which both "
            f"cast to {port_name!r}; two ports need names that stay apart once cast"
        )
    return port_name


def _a_config_field_named_apart_from_each_input(
    short_name: str,
    config_field: RustFunctionNodeRecordField,
    ports_by_cast_name: "dict[str, str]",
) -> RustFunctionNodeRecordField:
    """`config_field`, an input of the node, named by its cast name; refused when an input pin or
    another config field already has that name."""
    name = _a_port_name(short_name, config_field.name, {})
    if name in ports_by_cast_name:
        raise ValueError(
            f"{short_name} declares the config field {config_field.name!r}, and an input already "
            f"has that name; each config field is an input, so it needs a name of its own"
        )
    ports_by_cast_name[name] = config_field.name
    return dataclasses.replace(config_field, name=name)


def _refuse_a_config_field_named_as_a_parameter(
    short_name: str,
    config_fields: "tuple[RustFunctionNodeRecordField, ...]",
    parameters: "tuple[Optional[str], ...]",
) -> None:
    """Refuse a config field, an input the node is called with by its name, named as its stream
    time, state or config parameter, which the call takes by that name too."""
    for config_field in config_fields:
        if config_field.name in parameters:
            raise ValueError(
                f"{short_name} declares the config field {config_field.name!r}, and a parameter "
                f"of its function already has that name; each config field is an input, so it "
                f"needs a name of its own"
            )


def _pop_the_parameter(arguments_by_name: "dict[str, Any]", parameter: Optional[str]) -> Any:
    if parameter is None:
        return None
    return arguments_by_name.pop(parameter, None)


def _the_input_value(
    short_name: str, input_index: int, input_pin: RustFunctionNodeInputPin, value: Any
) -> float:
    if input_pin.value_type == UNREAD_MESSAGE_VALUE_TYPE:
        if value is not None:
            return float(input_index + 1)
        if input_pin.takes_none:
            return _NOTHING_AS_AN_UNREAD_MESSAGE_TOKEN
        raise TypeError(f"{short_name}'s input `{input_pin.port}` takes a message and was handed none")
    if value is None:
        if input_pin.pin_default is None:
            raise TypeError(f"{short_name}'s input `{input_pin.port}` has no default and was handed none")
        return input_pin.pin_default
    return _exactly_as_f64(short_name, input_pin.port, value)


def _record_values(
    short_name: str,
    record_fields: "tuple[RustFunctionNodeRecordField, ...]",
    values_by_field: Optional[Mapping[str, Any]],
) -> "list[float]":
    values_by_field = dict(values_by_field or {})
    unknown_fields = sorted(set(values_by_field) - {field.name for field in record_fields})
    if unknown_fields:
        raise TypeError(f"{short_name} declares no field {', '.join(unknown_fields)}")
    return [
        _exactly_as_f64(short_name, record_field.name, values_by_field[record_field.name])
        if record_field.name in values_by_field
        else record_field.default
        for record_field in record_fields
    ]


def _exactly_as_f64(short_name: str, name: str, value: Any) -> float:
    if isinstance(value, int) and not isinstance(value, bool) and abs(value) > _LARGEST_INTEGER_AN_F64_HOLDS_EXACTLY:
        raise ValueError(
            f"{short_name}'s `{name}` is {value}, and an evaluate entry carries each value as an "
            f"f64, which holds an integer exactly only up to 2**53"
        )
    return float(value)


def _from_f64(value: float, value_type: str) -> Any:
    if value_type == "int":
        return int(value)
    if value_type == "bool":
        return value != 0.0
    return value
