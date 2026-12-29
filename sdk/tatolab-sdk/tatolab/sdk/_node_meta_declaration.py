# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`@node.meta`: what describes a node type, declared beside the decorator that says its kind.

A kind decorator says how a node type is built and runs; `@node.meta` holds what
describes it. It is written above or below the kind decorator. Below, it runs
first and holds what it declares on the function or class until the kind
decorator takes it; above, it stamps a node already declared.
"""

from __future__ import annotations

from collections.abc import Mapping, Sequence
from typing import Any, Final, Literal, NoReturn, Optional, TypedDict

from ._description import refuse_a_description_that_is_not_a_string
from ._exposed_name_cast import ExposedNameCastsToNothingError, cast_exposed_name_to_url_safe
from ._pin_declaration import NodeDeclarationRefusal

__all__ = [
    "PROCESS_NODE_KIND",
    "NodeDeclaredBy",
    "NodeKindDeclared",
    "NodeMeta",
    "hold_node_meta_for_the_kind_decorator",
    "read_node_meta",
    "take_node_meta_held_for_the_kind_decorator",
    "the_conversion_a_node_states",
    "the_removed_inputs_a_node_states",
]

NODE_META_HELD_FOR_THE_KIND_DECORATOR_ATTRIBUTE = "__tatolab_node_meta_held_for_its_kind_decorator__"

# What a category path's levels are separated by, as `Effects/Stylize`.
NODE_CATEGORY_PATH_SEPARATOR = "/"

# The kind a class node is: it runs in a process of its own.
PROCESS_NODE_KIND: Final = "process"

NodeDeclaredBy = Literal["@node", "@node.shader", "node.rust_function"]
"""The decorator that read a node's ports."""

NodeKindDeclared = Literal["process", "function", "shader"]
"""The kind a node is declared as."""

# The decorators whose pins each state a pin type, which a conversion is judged by.
_DECORATORS_DECLARING_PIN_TYPES: "tuple[NodeDeclaredBy, ...]" = ("@node", "@node.shader")

# How each count of two or more is said, up to nine.
_COUNT_OF_TWO_OR_MORE_IN_WORDS: Final = ("two", "three", "four", "five", "six", "seven", "eight", "nine")


class PinsConverted(TypedDict):
    """One input of a node and the output it is converted into, as the engine reads them."""

    input: str
    output: str


class NodeMeta(TypedDict, total=False):
    """What one `@node.meta` declares, by key: only the keys it was given."""

    category: str
    description: str
    conversion: "Literal[True] | list[PinsConverted]"
    removed_inputs: "dict[str, str]"


def read_node_meta(
    *,
    category: Optional[str],
    description: Optional[str],
    conversion: "Literal[True] | Mapping[str, str | Sequence[str]] | None" = None,
    removed_inputs: "Optional[Mapping[str, str]]" = None,
) -> NodeMeta:
    """The keys a `@node.meta(...)` was given, each refused unless it is what its key takes."""
    declared: NodeMeta = {}
    if category is not None:
        declared["category"] = _refuse_a_category_that_is_no_path(category)
    if description is not None:
        declared["description"] = refuse_a_description_that_is_not_a_string(
            description, "@node.meta"
        )
    if conversion is not None:
        declared["conversion"] = _refuse_a_conversion_that_is_neither_true_nor_pins(conversion)
    if removed_inputs is not None:
        declared["removed_inputs"] = _refuse_removed_inputs_not_each_said_in_words(removed_inputs)
    if not declared:
        raise TypeError(
            "@node.meta() declares nothing; it takes `category`, `description`, `conversion`, "
            '`removed_inputs` or several, `@node.meta(category="Effects/Stylize", description="…")`.'
        )
    return declared


def _refuse_a_conversion_that_is_neither_true_nor_pins(
    conversion: object,
) -> "Literal[True] | list[PinsConverted]":
    if conversion is True:
        return True
    if (
        not isinstance(conversion, Mapping)
        or not conversion
        or not all(
            isinstance(name, str) and name.strip() and _names_of(into)
            for name, into in conversion.items()
        )
    ):
        raise TypeError(
            f"@node.meta takes `conversion` as `True` or as the input it converts with the output "
            f"or outputs it converts into, got {conversion!r}. A node that converts its one input into its "
            f"one output states `conversion=True`, one that has more pins names the two, "
            f'`conversion={{"detections": "positions"}}`, and a node that is no conversion leaves '
            f"it out."
        )
    return [
        {"input": _the_port_name_of(name), "output": _the_port_name_of(output)}
        for name, into in conversion.items()
        for output in _names_of(into)
    ]


