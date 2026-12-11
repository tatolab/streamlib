# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""`DepthToPoints`: a color picture and its depth drawn as a cloud of points a virtual camera
looks at from another angle.

Each point is a pixel of the depth picture, lifted to the distance its depth names and colored
from the color picture, then drawn as a round dot with a depth test, so near points hide far
ones. The whole cloud is built and drawn on the GPU in one instanced draw: no point crosses to
the CPU.
"""

from __future__ import annotations

import math
import struct
from collections.abc import Callable
from dataclasses import dataclass
from typing import Annotated

from tatolab.stream import (
    FormerlyNamed,
    ColorInfo,
    Description,
    GpuContextLimitedAccess,
    GpuSurfaceHandle,
    Input,
    InputPin,
    Label,
    NodeOutputTextureRing,
    NumberRange,
    OutputPin,
    RuntimeContextFullAccess,
    RuntimeContextLimitedAccess,
    StreamDelivery,
    Texture,
    TexturePixelFormats,
    TextureToWrite,
    node,
)

__all__ = ["DepthToPoints"]

COLOR_TEXTURE_FORMAT = "rgba8_unorm"
DEPTH_TEXTURE_FORMAT = "r32_float"
MASK_TEXTURE_FORMAT = "r8_unorm"
POINTS_TEXTURE_FORMAT = "rgba8_unorm"

#: The most points one frame draws. A depth picture with more pixels is sampled every few pixels
#: across and down, so a 1080p picture draws one point for every 3x3 pixels.
MOST_POINTS_A_FRAME_DRAWS = 400_000

_POINTS_TEXTURE_USAGE = ["render_attachment", "texture_binding", "copy_src"]
_LANDING_TEXTURE_USAGE = ["texture_binding"]
_DEPTH_TARGET_FORMAT = "depth32_float"
_DEPTH_TARGET_USAGE = ["depth_attachment"]
_VERTICES_PER_POINT = 6

# near, far, tan(fov / 2), orbit, tilt, point size; the grid's columns, rows and step; the depth,
# color and mask pictures' extents; whether a mask is bound; the points picture's extent; the
# edge cut.
_DRAW_PARAMETERS = struct.Struct("<6f10I3f")

_POINTS_VERTEX_SLANG = """
struct DrawParameters {
    float near;
    float far;
    float tan_half_field_of_view;
    float orbit;
    float tilt;
    float point_size;
    uint grid_columns;
    uint grid_rows;
    uint grid_step;
    uint depth_width;
    uint depth_height;
    uint color_width;
    uint color_height;
    uint mask_width;
    uint mask_height;
    uint has_mask;
    float points_width;
    float points_height;
    float edge_cut;
};
[[vk::push_constant]] ConstantBuffer<DrawParameters> parameters;

[[vk::binding(0, 0)]] Sampler2D depth;
[[vk::binding(1, 0)]] Sampler2D color;
[[vk::binding(2, 0)]] Sampler2D mask;

static const float2 DOT_CORNERS[6] = {
    float2(-0.5, -0.5), float2(0.5, -0.5), float2(0.5, 0.5),
    float2(-0.5, -0.5), float2(0.5, 0.5), float2(-0.5, 0.5),
};
// The virtual camera's own near and far planes, in meters, outside every Near and Far the inputs
// take: a point nearer than 1 mm or farther than 100 km once turned is left out.
static const float CAMERA_NEAR = 0.001;
static const float CAMERA_FAR = 100000.0;
static const int2 NEIGHBORS[4] = { int2(1, 0), int2(-1, 0), int2(0, 1), int2(0, -1) };
// Outside every clip plane, so the dot is never drawn.
static const float4 NOWHERE = float4(2.0, 2.0, 2.0, 1.0);

struct Dot {
    float4 position : SV_Position;
    float4 color : COLOR;
    float2 corner : TEXCOORD0;
};

int2 texel_at(float2 uv, uint width, uint height) {
    return clamp(int2(uv * float2(width, height)), int2(0), int2(int(width) - 1, int(height) - 1));
}

