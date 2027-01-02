// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Meshes a pass builds again over corners a dispatch of the same list wrote,
//! and the rays a later pass of the list traces through them.

use super::rays_traced_from_a_dispatch_tests::{
    SceneTracedInline, TRACED_SURFACE_ID, a_scene_traced_inline_if_served, columns_painted,
    corners_of_a_square_and_of_a_triangle_out_of_view, lowercase_hex, placed_across,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::graphics::geometry_buffer_the_helper_holds;
use crate::core::compiler::compiler_ops::subprocess_escalate::{
    WhatAHelperPlacedNodeReaches, handle_escalate_op,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateRequest;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequestBuildMeshesAgainPass,
    EscalateRequestBuildSceneOfTriangleMeshes, EscalateRequestCreateGeometryBuffer,
    EscalateRequestDeclareFrameProgram, EscalateRequestDispatchPass,
    EscalateRequestDispatchPassBinding, EscalateRequestFrameProgramResource, EscalateRequestPass,
    EscalateRequestPlaceTheMeshesOfAScene,
};
use crate::core::performance_recording::WhatARecordingIsOf;
use crate::core::performance_recording::tests::{
    SliceOfAFile, a_recording_of_while, a_recording_while, the_show,
};

/// Writes the corners of a square over the left half of the picture, moved
/// `across`, from corner 3 of `posed` on.
const WRITE_A_SQUARE_MOVED_ACROSS_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<float> posed;
[[vk::push_constant]] cbuffer Moved { float across; };
static const float2 CORNERS[6] = {
    float2(-1, -1), float2(0, -1), float2(0, 1), float2(-1, -1), float2(0, 1), float2(-1, 1)
};
[numthreads(6, 1, 1)]
void main(uint3 corner : SV_DispatchThreadID) {
    uint first = 3 * (3 + corner.x);
    posed[first] = CORNERS[corner.x].x + across;
    posed[first + 1] = CORNERS[corner.x].y;
    posed[first + 2] = 0;
}
";

/// The place in [`MeshesBuiltAgainUnderTest::list_of`]'s resources of each.
const SCENE: u32 = 0;
const POSED: u32 = 1;
const PICTURE: u32 = 2;

struct MeshesBuiltAgainUnderTest {
    traced: SceneTracedInline,
    registry: EscalateHandleRegistry,
    writing_kernel_id: String,
    rest_id: String,
    posed_id: String,
}

fn meshes_built_again_if_served() -> Option<MeshesBuiltAgainUnderTest> {
    let Some(traced) = a_scene_traced_inline_if_served() else {
        println!("meshes built again: no ray queries here — skipping");
        return None;
    };
    let mut under_test = MeshesBuiltAgainUnderTest {
        writing_kernel_id: handle_id_of(handle_register_compute_kernel(
            &traced.sandbox,
            &EscalateHandleRegistry::default(),
            "reg-writing".to_string(),
            EscalateRequestRegisterComputeKernel {
                push_constant_size: 4,
                ..register_from_slang(WRITE_A_SQUARE_MOVED_ACROSS_SLANG, "compute")
            },
        )),
        traced,
        registry: EscalateHandleRegistry::default(),
        rest_id: String::new(),
        posed_id: String::new(),
    };
    let rest = corners_of_a_square_and_of_a_triangle_out_of_view();
    under_test.rest_id = handle_id_of(under_test.geometry_buffer(
        rest.len(),
        vec![EscalateGeometryBufferUsage::AccelerationStructureInput],
    ));
    geometry_buffer_the_helper_holds(&under_test.registry, "the test", &under_test.rest_id)
        .and_then(|corners| corners.copy_in_from_host_bytes_on_the_gpu(0, &rest))
        .expect("the corners land");
    under_test.posed_id = handle_id_of(under_test.geometry_buffer(
        9 * 12,
        vec![
            EscalateGeometryBufferUsage::Storage,
            EscalateGeometryBufferUsage::AccelerationStructureInput,
        ],
    ));
    Some(under_test)
}

fn handle_id_of(response: EscalateResponse) -> String {
    match response {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("refused: {other:?}"),
    }
}

fn hex_of_the_words(words: &[u32]) -> String {
    lowercase_hex(
        &words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<u8>>(),
    )
}

/// The columns the square covers moved `across`.
fn columns_of_the_square_at(across: f32) -> Vec<bool> {
    let from = (32.0 * across) as usize;
    (0..64)
        .map(|column| (from..from + 32).contains(&column))
        .collect()
}

impl MeshesBuiltAgainUnderTest {
    fn answer(&self, request: EscalateRequest) -> EscalateResponse {
        handle_escalate_op(
            &self.traced.sandbox,
            &self.registry,
            &WhatAHelperPlacedNodeReaches::of_a_helper_answered_in_this_process(),
            request,
        )
        .expect("a request that always produces a response")
    }

    fn geometry_buffer(
        &self,
        byte_size: usize,
        usage: Vec<EscalateGeometryBufferUsage>,
    ) -> EscalateResponse {
        self.answer(EscalateRequest::CreateGeometryBuffer(
            EscalateRequestCreateGeometryBuffer {
                byte_size: byte_size.to_string(),
                request_id: "corners".to_string(),
                usage,
            },
        ))
    }

    /// The square, mesh 0, and the triangle out of view, mesh 1, of which
    /// `built_again` may be built again.
    fn scene(&self, built_again: &[u32]) -> EscalateResponse {
        self.scene_in_the_boxes(built_again, &[])
    }

    /// As [`Self::scene`], the corners of each mesh in its box of `boxes`.
    fn scene_in_the_boxes(&self, built_again: &[u32], boxes: &[f32]) -> EscalateResponse {
        self.answer(EscalateRequest::BuildSceneOfTriangleMeshes(
            EscalateRequestBuildSceneOfTriangleMeshes {
                boxes_hex: hex_of_the_words(
                    &boxes.iter().map(|at| at.to_bits()).collect::<Vec<_>>(),
                ),
                built_again_hex: hex_of_the_words(built_again),
                label: "a scene bent".to_string(),
                meshes_hex: hex_of_the_words(&[0, 6, 6, 3]),
                placed_hex: placed_across(0.0, 0, 0xff) + &placed_across(0.0, 1, 0xff),
                position_offset: 4,
                request_id: "scene".to_string(),
                stride: 16,
                surface_id: self.rest_id.clone(),
            },
        ))
    }

    fn list_of(&self, scene_id: &str, passes: Vec<EscalateRequestPass>) -> EscalateResponse {
        self.answer(EscalateRequest::DeclareFrameProgram(
            EscalateRequestDeclareFrameProgram {
                resources: [scene_id, &self.posed_id, TRACED_SURFACE_ID]
                    .map(|id| EscalateRequestFrameProgramResource::SurfaceId(id.to_string()))
                    .to_vec(),
                passes,
                selectors: Vec::new(),
                extent: None,
                frame_number: None,
                request_id: "bent and traced".to_string(),
                program: None,
            },
        ))
    }

    /// Write the square moved `across`, build it again from what was written
    /// and trace the picture, all in one list.
    fn write_build_and_trace(&self, scene_id: &str, across: f32) {
        let answer = self.list_of(
            scene_id,
            vec![
                dispatch_of(
                    &self.writing_kernel_id,
                    &[("posed", EscalateComputeBindingKind::StorageBuffer, POSED)],
                    [1, 1],
                    lowercase_hex(&across.to_le_bytes()),
                ),
                build_of(&[0, 3], POSED),
                self.trace(),
            ],
        );
        assert!(matches!(answer, EscalateResponse::Ok(_)), "got: {answer:?}");
    }

    fn trace(&self) -> EscalateRequestPass {
        dispatch_of(
            &self.traced.kernel_id,
            &[
                (
                    "scene_geometry",
                    EscalateComputeBindingKind::AccelerationStructure,
                    SCENE,
                ),
                (
                    "traced_image",
                    EscalateComputeBindingKind::StorageImage,
                    PICTURE,
                ),
            ],
            [8, 8],
            String::new(),
        )
    }

    /// Place the square `across`, the triangle staying where it was placed.
    fn place(&self, scene_id: &str, across: f32) {
        let answer = self.answer(EscalateRequest::PlaceTheMeshesOfAScene(
            EscalateRequestPlaceTheMeshesOfAScene {
                acceleration_structure_id: scene_id.to_string(),
                placed_hex: placed_across(across, 0, 0xff),
                replaced_runs_hex: Some(hex_of_the_words(&[0, 1])),
                request_id: "place".to_string(),
            },
        ));
        assert!(matches!(answer, EscalateResponse::Ok(_)), "got: {answer:?}");
    }
}

fn dispatch_of(
    kernel_id: &str,
    bindings: &[(&str, EscalateComputeBindingKind, u32)],
    [group_count_x, group_count_y]: [u32; 2],
    push_constants_hex: String,
) -> EscalateRequestPass {
    EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
        name: None,
        kernel_id: kernel_id.to_string(),
        bindings: bindings
            .iter()
            .map(
                |&(name, kind, resource)| EscalateRequestDispatchPassBinding {
                    kind,
                    name: name.to_string(),
                    resource,
                },
            )
            .collect(),
        group_count_x,
        group_count_y,
        group_count_z: 1,
        push_constants_hex,
        enable_bit: None,
        slots: Default::default(),
    })
}

