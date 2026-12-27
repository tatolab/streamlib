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


_CARD_VIDEO_SIZES = "\n".join(
    f"    if (slot == {slot + 1}u) {card_binding_names(slot)[0]}.GetDimensions(width, height);"
    for slot in range(CARD_IMAGE_SLOTS)
)

CARD_READS_SLANG = "\n\n".join(
    (
        card_read_slang("card_video", "float4", 0, ".SampleLevel(st, 0.0)"),
        card_read_slang("card_mask", "float", 1, ".SampleLevel(st, 0.0).r"),
        card_read_slang("card_depth", "float", 2, ".SampleLevel(st, 0.0).r"),
        "// The size of image slot `slot`'s video.\n"
        "void card_video_size(uint slot, out uint width, out uint height) {\n"
        "    width = 1u;\n"
        "    height = 1u;\n"
        f"{_CARD_VIDEO_SIZES}\n"
        "}",
    )
)

#: The mask values a camera card fades in over in the color pass, from nothing shown to wholly
#: shown. A segmentation mask is the model's likelihood, soft across a few of the video's
#: pixels. The band sits above its middle: lower, the likelihood still holds the wall behind the
#: person, which shows as a pale halo around the hair.
CARD_EDGE_FROM = 0.4
CARD_EDGE_TO = 0.7
#: How far in, in video pixels, the outermost edge of a card's mask reads its video from, past
#: the band where the background the person stood against still shows through.
CARD_FRINGE_TEXELS = 4.0

#: The color pass's read of a camera card's video near its mask's edge.
CARD_EDGE_READ_SLANG = f"""
// The mask values a camera card fades in over, from nothing shown to wholly shown.
static const float CARD_EDGE_FROM = {CARD_EDGE_FROM!r};
static const float CARD_EDGE_TO = {CARD_EDGE_TO!r};
// How far in, in video texels, the outermost edge of a card's mask reads its video from.
static const float CARD_FRINGE_TEXELS = {CARD_FRINGE_TEXELS!r};

// How much of a camera card shows where its mask is `mask`: faded in over the mask's edge rather
// than cut along it, so the edge has no steps, and 1 within it.
float card_coverage(float mask) {{
    return smoothstep(CARD_EDGE_FROM, CARD_EDGE_TO, mask);
}}

// Camera card `slot`'s video at `st`, where its mask is `mask`. In the mask's edge, where the
// video still holds some of the background the person stood against, it is read further in
// along the mask's slope, from the person, so the old background leaves no fringe.
float3 card_video_within_its_mask(uint slot, float2 st, float mask) {{
    if (mask >= CARD_EDGE_TO) return card_video(slot, st).rgb;
    uint width = 1u, height = 1u;
    card_video_size(slot, width, height);
    float2 texel = 1.0 / float2(float(max(width, 1u)), float(max(height, 1u)));
    float2 across = float2(texel.x * 2.0, 0.0);
    float2 down = float2(0.0, texel.y * 2.0);
    float2 slope = float2(card_mask(slot, st + across) - card_mask(slot, st - across),
                          card_mask(slot, st + down) - card_mask(slot, st - down));
    float steepness = length(slope);
    if (steepness < 1e-4) return card_video(slot, st).rgb;
    float inward = (CARD_EDGE_TO - mask) / (CARD_EDGE_TO - CARD_EDGE_FROM) * CARD_FRINGE_TEXELS;
    return card_video(slot, st + slope / steepness * inward * texel).rgb;
}}
"""