Dot main(uint vertex_index : SV_VulkanVertexID, uint point_index : SV_VulkanInstanceID) {
    Dot drawn;
    drawn.corner = DOT_CORNERS[vertex_index];
    drawn.color = float4(0.0);
    drawn.position = NOWHERE;

    uint2 cell = uint2(point_index % parameters.grid_columns, point_index / parameters.grid_columns);
    int2 depth_texel = min(
        int2(cell * parameters.grid_step + parameters.grid_step / 2),
        int2(int(parameters.depth_width) - 1, int(parameters.depth_height) - 1));
    float2 uv = (float2(depth_texel) + 0.5) / float2(parameters.depth_width, parameters.depth_height);

    if (parameters.has_mask != 0
            && mask.Load(int3(texel_at(uv, parameters.mask_width, parameters.mask_height), 0)).r < 0.5) {
        return drawn;
    }

    // Depth is nearness, 1 at Near and 0 at Far, linear in inverse distance as a model's
    // relative inverse depth is.
    float nearness = saturate(depth.Load(int3(depth_texel, 0)).r);

    // Where depth jumps to a neighboring point, the pixel sits on an edge whose depth is a
    // blend of the near and the far side: drawn, it trails off into the space between them.
    int2 last_texel = int2(int(parameters.depth_width) - 1, int(parameters.depth_height) - 1);
    int neighbor_step = int(parameters.grid_step);
    float steepest = 0.0;
    for (int neighbor = 0; neighbor < 4; neighbor++) {
        int2 beside = clamp(depth_texel + NEIGHBORS[neighbor] * neighbor_step, int2(0), last_texel);
        steepest = max(steepest, abs(saturate(depth.Load(int3(beside, 0)).r) - nearness));
    }
    if (steepest > parameters.edge_cut) {
        return drawn;
    }
    float meters = 1.0 / lerp(1.0 / parameters.far, 1.0 / parameters.near, nearness);

    // The pixel's ray from the camera that took the picture, at that distance.
    float depth_aspect = float(parameters.depth_width) / float(parameters.depth_height);
    float3 position = float3(
        (uv.x * 2.0 - 1.0) * parameters.tan_half_field_of_view * depth_aspect * meters,
        (1.0 - uv.y * 2.0) * parameters.tan_half_field_of_view * meters,
        -meters);

    // Orbit turns the cloud about the vertical at Near, where the nearest point of the picture,
    // most often the person in it, sits; Tilt turns it about the horizontal there.
    float3 pivot = float3(0.0, 0.0, -parameters.near);
    float3 around = position - pivot;
    float orbit_cos = cos(parameters.orbit);
    float orbit_sin = sin(parameters.orbit);
    around = float3(
        around.x * orbit_cos + around.z * orbit_sin,
        around.y,
        -around.x * orbit_sin + around.z * orbit_cos);
    float tilt_cos = cos(parameters.tilt);
    float tilt_sin = sin(parameters.tilt);
    around = float3(
        around.x,
        around.y * tilt_cos - around.z * tilt_sin,
        around.y * tilt_sin + around.z * tilt_cos);
    position = around + pivot;

    float ahead = -position.z;
    if (ahead <= CAMERA_NEAR) {
        return drawn;
    }
    float points_aspect = parameters.points_width / parameters.points_height;
    float4 clip = float4(
        position.x / (parameters.tan_half_field_of_view * points_aspect),
        -position.y / parameters.tan_half_field_of_view,
        (CAMERA_FAR * (ahead - CAMERA_NEAR)) / (CAMERA_FAR - CAMERA_NEAR),
        ahead);
    clip.xy += drawn.corner * parameters.point_size * 2.0
        / float2(parameters.points_width, parameters.points_height) * clip.w;

    drawn.position = clip;
    drawn.color = float4(
        color.Load(int3(texel_at(uv, parameters.color_width, parameters.color_height), 0)).rgb,
        1.0);
    return drawn;
}
"""

_POINTS_FRAGMENT_SLANG = """
float4 main(float4 fragment_position : SV_Position, float4 color : COLOR, float2 corner : TEXCOORD0) : SV_Target {
    if (dot(corner, corner) > 0.25) {
        discard;
    }
    return color;
}
"""


@dataclass(frozen=True)
class PointGrid:
    """The depth pixels one frame draws a point for: every `step`th pixel across and down."""

    columns: int
    rows: int
    step: int

    @property
    def point_count(self) -> int:
        return self.columns * self.rows


def point_grid_of(depth_width: int, depth_height: int) -> PointGrid:
    """The grid of at most `MOST_POINTS_A_FRAME_DRAWS` points over a depth picture's pixels."""
    step = max(1, math.ceil(math.sqrt(depth_width * depth_height / MOST_POINTS_A_FRAME_DRAWS)))
    return PointGrid(
        columns=math.ceil(depth_width / step), rows=math.ceil(depth_height / step), step=step
    )


