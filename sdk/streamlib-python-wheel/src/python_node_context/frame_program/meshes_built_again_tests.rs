// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A scene's meshes built again in a program: the corners a dispatch writes
//! into a geometry buffer, and the pass building the meshes over them.

use std::sync::Arc;

use pyo3::prelude::*;
use streamlib::sdk::iceoryx2::FrameProgramTickOutcome;

use super::super::kernels::{PythonComputeKernel, ReflectedKernelBinding};
use super::tests::{StandInEngine, run_against_a_stand_in_parent_preparing};

/// Run `source` with `bend`, a kernel writing the storage buffer `posed`, and
/// `made(id, call)`, what `call` returns when the parent answers it with `id`.
fn run_with_a_scene(source: &str) {
    let engine = StandInEngine::answering_each(FrameProgramTickOutcome::Submitted);
    run_against_a_stand_in_parent_preparing(
        &engine,
        &format!(
            r#"
def made(id, call):
    replies.append({{"result": "ok", "request_id": "", "handle_id": id}})
    return call()

usages = ["storage", "acceleration_structure_input"]
posed = made("posed", lambda: gpu.create_geometry_buffer(None, usages, 72))
rest = made("rest", lambda: gpu.create_geometry_buffer(None, usages[1:], 144))
street = made("street", lambda: gpu.build_scene_of_triangle_meshes(
    rest, 16, [(0, 3), (3, 6)], bytes(56), built_again=[1]
))
{source}"#
        ),
        |exchange_client, globals| {
            let bend = PythonComputeKernel::registered(
                "kernel-bend".to_string(),
                0,
                vec![
                    ReflectedKernelBinding {
                        name: "posed".to_string(),
                        kind: "storage_buffer".to_string(),
                    },
                    ReflectedKernelBinding {
                        name: "picture".to_string(),
                        kind: "storage_image".to_string(),
                    },
                ],
                Arc::clone(exchange_client),
            );
            globals
                .set_item("bend", Bound::new(globals.py(), bend).unwrap())
                .unwrap();
        },
    );
}

#[test]
fn a_program_writes_corners_and_builds_a_scenes_meshes_over_them() {
    run_with_a_scene(
        r#"
assert sent[-1]["built_again_hex"] == "01000000", sent[-1]
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare() as declaration:
    declaration.dispatch(bend, {"posed": posed, "picture": "target"}, (1, 1, 1), enabled_by="posing")
    declaration.build_meshes_again(street, posed, [(1, 0)], stride=16, position_offset=4, name="bent", enabled_by="posing")
op = sent[-1]
assert [resource["surface_id"] for resource in op["resources"]] == ["posed", "target", "street"], op
dispatch, build = op["passes"]
assert dispatch["bindings"][0] == {"kind": "storage_buffer", "name": "posed", "resource": 0}, dispatch
assert build == {
    "kind": "build_meshes_again",
    "name": "bent",
    "scene": 2,
    "corners": 0,
    "stride": 16,
    "position_offset": 4,
    "meshes_hex": "0100000000000000",
    "enable_bit": 0,
}, build
"#,
    );
}

#[test]
fn a_build_and_a_binding_the_engine_would_refuse_are_refused_at_their_line() {
    run_with_a_scene(
        r#"
vertices = made("vertices", lambda: gpu.create_geometry_buffer(None, ["vertex"], 72))
sent_before = len(sent)
replies.append(retained(epoch=1, arena_bytes=0, slots=[]))
with program.declare() as declaration:
    for refused, because in [
        (lambda: declaration.build_meshes_again(street, vertices, [(1, 0)]), "acceleration_structure_input"),
        (lambda: declaration.build_meshes_again(street, posed, []), "`meshes` is empty"),
        (lambda: declaration.dispatch(bend, {"posed": rest, "picture": "target"}, (1, 1, 1)), "storage"),
        (lambda: declaration.dispatch(bend, {"posed": posed, "picture": posed}, (1, 1, 1)), "storage_image"),
    ]:
        refusal = raised(refused)
        assert because in str(refusal), repr(refusal)
    declaration.copy("source", "target")
assert [one_pass["kind"] for one_pass in sent[-1]["passes"]] == ["copy"], sent[-1]
assert len(sent) == sent_before + 1, sent[sent_before:]
"#,
    );
}

#[test]
fn the_meshes_a_vertex_buffer_holds_are_named_to_the_parent_one_for_each_first_vertex() {
    run_with_a_scene(
        r#"
vertices = made("vertices", lambda: gpu.create_geometry_buffer(None, ["vertex"], 72))
made("vertices", lambda: vertices.name_the_meshes([0, 3], ["/World/Road", "/World/Sign"]))
assert sent[-1] == {
    "op": "name_the_meshes_of_a_vertex_buffer",
    "surface_id": "vertices",
    "first_vertices": [0, 3],
    "names": ["/World/Road", "/World/Sign"],
}, sent[-1]
sent_before = len(sent)
refusal = raised(lambda: vertices.name_the_meshes([0, 3], ["/World/Road"]))
assert "2 first vertices were given 1 names" in str(refusal), repr(refusal)
assert len(sent) == sent_before, sent[sent_before:]
"#,
    );
}
