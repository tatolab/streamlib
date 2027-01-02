# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""On a GPU that traces rays from a dispatch, a mesh a skeleton or blend shapes bend is in the scene
the rays are traced through at the pose of the very picture drawn: its corners are posed and it is
built again ahead of the rays, and only where its pose changed."""

from __future__ import annotations

import re
import shutil
import struct
import subprocess
from pathlib import Path
from types import SimpleNamespace
from typing import Any

import numpy
import pytest
from scene_render_stand_ins import ValueInput, a_scene_render, driving, kernel_labeled
from tatolab.scene import SceneState, _native, scene_render_traced_light
from tatolab.scene.scene_render_bent_meshes_posed import BENT_MESHES_SLANG
from tatolab.scene.scene_render_traced_scene import Casters
from tatolab.scene.scene_render_what_rays_meet import WHAT_RAYS_MEET_SLANG
from test_scene_render_traced_shadows import PICKS, a_room, view_of

#: A floor and a leg under a panel: the leg's first two points follow its hip and its third, a unit
#: under the knee, the knee. Its blend shape moves the third 3 along Z.
A_LEG = """#usda 1.0
(
    upAxis = "Y"
)

def Xform "World"
{
    def Mesh "Floor"
    {
        int[] faceVertexCounts = [4]
        int[] faceVertexIndices = [0, 1, 2, 3]
        point3f[] points = [(-2, -3, -2), (-2, -3, 2), (2, -3, 2), (2, -3, -2)]
    }
    def SkelRoot "Character"
    {
        double3 xformOp:translate = (2, 0, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Skeleton "Skeleton"
        {
            rel skel:animationSource = </World/Character/Animation>
            uniform token[] joints = ["Hip", "Hip/Knee"]
            uniform matrix4d[] bindTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
            uniform matrix4d[] restTransforms = [( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1) ), ( (1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, -1, 0, 1) )]
        }
        def SkelAnimation "Animation"
        {
            uniform token[] blendShapes = ["swing"]
            float[] blendShapeWeights = [SWING]
        }
        def Mesh "Leg"
        {
            rel skel:skeleton = </World/Character/Skeleton>
            uniform token[] skel:blendShapes = ["swing"]
            rel skel:blendShapeTargets = [</World/Character/Leg/Swing>]
            int[] primvars:skel:jointIndices = [0, 0, 1] (
                elementSize = 1
                interpolation = "vertex"
            )
            float[] primvars:skel:jointWeights = [1, 1, 1] (
                elementSize = 1
                interpolation = "vertex"
            )
            point3f[] points = [(0, 0, 0), (1, 0, 0), (0, -2, 0)]
            int[] faceVertexCounts = [3]
            int[] faceVertexIndices = [0, 1, 2]
            def BlendShape "Swing"
            {
                uniform vector3f[] offsets = [(0, 0, 3)]
                uniform int[] pointIndices = [2]
            }
        }
    }
    def RectLight "Panel"
    {
        float inputs:intensity = 10
        double3 xformOp:translate = (0, 3, 0)
        uniform token[] xformOpOrder = ["xformOp:translate"]
    }
}
"""
LEG, KNEE_STRAIGHT, KNEE_BENT = 1, (1.0, 0.0), (0.0, 1.0)


def a_leg(tmp_path: Path, knee: "tuple[float, float]" = KNEE_STRAIGHT, swing: float = 0.0) -> SceneState:
    """The scene with the leg's knee turned about Z by the angle whose cosine and sine `knee` is."""
    stage = tmp_path / f"leg{swing}.usda"
    stage.write_text(A_LEG.replace("SWING", str(swing)))
    cosine, sine = knee
    turned = (cosine, -sine, 0.0, 0.0, sine, cosine, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0)
    return SceneState(str(stage), added=driving("/World/Character/Skeleton", ("joint:Hip:Knee", turned)))


def posing_kernel(ctx: Any) -> Any:
    (kernel,) = [each for each in ctx.gpu_limited_access.compute_kernels if each.arguments["source"] == BENT_MESHES_SLANG]
    return kernel