@dataclass(frozen=True)
class PointsCamera:
    """What the virtual camera and the cloud are set to, as the node's inputs state them."""

    near: float
    far: float
    field_of_view_degrees: float
    orbit_degrees: float
    tilt_degrees: float
    point_size: float
    edge_cut: float = 1.0


def draw_parameters_of(
    camera: PointsCamera,
    grid: PointGrid,
    depth_extent: "tuple[int, int]",
    color_extent: "tuple[int, int]",
    mask_extent: "tuple[int, int] | None",
    points_extent: "tuple[int, int]",
) -> bytes:
    """The draw's push-constant block. Near is kept short of Far, so a point's distance is
    always defined."""
    near = max(camera.near, 1e-3)
    far = max(camera.far, near + 1e-3)
    mask_width, mask_height = mask_extent or (1, 1)
    return _DRAW_PARAMETERS.pack(
        near,
        far,
        math.tan(math.radians(camera.field_of_view_degrees) / 2.0),
        math.radians(camera.orbit_degrees),
        math.radians(camera.tilt_degrees),
        camera.point_size,
        grid.columns,
        grid.rows,
        grid.step,
        *depth_extent,
        *color_extent,
        mask_width,
        mask_height,
        int(mask_extent is not None),
        float(points_extent[0]),
        float(points_extent[1]),
        camera.edge_cut,
    )


class _LandedPicture:
    """The newest frame of one input, copied into a texture this node owns, so a draw on another
    input's frame can still read it."""

    def __init__(self, input_name: str, texture_format: str) -> None:
        self._input_name = input_name
        self._texture_format = texture_format
        self._landing_ring = NodeOutputTextureRing(texture_format, _LANDING_TEXTURE_USAGE, depth=1)
        self.texture: "GpuSurfaceHandle | None" = None
        self.extent: "tuple[int, int] | None" = None

    def land(self, gpu: GpuContextLimitedAccess, frame: Texture) -> None:
        texture = self._landing_ring.next_texture_for_this_frame(gpu, frame.width, frame.height)
        try:
            gpu.copy_surface_to_surface(frame.surface_id, texture)
        except RuntimeError as copy_refusal:
            raise ValueError(
                f"DepthToPoints: the {self._input_name} frame {frame.surface_id!r} "
                f"({frame.width}x{frame.height}) could not be copied into an "
                f"{self._texture_format} texture: {copy_refusal}"
            ) from copy_refusal
        self.texture = texture
        self.extent = (frame.width, frame.height)


class _DepthTarget:
    """The depth attachment each draw tests against, acquired again only when the points picture
    outgrows it."""

    def __init__(self) -> None:
        self._texture: "GpuSurfaceHandle | None" = None
        self._extent = (0, 0)

    def at_least(self, gpu: GpuContextLimitedAccess, extent: "tuple[int, int]") -> GpuSurfaceHandle:
        if self._texture is None or extent[0] > self._extent[0] or extent[1] > self._extent[1]:
            self._extent = (max(extent[0], self._extent[0]), max(extent[1], self._extent[1]))
            self._texture = gpu.acquire_texture(
                self._extent[0], self._extent[1], _DEPTH_TARGET_FORMAT, _DEPTH_TARGET_USAGE
            )
        return self._texture