def _names_of(into: object) -> "tuple[str, ...]":
    """The outputs `into` names, one or several; none when it is no name or names."""
    names = (into,) if isinstance(into, str) else into
    if not isinstance(names, Sequence):
        return ()
    if not all(isinstance(name, str) and name.strip() for name in names):
        return ()
    return tuple(names)


def _the_port_name_of(name: str) -> str:
    """The port name `name` is cast to, or `<group>.<pin>`, each part cast, for a group's pin."""
    try:
        return ".".join(cast_exposed_name_to_url_safe(part) for part in name.split("."))
    except ExposedNameCastsToNothingError as names_nothing:
        raise TypeError(f"@node.meta's `conversion` names {name!r}: {names_nothing}") from names_nothing


def _refuse_removed_inputs_not_each_said_in_words(removed_inputs: object) -> "dict[str, str]":
    if (
        not isinstance(removed_inputs, Mapping)
        or not removed_inputs
        or not all(
            isinstance(name, str) and name.isidentifier() and isinstance(instead, str) and instead.strip()
            for name, instead in removed_inputs.items()
        )
    ):
        raise TypeError(
            f"@node.meta takes `removed_inputs` as the name of each input the node had, with what "
            f"to do instead, got {removed_inputs!r}: "
            f'`removed_inputs={{"glow": "Add a Glow node after this one."}}`.'
        )
    # A value is saved under its input's port name, which the parameter's name is cast to.
    instead_by_port_name: "dict[str, str]" = {}
    for name, instead in removed_inputs.items():
        try:
            port_name = cast_exposed_name_to_url_safe(name)
        except ExposedNameCastsToNothingError as names_nothing:
            raise TypeError(f"@node.meta's `removed_inputs` names {name!r}: {names_nothing}") from names_nothing
        if port_name in instead_by_port_name:
            raise TypeError(
                f"@node.meta's `removed_inputs` names the input `{port_name}` twice, as {name!r} the "
                f"second time. To fix: name it once."
            )
        instead_by_port_name[port_name] = instead
    return instead_by_port_name


def the_removed_inputs_a_node_states(
    node: str,
    declared_meta: NodeMeta,
    *,
    input_ports: "Sequence[dict[str, Any]]" = (),
    pin_groups: "Sequence[dict[str, Any]]" = (),
    a_node_function: bool = False,
) -> "dict[str, str]":
    """The inputs `declared_meta` states `node` had, each with what to do instead.

    Only a node written as one function (`a_node_function`) states them, since its helper is
    what reads the values saved under them, and none is the name of an input it still has, the
    count of a pin group's slots among them.
    """
    removed_inputs = declared_meta.get("removed_inputs", {})
    if removed_inputs and not a_node_function:
        raise NodeDeclarationRefusal(
            f"`{node}` states `removed_inputs`, which only a node written as one function, "
            f"`@node(...)` on a `def`, takes. To fix: leave `removed_inputs` out.",
            finding_code="removed_inputs_on_no_node_function",
            node=node,
        )
    for port in (*input_ports, *pin_groups):
        if port["name"] in removed_inputs:
            raise NodeDeclarationRefusal(
                f"`{node}` states `{port['name']}` in `removed_inputs` and still has an input of "
                f"that name. To fix: leave `{port['name']}` out of `removed_inputs`.",
                finding_code="removed_input_still_an_input",
                node=node,
                pin=port["name"],
            )
    return removed_inputs


def _takes_a_wire_or_a_value(port: "dict[str, Any]") -> bool:
    input_mode = port.get("input_mode")
    return isinstance(input_mode, dict) and input_mode.get("mode") == "wire_or_value"