/// The build of the meshes `meshes` names, each with its first corner, over
/// the 12-byte corners of `corners`.
fn build_of(meshes: &[u32], corners: u32) -> EscalateRequestPass {
    EscalateRequestPass::BuildMeshesAgain(EscalateRequestBuildMeshesAgainPass {
        name: None,
        scene: SCENE,
        corners,
        stride: 12,
        position_offset: 0,
        meshes_hex: hex_of_the_words(meshes),
        enable_bit: None,
    })
}

/// Each list finds the square where that same list wrote it: built from
/// nothing, refitted, and built from nothing again once refitted often enough.
#[test]
fn rays_meet_a_mesh_where_the_same_list_wrote_its_corners() {
    let Some(under_test) = meshes_built_again_if_served() else {
        return;
    };
    let scene_id = handle_id_of(under_test.scene(&[0]));
    for list in 0..520u16 {
        let across = f32::from(list % 5) * 0.25;
        under_test.write_build_and_trace(&scene_id, across);
        assert_eq!(
            columns_painted(&under_test.traced),
            columns_of_the_square_at(across),
            "list {list}"
        );
    }
    // Its next placing moves the mesh as it was built last, and the build after
    // it keeps that placing.
    under_test.write_build_and_trace(&scene_id, 0.25);
    under_test.place(&scene_id, 0.5);
    let traced = under_test.list_of(&scene_id, vec![under_test.trace()]);
    assert!(matches!(traced, EscalateResponse::Ok(_)), "got: {traced:?}");
    assert_eq!(
        columns_painted(&under_test.traced),
        columns_of_the_square_at(0.75)
    );
    under_test.write_build_and_trace(&scene_id, 0.5);
    assert_eq!(
        columns_painted(&under_test.traced),
        columns_of_the_square_at(1.0)
    );
}

