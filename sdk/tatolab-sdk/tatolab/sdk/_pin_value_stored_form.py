# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""A pin's value in the stored JSON form a pin of its type holds it in, or refused with why."""

from __future__ import annotations

import dataclasses
import math
from collections.abc import Mapping
from typing import Final, Literal, Optional

from ._bundle_pin_type import HEAVY_MEMBER_TYPES_A_BUNDLE_CARRIES
from ._contract_pin_types import (
    BUILT_IN_PIN_TYPES,
    BuiltInPinTypeName,
    BundleMember,
    PinAnnotations,
    PinType,
    PinTypeDescription,
)
from ._pin_type_choice import PinTypeChoice
from ._node_reference_class import node_name_a_node_reference_holds
from ._pin_types import INTEGER_BOUNDS_OF_EACH_SIZE, PIN_VALUE_CLASSES, Asset, PinValueOfParts

__all__ = [
    "words_refusing_a_finish_off_the_pin_does_not_hold",
    "PIN_TYPE_DESCRIPTION_BY_NAME",
    "PinValueNotTaken",
    "PinValueNotTakenKind",
    "stored_form_of_a_pin_value",
]

PIN_TYPE_DESCRIPTION_BY_NAME: Final[dict[BuiltInPinTypeName, PinTypeDescription]] = {
    row.name: row for row in BUILT_IN_PIN_TYPES
}
"""Each built-in pin type's row, by its name."""


type PinValueNotTakenKind = Literal[
    "not_of_its_type",
    "outside_its_exact_size",
    "not_finite",
    "not_an_option",
    "outside_its_range",
]
"""Why a pin does not hold a value."""


class PinValueNotTaken(ValueError):
    """A value a pin of its type does not hold: the value refused, and why, worded to follow it."""

    def __init__(self, value: object, why: str, *, kind: PinValueNotTakenKind, pin_type: PinType) -> None:
        super().__init__(f"{value!r}, {why}")
        self.value: object = value
        """The value refused: the whole value, or the element of a List that was refused."""
        self.why: str = why
        """Why, as a clause that follows the value, such as `which is not a Float`."""
        self.kind: PinValueNotTakenKind = kind
        """What kind of refusal it is."""
        self.pin_type: PinType = pin_type
        """The type the refused value was judged as: the pin's, or a List's element type."""


def stored_form_of_a_pin_value(
    value: object, pin_type: PinType, annotations: Optional[PinAnnotations] = None
) -> object:
    """`value` in the stored JSON form a pin of `pin_type` holds it in, inside the range
    `annotations` state; refused with `PinValueNotTaken` when the pin does not hold it."""
    stored = _stored_form_of_its_type(value, pin_type)
    number_range = (annotations or {}).get("range")
    if number_range is not None and isinstance(stored, (int, float)) and not isinstance(stored, bool):
        minimum, maximum = number_range.get("minimum"), number_range.get("maximum")
        if (minimum is not None and stored < minimum) or (maximum is not None and stored > maximum):
            raise PinValueNotTaken(
                stored,
                f"outside its `NumberRange(minimum={minimum!r}, maximum={maximum!r})`",
                kind="outside_its_range",
                pin_type=pin_type,
            )
    return stored


# The largest whole number an Integer of no exact size holds: a JSON number is exact to 2^53.
_LARGEST_EXACT_WHOLE_NUMBER: Final = 2**53

# The largest magnitude a `float32` holds.
_FLOAT32_LARGEST: Final = 3.4028234663852886e38


def words_refusing_a_finish_off_the_pin_does_not_hold(
    pin_named: str, pin_type: PinType, annotations: PinAnnotations, python_form: str
) -> Optional[str]:
    """Why the `FinishOff` value among `annotations` is one the pin does not hold as it is, which
    a client sets with no conversion; `None` when it holds it, or none is stated."""
    if "finish_off" not in annotations:
        return None
    finish_off = annotations["finish_off"]
    try:
        stored = stored_form_of_a_pin_value(finish_off, pin_type, annotations)
    except PinValueNotTaken as not_taken:
        return (
            f"{pin_named} carries `FinishOff({finish_off!r})`, {not_taken.why}, and a client sets "
            f"that value on the pin as it is. To fix: give `FinishOff` a value of the pin's own "
            f"form, {python_form}, that the pin holds."
        )
    if stored != finish_off:
        return (
            f"{pin_named} carries `FinishOff({finish_off!r})`, which the pin holds as {stored!r}, "
            f"and a client sets the value on the pin as it is. To fix: write `FinishOff({stored!r})`."
        )
    return None