def the_conversion_a_node_states(
    node: str,
    declared_meta: NodeMeta,
    *,
    declared_by: NodeDeclaredBy,
    kind: NodeKindDeclared,
    input_ports: "Sequence[dict[str, Any]]",
    output_ports: "Sequence[dict[str, Any]]",
    pin_groups: "Sequence[dict[str, Any]]" = (),
    a_node_function: bool = False,
) -> "bool | list[PinsConverted]":
    """Whether `declared_meta` states that `node` is a conversion, refused unless it is one, or
    the pins it names as those it converts between.

    `declared_by` is the decorator that read the node's ports, `kind` the kind it declared, and
    `input_ports` and `output_ports` those ports as the engine reads them. A conversion is
    declared under bare `@node` or `@node.shader`, whose pins state the types the link verdict
    reads, and has exactly one input that takes a wire and exactly one output, each stating
    exactly one pin type a wire carries; every other input is a value input of a node written
    as one function (`a_node_function`), and it declares no pin group, whose slots add ports.
    One that names its pins has any shape, and each pin it names is one it has, stating exactly
    one pin type a wire carries.
    """
    stated = declared_meta.get("conversion", False)
    if not stated:
        return False
    if declared_by not in _DECORATORS_DECLARING_PIN_TYPES:
        raise NodeDeclarationRefusal(
            f"`{node}` states a `conversion` under `{declared_by}`, and a conversion is "
            f"judged by the pin types its pins state, which only bare `@node` and `@node.shader` "
            f"read. To fix: declare it with bare `@node`, each pin typed by its pin type, or "
            f"leave `conversion` out.",
            finding_code="conversion_reads_no_pin_types",
            node=node,
        )
    if stated is not True:
        for pins in stated:
            _refuse_a_conversion_naming_no_pin(
                node, "input", pins["input"], input_ports, pin_groups
            )
            _refuse_a_conversion_naming_no_pin(
                node, "output", pins["output"], output_ports, pin_groups
            )
        return stated
    if pin_groups:
        _refuse_the_shape(
            node,
            f"the pin group `{pin_groups[0]['name']}`, whose slots add ports",
            "declare the one input and the one output it converts without a group",
            pin=pin_groups[0]["name"],
        )
    wired_inputs = [port for port in input_ports if _takes_a_wire(port)]
    if a_node_function and len(wired_inputs) > 1:
        # Beside other inputs, a value input, which holds a value of its own until a wire
        # carries one, is read by the node's builds, and is not what the conversion converts;
        # the engine's rule (`streamlib-node-schema`'s `pin_conversion`) reads it so too.
        wired_inputs = [
            port for port in wired_inputs if not _takes_a_wire_or_a_value(port)
        ] or wired_inputs
    if not wired_inputs:
        _refuse_the_shape(node, "no input that takes a wire", "give it the one input it converts")
    if len(wired_inputs) > 1:
        _refuse_more_than_one_input_taking_a_wire(node, kind, wired_inputs)
    outputs = [port["name"] for port in output_ports]
    if not outputs:
        _refuse_the_shape(node, "no output", "give it the one output it converts to")
    if len(outputs) > 1:
        _refuse_the_shape(
            node,
            f"{_counted(outputs, 'output')}, {_listed(outputs)}",
            "keep only the output it converts to",
            pin=outputs[1],
        )
    _refuse_an_end_stating_no_one_pin_type(node, "input", wired_inputs[0])
    _refuse_an_end_stating_no_one_pin_type(node, "output", output_ports[0])
    return True


def _refuse_a_conversion_naming_no_pin(
    node: str,
    direction: 'Literal["input", "output"]',
    named: str,
    ports: "Sequence[dict[str, Any]]",
    pin_groups: "Sequence[dict[str, Any]]",
) -> None:
    """Refuse `node` when `named`, a pin its `conversion` names, is no `direction` of it, or
    states no one pin type. A pin of a group is named `<group>.<pin>`."""
    of_its_groups = [
        {**port, "name": f"{group['name']}.{port['name']}"}
        for group in pin_groups
        for port in group.get(f"{direction}s", ())
    ]
    port = next((port for port in (*ports, *of_its_groups) if port["name"] == named), None)
    if port is None:
        raise NodeDeclarationRefusal(
            f"`{node}` states in `conversion` that it converts the {direction} `{named}`, and it "
            f"has no such {direction}. To fix: name one it has, a pin of a group as "
            f"`<group>.<pin>`.",
            finding_code="conversion_names_no_pin",
            node=node,
            pin=named,
        )
    _refuse_an_end_stating_no_one_pin_type(node, direction, port)


# The pin types a wire never carries, which the engine refuses on a conversion's end.
_PIN_TYPES_TAKING_NO_WIRE: Final = ("node_reference", "pin_type_choice")


def _refuse_an_end_stating_no_one_pin_type(
    node: str, direction: Literal["input", "output"], port: "dict[str, Any]"
) -> None:
    """Refuse `node` when its wired `port` states no one pin type a wire carries.

    The engine reads a conversion's two ends as exactly one pin type each, and refuses any
    other end when the project describes the node type; this names it at decoration instead.
    A shader's port states no declaration, and the texture it carries is that one type.
    """
    if "pin_declaration" not in port:
        return
    declared = port["pin_declaration"]["pin_type"]
    name = port["name"]
    if declared["kind"] == "is":
        pin_type = declared["pin_type"]["type"]
        if pin_type not in _PIN_TYPES_TAKING_NO_WIRE:
            return
        takes = f"a {pin_type}, which no wire carries"
    elif declared["kind"] == "any":
        takes = "any type"
    elif declared["kind"] == "one_of":
        takes = "one of several types"
    elif declared["kind"] == "same_as_input":
        takes = f"the type of `{declared['input_port_name']}`'s link"
    else:
        takes = f"the type `{declared['input_name']}` chooses"
    raise NodeDeclarationRefusal(
        f"`{node}` states a `conversion`, and its {direction} `{name}` takes {takes}, and a "
        f"conversion is judged by the one pin type each end states. To fix: type `{name}` by "
        f"exactly one pin type, or leave `conversion` out.",
        finding_code="conversion_end_states_no_one_pin_type",
        node=node,
        pin=name,
    )