/// Fail-without-fix: count a mesh refitted as one built from nothing, or count only what a pass
/// list builds, and what tracing costs a frame before its first ray can't be told apart.
#[test]
fn a_recording_says_what_was_built_refitted_and_placed_for_rays() {
    let Some(under_test) = meshes_built_again_if_served() else {
        return;
    };
    let device = &under_test.traced.sandbox.host_inner().device().inner;
    if !device.times_submissions_for_a_recording() {
        println!("Skipping - this card does not tell when a submission ran");
        return;
    }
    let (mut slices, lost) = a_recording_while(|_| {
        let scene_id = handle_id_of(under_test.scene(&[0]));
        under_test.write_build_and_trace(&scene_id, 0.25);
        under_test.write_build_and_trace(&scene_id, 0.5);
        under_test.place(&scene_id, 0.5);
        device.wait_idle().expect("the card finishes");
    });
    assert_eq!(lost, 0, "{slices:?}");
    slices.sort_by_key(|slice| slice.began_at_ns);
    let for_rays: Vec<_> = slices
        .iter()
        .map(|slice| {
            [
                "triangles_built_for_rays",
                "triangles_refitted_for_rays",
                "instances_placed_for_rays",
            ]
            .map(|count| slice.fact(count).map(|of| of.parse::<u64>().unwrap()))
        })
        .filter(|counts| counts.iter().any(Option::is_some))
        .collect();
    assert_eq!(
        for_rays,
        [
            [Some(3), None, Some(2)],
            [Some(2), None, Some(2)],
            [None, Some(2), Some(2)],
            [None, None, Some(2)],
        ],
        "{slices:?}"
    );
}

/// The box of the square and of the triangle out of view, each made one deep.
const BOXES: [f32; 12] = [
    -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, 9.0, 9.0, 0.0, 10.0, 10.0, 1.0,
];

/// What a recording that counts says of the structure each pass traced rays through: its triangles,
/// how many meshes are placed, and how many of their boxes a thousand points and rays meet.
fn structures_said(passes: &[SliceOfAFile]) -> Vec<[Option<u64>; 4]> {
    passes
        .iter()
        .filter(|pass| pass.fact("rays_traced").is_some())
        .map(|pass| {
            assert!(
                pass.fact("structure_bytes")
                    .is_some_and(|bytes| bytes != "0")
            );
            [
                "structure_triangles",
                "structure_placings",
                "structure_boxes_around_1000_points",
                "structure_boxes_met_by_1000_rays",
            ]
            .map(|count| pass.fact(count).map(|of| of.parse().unwrap()))
        })
        .collect()
}