def _stored_form_of_its_type(value: object, pin_type: PinType) -> object:
    row = PIN_TYPE_DESCRIPTION_BY_NAME[pin_type["type"]]
    not_of_its_type = PinValueNotTaken(
        value, f"which is not a {row.label}", kind="not_of_its_type", pin_type=pin_type
    )
    match pin_type:
        case {"type": "boolean"}:
            if not isinstance(value, bool):
                raise not_of_its_type
            return value
        case {"type": "integer"}:
            if isinstance(value, bool) or not isinstance(value, int):
                raise not_of_its_type
            exact_size = pin_type.get("exact_size")
            lowest, highest = (
                (-_LARGEST_EXACT_WHOLE_NUMBER, _LARGEST_EXACT_WHOLE_NUMBER)
                if exact_size is None
                else INTEGER_BOUNDS_OF_EACH_SIZE[exact_size]
            )
            if not lowest <= value <= highest:
                raise PinValueNotTaken(
                    value,
                    f"outside the {lowest} to {highest} "
                    + ("an Integer of no exact size holds" if exact_size is None else f"its exact size `{exact_size}` holds"),
                    kind="outside_its_exact_size",
                    pin_type=pin_type,
                )
            return value
        case {"type": "float"}:
            if isinstance(value, bool) or not isinstance(value, (int, float)):
                raise not_of_its_type
            if not math.isfinite(value):
                raise PinValueNotTaken(
                    value, "and a stored number is finite", kind="not_finite", pin_type=pin_type
                )
            if pin_type.get("exact_size") == "float32" and abs(value) > _FLOAT32_LARGEST:
                raise PinValueNotTaken(
                    value,
                    f"beyond the ±{_FLOAT32_LARGEST} its exact size `float32` holds",
                    kind="outside_its_exact_size",
                    pin_type=pin_type,
                )
            return float(value)
        case {"type": "color" | "vector" | "rectangle" | "transform"}:
            value_class = _the_value_class_of(pin_type)
            if type(value) is not value_class:
                raise not_of_its_type
            return value.stored_value()
        case {"type": "string"}:
            if not isinstance(value, str):
                raise not_of_its_type
            return value
        case {"type": "menu", "option_names": option_names}:
            if value not in option_names:
                raise PinValueNotTaken(
                    value,
                    f"which is none of its options, "
                    f"{', '.join(repr(option) for option in option_names)}",
                    kind="not_an_option",
                    pin_type=pin_type,
                )
            return value
        case {"type": "asset"}:
            if type(value) is not Asset:
                raise not_of_its_type
            return value.stored_value()
        case {"type": "node_reference"}:
            node_name = node_name_a_node_reference_holds(value)
            if node_name is None:
                raise not_of_its_type
            return {"node": node_name}
        case {"type": "list_of", "element_type": element_type}:
            if not isinstance(value, (list, tuple)):
                raise not_of_its_type
            return [
                _stored_form_of_its_type(element, element_type)
                for element in value  # pyright: ignore[reportUnknownVariableType]
            ]
        case {"type": "bundle", "members": members} if any(
            member["member_type"]["type"] in HEAVY_MEMBER_TYPES_A_BUNDLE_CARRIES
            for member in members
        ):
            return _stored_form_of_the_small_members_of_a_bundle(value, members, pin_type)
        case {"type": "bundle", "members": members}:
            if not dataclasses.is_dataclass(value) or isinstance(value, type):
                raise not_of_its_type
            if {field.name for field in dataclasses.fields(value)} != {
                member["name"] for member in members
            }:
                raise PinValueNotTaken(
                    value,
                    f"whose fields are not its members, "
                    f"{', '.join(repr(member['name']) for member in members)}",
                    kind="not_of_its_type",
                    pin_type=pin_type,
                )
            return {
                member["name"]: _stored_form_of_its_type(
                    getattr(value, member["name"]), member["member_type"]
                )
                for member in members
            }
        case {"type": "pin_type_choice"}:
            if not isinstance(value, PinTypeChoice):
                raise not_of_its_type
            among = pin_type.get("among", [])
            if among and value.chosen not in among:
                raise PinValueNotTaken(
                    value,
                    f"which chooses none of the types it may choose, "
                    f"{', '.join(repr(choosable) for choosable in among)}",
                    kind="not_an_option",
                    pin_type=pin_type,
                )
            return value.chosen
        case _:
            raise not_of_its_type


def _stored_form_of_the_small_members_of_a_bundle(
    value: object, members: "list[BundleMember]", pin_type: PinType
) -> "dict[str, object]":
    """`value`, a mapping of the small members of a bundle holding a Texture, in the stored form
    each member's type holds it: a Texture member, which only a link carries, is left out, and
    each small member declaring no default is named."""
    if not isinstance(value, Mapping):
        raise PinValueNotTaken(
            value,
            "which is not a mapping of its members other than a Texture",
            kind="not_of_its_type",
            pin_type=pin_type,
        )
    held: "Mapping[object, object]" = value  # pyright: ignore[reportUnknownVariableType]
    small_members = [
        member
        for member in members
        if member["member_type"]["type"] not in HEAVY_MEMBER_TYPES_A_BUNDLE_CARRIES
    ]
    names = {member["name"] for member in small_members}
    needed = {member["name"] for member in small_members if "default_value" not in member}
    if not needed <= set(held) <= names:
        raise PinValueNotTaken(
            value,
            f"whose keys are not among its members other than a Texture, "
            f"{', '.join(repr(member['name']) for member in small_members)}, "
            f"naming each with no default",
            kind="not_of_its_type",
            pin_type=pin_type,
        )
    return {
        member["name"]: _stored_form_of_its_type(held[member["name"]], member["member_type"])
        for member in small_members
        if member["name"] in held
    }


def _the_value_class_of(pin_type: PinType) -> type[PinValueOfParts]:
    (value_class,) = [
        value_class for value_class in PIN_VALUE_CLASSES if value_class.pin_type == pin_type
    ]
    return value_class

