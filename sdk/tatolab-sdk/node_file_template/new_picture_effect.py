# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

from typing import Annotated

from tatolab.sdk import Description, NumberRange, Texture, node


# The shader runs on the GPU for every pixel. `image.pixel` is the pixel at this place, and
# `image.sample(image.uv + offset)` reads another, with `uv` going from 0 to 1 across the picture.
@node.meta(category="Filters", description="Fade a picture toward black and white by `amount`.")
@node.shader(
    """
float4 NewPictureEffect(ImageInput image, float amount)
{
    float brightness = dot(image.pixel.rgb, float3(0.2126, 0.7152, 0.0722));
    return float4(lerp(image.pixel.rgb, brightness.xxx, amount), image.pixel.a);
}
""",
)
def NewPictureEffect(
    image: Annotated[Texture, Description("The picture the effect is drawn on.")],
    amount: Annotated[
        float,
        NumberRange(minimum=0.0, maximum=1.0),
        Description("0 leaves the picture as it is, 1 takes all its color."),
    ] = 0.5,
) -> Annotated[Texture, Description("The picture with the effect.")]: ...