/// Fail-without-fix: keep the overlap of an earlier placing, count a mesh no ray may hit, or say an
/// overlap of boxes nobody gave, and one of these is wrong.
#[test]
fn a_recording_that_counts_says_what_each_pass_traced_its_rays_through() {
    let Some(under_test) = meshes_built_again_if_served() else {
        return;
    };
    let device = &under_test.traced.sandbox.host_inner().device().inner;
    if !device.times_submissions_for_a_recording() || !device.counts_the_work_of_passes() {
        println!("Skipping - this card does not count, or does not tell when a pass ran");
        return;
    }
    let in_boxes = handle_id_of(under_test.scene_in_the_boxes(&[0], &BOXES));
    let boxes_not_said = handle_id_of(under_test.scene(&[0]));
    let traced = |counts_graphics_work| {
        let what = WhatARecordingIsOf {
            counts_graphics_work,
            ..the_show("show")
        };
        let (mut slices, lost) = a_recording_of_while(what, |_| {
            let trace = |scene_id| {
                let traced = under_test.list_of(scene_id, vec![under_test.trace()]);
                assert!(matches!(traced, EscalateResponse::Ok(_)), "got: {traced:?}");
                device.wait_idle().expect("the card finishes");
            };
            trace(&in_boxes);
            // The square's box then lies where the triangle's does, its lower half below it.
            under_test.place(&in_boxes, 10.0);
            trace(&in_boxes);
            trace(&boxes_not_said);
        });
        assert_eq!(lost, 0, "{slices:?}");
        slices.sort_by_key(|slice| slice.began_at_ns);
        structures_said(&slices)
    };
    // Around both: 11 by 11 by 1, holding 2 and 1 of its 121, and 10 and 6 of its surface's 286;
    // then 1 by 11 by 1, holding 3 of its 11, and 16 of its surface's 46.
    let expected = [
        [Some(3), Some(2), Some(25), Some(56)],
        [Some(3), Some(2), Some(273), Some(348)],
        [Some(3), Some(2), None, None],
    ];
    assert_eq!(traced(true), expected);
    assert!(traced(false).is_empty());
}

#[test]
fn boxes_that_are_not_one_for_each_mesh_are_refused() {
    let Some(under_test) = meshes_built_again_if_served() else {
        return;
    };
    let refusal = refusal_message(under_test.scene_in_the_boxes(&[], &BOXES[..6]));
    assert!(refusal.contains("2 mesh(es)"), "got: {refusal}");
}

#[test]
fn a_build_of_meshes_a_scene_cannot_build_again_is_refused_by_name() {
    let Some(under_test) = meshes_built_again_if_served() else {
        return;
    };
    let one_may_be = handle_id_of(under_test.scene(&[0]));
    let none_may_be = handle_id_of(under_test.scene(&[]));
    for (scene_id, build, because) in [
        (&one_may_be, build_of(&[1, 0], POSED), "mesh 1 is none"),
        (&one_may_be, build_of(&[2, 0], POSED), "mesh 2 is none"),
        (&one_may_be, build_of(&[0, 0, 0, 3], POSED), "twice"),
        (&one_may_be, build_of(&[0, 4], POSED), "corners 4..10"),
        (&one_may_be, build_of(&[], POSED), "no mesh is named"),
        (
            &one_may_be,
            build_of(&[0], POSED),
            "a mesh built again is 2",
        ),
        (
            &one_may_be,
            build_of(&[0, 0], PICTURE),
            "not a geometry buffer",
        ),
        (
            &none_may_be,
            build_of(&[0, 0], POSED),
            "no mesh that may be built again",
        ),
        (
            &under_test.posed_id,
            build_of(&[0, 0], POSED),
            "names no acceleration structure",
        ),
    ] {
        let refusal = refusal_message(under_test.list_of(scene_id, vec![build]));
        assert!(refusal.contains(because), "got: {refusal}");
    }
    let refusal = refusal_message(under_test.scene(&[2]));
    assert!(refusal.contains("names mesh 2"), "got: {refusal}");
}

#[test]
fn a_geometry_buffer_is_written_by_a_kernel_only_where_it_was_made_for_it() {
    let Some(under_test) = meshes_built_again_if_served() else {
        return;
    };
    for (usage, because) in [
        (
            vec![EscalateGeometryBufferUsage::Storage],
            "`storage` alone",
        ),
        (
            vec![
                EscalateGeometryBufferUsage::Index,
                EscalateGeometryBufferUsage::Storage,
            ],
            "`index` and `storage`",
        ),
    ] {
        let refusal = refusal_message(under_test.geometry_buffer(64, usage));
        assert!(refusal.contains(because), "got: {refusal}");
    }
    // Resource `POSED` names the corners at rest, made for a scene's build alone.
    let under_test = MeshesBuiltAgainUnderTest {
        posed_id: under_test.rest_id.clone(),
        ..under_test
    };
    let scene_id = handle_id_of(under_test.scene(&[0]));
    let written = under_test.list_of(
        &scene_id,
        vec![dispatch_of(
            &under_test.writing_kernel_id,
            &[("posed", EscalateComputeBindingKind::StorageBuffer, POSED)],
            [1, 1],
            lowercase_hex(&0.0f32.to_le_bytes()),
        )],
    );
    let refusal = refusal_message(written);
    assert!(refusal.contains("without `storage`"), "got: {refusal}");
}