@node.meta(
    category="3D",
    description="Draw a color picture and its depth as a cloud of points, seen from another "
    "angle: turn Orbit to look at a person from the side.",
)
@node(execution="reactive")
def DepthToPoints(
    *,
    color: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(COLOR_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description("The picture each point takes its color from"),
            Label("Color"),
            FormerlyNamed("colour"),
        ]
    ],
    depth: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(DEPTH_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description(
                "How near each pixel is, 1 at Near and 0 at Far, as Estimate depth writes it; "
                "each depth frame draws one picture"
            ),
            Label("Depth"),
        ]
    ],
    mask: InputPin[
        Annotated[
            Texture,
            TexturePixelFormats(MASK_TEXTURE_FORMAT),
            StreamDelivery("newest"),
            Description("Where to draw points: white is drawn and black is left out"),
            Label("Mask"),
        ]
    ],
    near: Input[
        Annotated[
            float,
            NumberRange(minimum=0.01, maximum=100.0),
            Description("How far away, in meters, a depth of 1 is"),
            Label("Near"),
        ]
    ] = Input(0.5),
    far: Input[
        Annotated[
            float,
            NumberRange(minimum=0.02, maximum=1000.0),
            Description("How far away, in meters, a depth of 0 is"),
            Label("Far"),
        ]
    ] = Input(3.0),
    field_of_view: Input[
        Annotated[
            float,
            NumberRange(minimum=10.0, maximum=120.0),
            Description(
                "The camera's view from top to bottom, in degrees, for the camera that took the "
                "picture and the one that looks at the points"
            ),
            Label("Field of view"),
        ]
    ] = Input(60.0),
    orbit: Input[
        Annotated[
            float,
            NumberRange(minimum=-180.0, maximum=180.0),
            Description("How far to turn the cloud left or right, in degrees, about Near"),
            Label("Orbit"),
        ]
    ] = Input(-31.0),
    tilt: Input[
        Annotated[
            float,
            NumberRange(minimum=-89.0, maximum=89.0),
            Description("How far to tip the cloud toward or away from the camera, in degrees"),
            Label("Tilt"),
        ]
    ] = Input(8.0),
    point_size: Input[
        Annotated[
            float,
            NumberRange(minimum=0.5, maximum=32.0),
            Description("Each point's width in pixels of the picture drawn"),
            Label("Point size"),
        ]
    ] = Input(4.2),
    edge_cut: Input[
        Annotated[
            float,
            NumberRange(minimum=0.0, maximum=1.0),
            Description(
                "Leave out a point whose depth differs from a neighboring point's by more than "
                "this, so a person's outline does not trail off behind them; 1 draws every point"
            ),
            Label("Edge cut"),
        ]
    ] = Input(0.05),
    points: OutputPin[
        Annotated[
            Texture,
            TexturePixelFormats(POINTS_TEXTURE_FORMAT),
            Description("The points, on transparent black, at the depth picture's size"),
            Label("Points"),
        ]
    ],
    ctx: RuntimeContextFullAccess,
) -> Callable[[RuntimeContextLimitedAccess], None]:
    """Draws one picture of points for each depth frame, from the newest color and mask frames
    that arrived before it. No picture is drawn until a color frame has arrived; without a mask
    every point is drawn."""
    points_kernel = ctx.gpu_full_access.create_graphics_kernel(
        color_attachment_formats=[POINTS_TEXTURE_FORMAT],
        vertex_source=_POINTS_VERTEX_SLANG,
        fragment_source=_POINTS_FRAGMENT_SLANG,
        push_constant_size=_DRAW_PARAMETERS.size,
        bindings={
            "depth": ("sampled_texture", ["vertex"]),
            "color": ("sampled_texture", ["vertex"]),
            "mask": ("sampled_texture", ["vertex"]),
        },
        label="depth-to-points",
        depth_test="less",
        depth_write=True,
    )
    points_textures = NodeOutputTextureRing(POINTS_TEXTURE_FORMAT, _POINTS_TEXTURE_USAGE)
    landed_color = _LandedPicture("Color", COLOR_TEXTURE_FORMAT)
    landed_mask = _LandedPicture("Mask", MASK_TEXTURE_FORMAT)
    depth_target = _DepthTarget()

    def each_frame(frame_ctx: RuntimeContextLimitedAccess) -> None:
        gpu = frame_ctx.gpu_limited_access
        color_frame = color.read()
        if color_frame is not None:
            landed_color.land(gpu, color_frame)
        mask_frame = mask.read()
        if mask_frame is not None:
            landed_mask.land(gpu, mask_frame)
        depth_frame = depth.read()
        if depth_frame is None or landed_color.texture is None or landed_color.extent is None:
            return

        extent = (depth_frame.width, depth_frame.height)
        grid = point_grid_of(*extent)
        camera = PointsCamera(
            near=near.get(),
            far=far.get(),
            field_of_view_degrees=field_of_view.get(),
            orbit_degrees=orbit.get(),
            tilt_degrees=tilt.get(),
            point_size=point_size.get(),
            edge_cut=edge_cut.get(),
        )
        points_texture = points_textures.next_texture_for_this_frame(gpu, *extent)
        points_kernel.draw(
            bindings={
                "depth": depth_frame.surface_id,
                "color": landed_color.texture,
                # Without a mask the color picture fills the binding, and the draw reads none.
                "mask": landed_mask.texture or landed_color.texture,
            },
            color_targets=[points_texture],
            extent=extent,
            vertex_count=_VERTICES_PER_POINT,
            instance_count=grid.point_count,
            push_constants=draw_parameters_of(
                camera, grid, extent, landed_color.extent, landed_mask.extent, extent
            ),
            depth_target=depth_target.at_least(gpu, extent),
        )
        points.write(
            TextureToWrite.of_texture(points_texture, ColorInfo()),
            timestamp_ns=depth_frame.timestamp_ns,
        )

    return each_frame