def _refuse_more_than_one_input_taking_a_wire(
    node: str, kind: NodeKindDeclared, wired_inputs: "Sequence[dict[str, Any]]"
) -> NoReturn:
    """Refuse `node`, of `kind`, for the two or more `wired_inputs` it has, naming the fix.

    A node function's streams are named first and its value inputs after them; a value input
    beside a stream is not counted, so one is named only where the node has no stream. Every
    input of a function or shader node takes a wire.
    """
    if kind == PROCESS_NODE_KIND:
        fields = [port["name"] for port in wired_inputs if "pin_default" in port]
        streams = [port["name"] for port in wired_inputs if "pin_default" not in port]
        named = [*streams, *fields]
        to_fix = (
            "keep one input that takes a wire, the `InputPin` of what it converts, beside which "
            "each value input is read by its builds"
        )
    else:
        named = [port["name"] for port in wired_inputs]
        to_fix = (
            f"drop {_listed(named[1:])}, as every input of a {kind} node takes a wire, or write "
            f"it as one function under `@node(...)`, whose value inputs beside its stream a "
            f"conversion does not count"
        )
    pin = named[1]
    _refuse_the_shape(
        node,
        f"{_counted(named, 'input')} that take a wire, {_listed(named)}",
        to_fix,
        pin=pin,
    )


def _refuse_the_shape(node: str, has: str, to_fix: str, *, pin: Optional[str] = None) -> NoReturn:
    raise NodeDeclarationRefusal(
        f"`{node}` states `conversion=True` and has {has}. To fix: {to_fix}, or leave "
        f"`conversion=True` out.",
        finding_code="conversion_not_one_input_to_one_output",
        node=node,
        pin=pin,
    )


def _takes_a_wire(input_port: "dict[str, Any]") -> bool:
    return input_port.get("input_mode", {}).get("mode") != "handed_to_its_node"


def _counted(names: "Sequence[str]", what: Literal["input", "output"]) -> str:
    """Two or more `names`, counted as `what`s."""
    count = len(names)
    in_words = (
        _COUNT_OF_TWO_OR_MORE_IN_WORDS[count - 2]
        if count - 2 < len(_COUNT_OF_TWO_OR_MORE_IN_WORDS)
        else str(count)
    )
    return f"{in_words} {what}s"


def _listed(names: "Sequence[str]") -> str:
    quoted = [f"`{name}`" for name in names]
    if len(quoted) <= 2:
        return " and ".join(quoted)
    return f"{', '.join(quoted[:-1])} and {quoted[-1]}"


def _refuse_a_category_that_is_no_path(category: object) -> str:
    if not isinstance(category, str):
        raise TypeError(
            f"@node.meta takes its category as a str, got {category!r}. A category is "
            f'the group an editor files the node type under, `"Effects"`, or a path '
            f'into a group inside one, `"Effects/Stylize"`.'
        )
    if any(not level.strip() for level in category.split(NODE_CATEGORY_PATH_SEPARATOR)):
        raise ValueError(
            f"@node.meta category {category!r} names a group with no name. A category is "
            f'`"Effects"` or a path whose every level is named, `"Effects/Stylize"`.'
        )
    return category


def hold_node_meta_for_the_kind_decorator(node_under_declaration: object, declared: NodeMeta) -> None:
    """Keep what a `@node.meta` under a kind decorator declares where that decorator takes it."""
    held = take_node_meta_held_for_the_kind_decorator(node_under_declaration)
    setattr(
        node_under_declaration,
        NODE_META_HELD_FOR_THE_KIND_DECORATOR_ATTRIBUTE,
        {**held, **declared},
    )


def take_node_meta_held_for_the_kind_decorator(node_under_declaration: object) -> NodeMeta:
    """What `@node.meta` declared under the kind decorator now declaring this node, taken off it.

    Read from the function's or class's own attributes, so a class never takes what a
    class it extends declared.
    """
    held = vars(node_under_declaration).get(NODE_META_HELD_FOR_THE_KIND_DECORATOR_ATTRIBUTE)
    if held is None:
        return {}
    delattr(node_under_declaration, NODE_META_HELD_FOR_THE_KIND_DECORATOR_ATTRIBUTE)
    return NodeMeta(**held)
