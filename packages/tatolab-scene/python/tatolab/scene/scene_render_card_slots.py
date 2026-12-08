# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""The image slots one draw binds camera cards' pictures to: each slot's video, mask and depth
bindings, the push constants that map a card to its slot, and the Slang that declares and
reads them."""

from __future__ import annotations

#: How many camera cards' images one draw binds: each a video, a mask and a depth picture.
CARD_IMAGE_SLOTS = 4
#: How many camera cards, by the number the drawing gives them, the push constants map to an
#: image slot: a byte each in `card_slots_0` and `card_slots_1`.
MOST_CARDS_MAPPED = 8


def card_binding_names(slot: int) -> "tuple[str, str, str]":
    """The bindings of image slot `slot`: its video, its mask and its depth picture."""
    return (f"card_video_{slot}", f"card_mask_{slot}", f"card_depth_{slot}")


def pack_card_slots(slot_of_card: "dict[int, int]") -> "tuple[int, int]":
    """`card_slots_0` and `card_slots_1`: for each card number from 1 to `MOST_CARDS_MAPPED`,
    a byte holding the image slot it draws from plus one, or 0 for a card not drawn."""
    packed = 0
    for number, slot in slot_of_card.items():
        if 1 <= number <= MOST_CARDS_MAPPED and 0 <= slot < CARD_IMAGE_SLOTS:
            packed |= (slot + 1) << (8 * (number - 1))
    return packed & 0xFFFFFFFF, packed >> 32


CARD_BINDINGS_SLANG = "\n".join(
    f"[[vk::binding({2 + 3 * slot + index}, 0)]] Sampler2D {name};"
    for slot in range(CARD_IMAGE_SLOTS)
    for index, name in enumerate(card_binding_names(slot))
)


def card_read_slang(function: str, returns: str, binding: int, read: str) -> str:
    """A Slang function reading image slot `slot`'s binding of index `binding` with `read`."""
    branches = "\n".join(
        f"    if (slot == {slot + 1}u) return {card_binding_names(slot)[binding]}{read};"
        for slot in range(CARD_IMAGE_SLOTS)
    )
    return f"{returns} {function}(uint slot, float2 st) {{\n{branches}\n    return {returns}(0);\n}}"


CARD_READS_SLANG = "\n\n".join(
    (
        card_read_slang("card_video", "float4", 0, ".SampleLevel(st, 0.0)"),
        card_read_slang("card_mask", "float", 1, ".SampleLevel(st, 0.0).r"),
        card_read_slang("card_depth", "float", 2, ".SampleLevel(st, 0.0).r"),
    )
)