def compiled(tmp_path: Path, source: str, stage: str) -> None:
    slangc = shutil.which("slangc")
    if slangc is None:
        pytest.skip("slangc compiles the shaders")
    (tmp_path / "pass.slang").write_text(source)
    ran = subprocess.run(
        [slangc, "pass.slang", "-target", "spirv", "-stage", stage, "-entry", "main", "-o", "pass.spv"],
        cwd=tmp_path, capture_output=True, text=True,
    )
    assert ran.returncode == 0, ran.stderr


def test_the_posing_compiles(tmp_path: Path):
    compiled(tmp_path, BENT_MESHES_SLANG, "compute")


def test_a_bent_mesh_is_posed_and_built_again_ahead_of_the_rays_of_the_same_picture(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(traces_rays=True)
    states.waiting.append(a_leg(tmp_path, KNEE_BENT))
    assert each_frame(ctx) is not False

    gpu, posing = ctx.gpu_limited_access, posing_kernel(ctx)
    (scene,) = gpu.traced_scenes
    assert scene.meshes == [(0, 6), (6, 3)] and scene.may_be_built_again == [LEG]
    (dispatch,) = posing.dispatches
    assert scene.builds == [(dispatch["bindings"]["corners_posed"], [(LEG, 0)])]
    order = gpu.batches[-1]
    (rays,) = [each for each in gpu.compute_kernels if each.dispatches and each is not posing]
    assert order.index(posing) == 0 and order.index(scene) == 1 < order.index(rays)
    assert view_of(kernel_labeled(ctx, PICKS).draws[-1])["every_light"] == 1.0


def test_only_a_pose_that_changed_is_posed_again_and_nothing_is_declared_or_laid_out_for_it(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(traces_rays=True)
    gpu = ctx.gpu_limited_access
    posed = []
    for state in (a_leg(tmp_path), None, None, a_leg(tmp_path, KNEE_BENT), None):
        states.waiting.extend([] if state is None else [state])
        each_frame(ctx)
        posed.append(posing_kernel(ctx) in gpu.batches[-1])
        assert (gpu.traced_scenes[0] in gpu.batches[-1]) == posed[-1]

    assert posed == [True, False, False, True, False]
    assert len(gpu.traced_scenes) == 1 and len(gpu.traced_scenes[0].placements) == 1
    assert len([each for each in gpu.buffers if "storage" in each.usage]) == 2, "the corners at rest and posed"
    (program,) = [each for each in gpu.frame_programs.values() if each.declarations]
    assert len(program.declarations) == 1
    stays = [view_of(draw)["stays"] for draw in kernel_labeled(ctx, "scene-render-traced-average").draws]
    assert stays == [0.0] * 5, "a pose that changes is a move the shadows follow"


def test_a_frame_that_did_not_run_leaves_its_pose_to_the_next(tmp_path: Path):
    each_frame, ctx, states, _, _ = a_scene_render(traces_rays=True)
    gpu = ctx.gpu_limited_access
    states.waiting.append(a_leg(tmp_path))
    each_frame(ctx)
    states.waiting.append(a_leg(tmp_path, KNEE_BENT))
    gpu.refusing = "batch"
    with pytest.raises(RuntimeError):
        each_frame(ctx)
    each_frame(ctx)
    assert posing_kernel(ctx) in gpu.batches[-1]


@pytest.mark.parametrize("bounced", [False, True])
def test_a_gpu_that_traces_no_rays_poses_nothing(tmp_path: Path, bounced: bool):
    each_frame, ctx, states, _, _ = a_scene_render(bounced_light=ValueInput(bounced))
    states.waiting.append(a_leg(tmp_path))
    assert each_frame(ctx) is not False
    gpu = ctx.gpu_limited_access
    assert not gpu.compute_kernels and not any("storage" in each.usage for each in gpu.buffers)


def test_without_room_for_the_posed_corners_the_atlas_keeps_the_shadows(tmp_path: Path, monkeypatch: pytest.MonkeyPatch):
    warnings: "list[str]" = []
    monkeypatch.setattr(scene_render_traced_light.log, "warning", lambda message, **_: warnings.append(message))
    each_frame, ctx, states, _, _ = a_scene_render(traces_rays=True)
    gpu = ctx.gpu_limited_access
    made = gpu.create_geometry_buffer

    def refusing(data: "bytes | None", usage: "list[str]", byte_size: "int | None" = None) -> Any:
        if data is None:
            raise RuntimeError("the GPU has no memory for the corners")
        return made(data, usage, byte_size)

    monkeypatch.setattr(gpu, "create_geometry_buffer", refusing)
    states.waiting.append(a_leg(tmp_path))
    for _ in range(2):
        assert each_frame(ctx) is not False
    assert len(warnings) == 1 and not any(each in gpu.batches[-1] for each in gpu.compute_kernels)


TEXELS_PER_MESH = _native.DrawingTextures.TEXELS_PER_MESH
#: Where the records of two meshes end and the one material's starts, after which is what bends them.
A_MATERIAL = 2 * TEXELS_PER_MESH
WHAT_BENDS_THEM = A_MATERIAL + _native.DrawingTextures.TEXELS_PER_MATERIAL


def records_of_two_meshes() -> "numpy.ndarray":
    records = numpy.zeros((WHAT_BENDS_THEM + 4, 4), dtype="<f4")
    records[[7, 7 + TEXELS_PER_MESH], 0] = -1.0
    records[TEXELS_PER_MESH + 9, 3] = records[TEXELS_PER_MESH + 10, 2] = WHAT_BENDS_THEM
    return records


def a_drawing_of(records: "numpy.ndarray", **otherwise: Any) -> Any:
    """What a drawing of two meshes, of 6 corners and of 3, and one material hands the rays."""
    first_corners = numpy.array([0, 6], dtype="<u4").tobytes()
    held = dict(
        meshes_shown=(first_corners,), corner_count=9, records=records.tobytes(), card_shadow_casters=(0, 0),
        first_material_texel=A_MATERIAL, instanced=[], vertices_generation=1,
    )
    return SimpleNamespace(**{**held, **otherwise})


def a_skinned_one_and_one_of_a_material() -> "numpy.ndarray":
    records = records_of_two_meshes()
    records[7, 0], records[TEXELS_PER_MESH + 10, 1] = 0.0, 1.0
    records[A_MATERIAL + 1 + _native.DrawingTextures.TEXELS_PER_MATERIAL_INPUT, 0] = 1.0
    return records


def test_meshes_moved_and_bent_are_taken_from_the_reading_before():
    before = Casters(a_drawing_of(a_skinned_one_and_one_of_a_material()))
    assert before.places.tolist() == [0, 1] and before.told_alone.shape == (2, 3, 4)
    records = a_skinned_one_and_one_of_a_material()
    records[0, 1], records[4, 2], records[TEXELS_PER_MESH + 3, 0], records[WHAT_BENDS_THEM + 1, 2] = 2.0, 0.5, 3.0, 4.0
    now = a_drawing_of(records)

    moved, read_anew = before.moved_to(now), Casters(now)
    assert moved is not None and moved.told_alone is before.told_alone
    assert moved.rows.tolist() == read_anew.rows.tolist() != before.rows.tolist()
    assert moved.pose == read_anew.pose != before.pose
    assert moved.laid_out_as == read_anew.laid_out_as and moved.told_alone.tolist() == read_anew.told_alone.tolist()


@pytest.mark.parametrize(
    "change",
    [(10, 3, 9.0), (TEXELS_PER_MESH + 12, 0, 1.0), (A_MATERIAL, 0, 2.0), "a card", "other vertices"],
    ids=["hidden", "moved by heights", "another opacity threshold", "a card casting a shadow", "other vertices"],
)
def test_a_drawing_that_differs_otherwise_is_read_anew(change: Any):
    records, otherwise = a_skinned_one_and_one_of_a_material(), {}
    if isinstance(change, tuple):
        records[change[0], change[1]] = change[2]
    else:
        otherwise = {"a card": {"card_shadow_casters": (6, 3)}, "other vertices": {"vertices_generation": 2}}[change]
    before = Casters(a_drawing_of(a_skinned_one_and_one_of_a_material()))
    assert before.moved_to(a_drawing_of(records, **otherwise)) is None


@pytest.mark.parametrize(
    ("texel", "at", "is_in", "bent"),
    [(9, 2, True, True), (10, 1, True, True), (12, 0, False, False)],
    ids=["blend shapes", "a skin", "a height map"],
)
def test_a_mesh_its_corners_shader_bends_is_traced_and_one_a_height_map_moves_is_not(texel: int, at: int, is_in: bool, bent: bool):
    records = records_of_two_meshes()
    records[TEXELS_PER_MESH + texel, at] = 1.0
    casters = Casters(a_drawing_of(records))
    assert casters.places.tolist() == ([0, 1] if is_in else [0]) and casters.are_every_mesh == is_in
    assert casters.bent.tolist() == [False, True][: len(casters.places)]
    assert casters.posed_corner_count == (3 if bent else 0) and bool(casters.pose) == bent


def on_the_cpu(tmp_path: Path, source: str, setup: str, printed: str) -> "list[float]":
    """The numbers `printed` prints once the entry point `evaluate` of `source`, its textures of floats
    read as buffers of them, ran for one group with the globals `setup` fills."""
    slangc, compiler = shutil.which("slangc"), shutil.which("c++") or shutil.which("clang++")
    if slangc is None or compiler is None:
        pytest.skip("slangc and a C++ compiler evaluate the shader on the CPU")
    source = source.replace("Sampler2D", "StructuredBuffer<float4>")
    source = re.sub(r"data\.Load\(int3\(.*\)\);", "data[index];", source)
    (tmp_path / "on.slang").write_text(source)
    arguments = ["-entry", "evaluate", "-stage", "compute", "-target", "cpp", "-o", "on.cpp"]
    subprocess.run([slangc, "on.slang", *arguments], cwd=tmp_path, check=True, capture_output=True)
    with (tmp_path / "on.cpp").open("a") as cpp:
        cpp.write(f"""
#include <cstdio>
int main() {{
    GlobalParams_0 globals = {{}};
    ComputeVaryingInput groups = {{}};
    groups.endGroupID = uint3(1, 1, 1);
    {setup}
    evaluate(&groups, nullptr, &globals);
    {printed}
}}
""")
    subprocess.run([compiler, "-std=c++17", "-w", "-o", "on", "on.cpp"], cwd=tmp_path, check=True, capture_output=True)
    ran = subprocess.run([str(tmp_path / "on")], capture_output=True, text=True, check=True)
    return [float(number) for number in ran.stdout.split()]


def buffer_of(name: str, values: "numpy.ndarray", width: int) -> str:
    numbers = ", ".join(f"{float(value)!r}f" for value in values.reshape(-1))
    element = "float" if width == 1 else f"Vector<float, {width}>"
    return (
        f"static float {name}_held[] = {{{numbers}}}; globals.{name}_0.data = ({element}*){name}_held; "
        f"globals.{name}_0.count = {values.size // width};"
    )


@pytest.mark.parametrize(
    ("knee", "swing", "foot"),
    [(KNEE_STRAIGHT, 0.0, (0, -2, 0)), (KNEE_BENT, 0.0, (1, -1, 0)), (KNEE_STRAIGHT, 0.5, (0, -2, 1.5)), (KNEE_BENT, 1.0, (1, -1, 3))],
    ids=["straight", "bent", "swung", "bent and swung"],
)
def test_the_corners_are_written_where_the_pose_puts_them(
    tmp_path: Path, knee: "tuple[float, float]", swing: float, foot: "tuple[float, float, float]"
):
    each_frame, ctx, states, _, _ = a_scene_render(traces_rays=True)
    states.waiting.append(a_leg(tmp_path, knee, swing))
    each_frame(ctx)
    (dispatch,) = posing_kernel(ctx).dispatches
    bound = dispatch["bindings"]
    assert dispatch["group_count"] == (1, 1, 1) and struct.unpack("<I", dispatch["push_constants"]) == (3,)

    setup = [buffer_of(name, bound[name].pixels, 4) for name in ("records", "deformations")]
    setup.append(buffer_of("corners_at_rest", numpy.frombuffer(bytes(bound["corners_at_rest"].data), dtype="<f4"), 1))
    setup.append(buffer_of("corners_posed", numpy.zeros(9), 1))
    setup.append("CornersToPose_0 posing = {3}; globals.posing_0 = &posing;")
    posed = on_the_cpu(
        tmp_path, BENT_MESHES_SLANG.replace("void main(", "void evaluate("), "\n".join(setup),
        'for (float each : corners_posed_held) std::printf("%.9g ", each);',
    )
    assert sorted(numpy.reshape(posed, (3, 3)).round(5).tolist()) == sorted(map(list, [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), foot]))


def test_a_ray_that_meets_a_bent_mesh_reads_the_normal_of_its_triangle_as_posed(tmp_path: Path):
    each_corner = re.search(r"float3 posed_corner\(.*?\n\}", WHAT_RAYS_MEET_SLANG, re.S)
    normal = re.search(r"    // A bent mesh's triangles.*?n = normalize\(n\);", WHAT_RAYS_MEET_SLANG, re.S)
    assert each_corner is not None and normal is not None
    source = f"""
StructuredBuffer<float> rays_posed;
RWStructuredBuffer<float4> results;
StructuredBuffer<float4> records;
StructuredBuffer<float4> rays_placed;
float4 texel_of(StructuredBuffer<float4> held, uint index) {{ return held[index]; }}
{each_corner[0]}
[numthreads(1, 1, 1)]
void evaluate(uint3 id : SV_DispatchThreadID) {{
    for (uint of_the_bent = 0u; of_the_bent < 2u; of_the_bent++) {{
        uint placed = of_the_bent * 3u, mesh = 0u;
        float4 met = float4(1.0, 0.0, 1.0, 0.0), mesh_and_smaller = float4(0.0, 1.0, 1.0, 1.0);
        float3 own = float3(0.0, 1.0, 0.0);
    {normal[0]}
        results[of_the_bent] = float4(n, 0.0);
    }}
}}
"""
    corners = numpy.zeros((9, 3))
    # The second triangle of a mesh whose first is the second posed.
    corners[6:] = [(0, 0, 0), (0, 2, 0), (0, 0, 2)]
    placed, records = numpy.zeros((6, 4)), numpy.zeros((7, 4))
    placed[5, 0], records[4:, :3] = 2, numpy.eye(3)
    filled = {"rays_posed": (corners, 1), "records": (records, 4), "rays_placed": (placed, 4), "results": (numpy.zeros(8), 4)}
    found = on_the_cpu(
        tmp_path, source, "\n".join(buffer_of(name, *held) for name, held in filled.items()),
        'for (float each : results_held) std::printf("%.9g ", each);',
    )
    assert numpy.reshape(found, (2, 4))[:, :3].tolist() == [[0, 1, 0], [1, 0, 0]], "as told at rest, and as posed"


@pytest.mark.parametrize("found", ["bounce", "reflections"])
def test_what_rays_find_reads_the_posed_corners_and_ones_nothing_reads_without_any(tmp_path: Path, found: str):
    each_frame, ctx, states, _, _ = a_scene_render(
        bounced_light=ValueInput(found == "bounce"), reflections=ValueInput(found == "reflections"), traces_rays=True
    )
    states.waiting.append(a_leg(tmp_path))
    for _ in range(2):
        each_frame(ctx)
    met = kernel_labeled(ctx, f"scene-render-{found}-met").draws
    assert met[-1]["bindings"]["rays_posed"] is posing_kernel(ctx).dispatches[-1]["bindings"]["corners_posed"]

    states.waiting.append(SceneState(str(a_room(tmp_path))))
    each_frame(ctx)
    assert len(posing_kernel(ctx).dispatches) == 1 and not ctx.gpu_limited_access.traced_scenes[-1].may_be_built_again
    assert "storage" in met[-1]["bindings"]["rays_posed"].usage
