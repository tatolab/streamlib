# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Writes the studio set's triangles and rect lights, in the world, to the file named second, from
the stage named first. For a Python that has `pxr`, as Blender's does."""

import sys

import numpy
from pxr import Gf, Usd, UsdGeom

stage = Usd.Stage.Open(sys.argv[1])
cache = UsdGeom.XformCache()
points, corners, panels, held = [], [], [], 0
for prim in Usd.PrimRange(stage.GetPseudoRoot(), Usd.TraverseInstanceProxies()):
    world = numpy.array(cache.GetLocalToWorldTransform(prim))
    if prim.IsA(UsdGeom.Mesh):
        mesh = UsdGeom.Mesh(prim)
        at = numpy.array(mesh.GetPointsAttr().Get(), dtype=float)
        counts = numpy.array(mesh.GetFaceVertexCountsAttr().Get())
        indices = numpy.array(mesh.GetFaceVertexIndicesAttr().Get())
        starts = numpy.cumsum(counts) - counts
        for fan in range(1, counts.max() - 1):
            first = starts[counts > fan + 1]
            corners.append(numpy.stack([indices[first], indices[first + fan], indices[first + fan + 1]], 1) + held)
        points.append(at @ world[:3, :3] + world[3, :3])
        held += len(at)
    elif prim.GetTypeName() == "RectLight":
        turned = lambda *axis: numpy.array(cache.GetLocalToWorldTransform(prim).TransformDir(Gf.Vec3d(*axis)))
        width, height = (prim.GetAttribute(f"inputs:{side}").Get() for side in ("width", "height"))
        panels.append([world[3, :3], turned(width / 2, 0, 0), turned(0, height / 2, 0), turned(0, 0, -1)])
numpy.savez(
    sys.argv[2],
    points=numpy.concatenate(points).astype("f4"),
    corners=numpy.concatenate(corners).astype("u4"),
    panels=numpy.array(panels, "f4"),
)
print(sum(map(len, corners)), "triangles,", len(panels), "panels")
