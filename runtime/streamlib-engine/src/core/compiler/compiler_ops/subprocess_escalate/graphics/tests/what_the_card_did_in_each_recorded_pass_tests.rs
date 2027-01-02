// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the graphics card did in each pass of a tick, in a recording that counts it.

use super::a_pixel_buffer_written_once_the_gpu_read_it_tests::{
    APictureFilledFromAPixelBuffer, SIDE as PIXEL_BUFFER_SIDE,
};
use super::a_retained_program_s_batches_tests::read_until_no_list_runs;
use super::a_retained_program_s_imported_storage_buffer_tests::{
    DOUBLE_THE_POINTS_SLANG, ELEMENTS, a_dispatch, a_doubled_tensor,
};
use super::geometry_buffer_draw_tests::{
    bytes_of_the_corners, expect_ok, index_bytes, register_position_attribute_kernel,
};
use super::retained_frame_program_under_test::{
    GREEN, HelperDeclaringPrograms, a_compute_kernel, a_copy, a_delta_of, a_draw, a_draw_pass,
    a_fixed_square, a_program, a_registered_texture, a_surface, recordings_and_the_helper_of,
};
use super::{answered, create_geometry_buffer_or_panic, every_pixel_of, refusal_message};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::EscalateResponse;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateGeometryBufferUsage, EscalateRequest, EscalateRequestDrawPassDrawKind,
    EscalateRequestDrawPassIndexBuffer, EscalateRequestDrawPassIndexType,
    EscalateRequestDrawPassVertexBuffer, EscalateRequestNameTheMeshesOfAVertexBuffer,
    EscalateRequestTargetLoadOp,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::EscalateResponseFrameProgramRetained;
use crate::core::performance_recording::tests::{SliceOfAFile, slices_of_the_file_at, the_show};
use crate::core::performance_recording::{PerformanceRecordingsOfThisRuntime, WhatARecordingIsOf};
use crate::vulkan::rhi::naming_whose_work_this_thread_submits;

pub(super) const NODE: &str = "counted_pass_node";
const SIDE: u32 = 64;
const INSTANCES: u32 = 3;
/// What the draw says it draws.
const WHAT_IS_DRAWN: [&str; 2] = ["Chrome", "Panel, \"left\""];

/// The names of every count, as the file states them.
const COUNTS: [&str; 12] = [
    "draws",
    "instances",
    "picture_width",
    "picture_height",
    "vertices",
    "vertex_shader_runs",
    "triangles",
    "triangles_after_clipping",
    "pixel_shader_runs",
    "dispatches",
    "workgroups",
    "compute_shader_runs",
];

/// Many draws, more than a recorder first has room to count, each of its own number of instances
/// and by turns into two pictures, so the graph may draw them in another order than the list's.
const MANY_DRAWS: u32 = 70;

/// The passes a recording holds of a tick that draws one triangle over the whole of a picture
/// [`INSTANCES`] times, copies the picture and doubles [`ELEMENTS`] numbers, recorded with
/// `counts_graphics_work`; `None` on a card that does not count, or does not tell when a pass ran.
fn passes_recorded(counts_graphics_work: bool) -> Option<Vec<SliceOfAFile>> {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (recordings, helper, _project_clock) = recordings_and_the_helper_of(NODE, directory.path());
    if !counts_and_tells_when(&helper) {
        return None;
    }
    let _drawn = a_registered_texture(&helper.sandbox, "counted-drawn", SIDE);
    let _copied = a_registered_texture(&helper.sandbox, "counted-copied", SIDE);
    let _points = a_doubled_tensor(&helper, "counted-points");
    let _doubled = a_doubled_tensor(&helper, "counted-doubled");
    let mut draw = a_draw(&helper.paint, 0, None, Some(GREEN), a_fixed_square(SIDE));
    draw.draw.instance_count = INSTANCES;
    draw.draws = WHAT_IS_DRAWN.map(str::to_owned).to_vec();
    let double = a_compute_kernel(&helper, DOUBLE_THE_POINTS_SLANG);
    let kept = helper.declare_ok(a_program(
        "counted passes",
        [
            "counted-drawn",
            "counted-copied",
            "counted-points",
            "counted-doubled",
        ]
        .map(a_surface)
        .to_vec(),
        vec![
            a_draw_pass(draw),
            a_copy(0, 1, None),
            a_dispatch(&double, &[("source_points", 2), ("doubled_points", 3)]),
        ],
        Vec::new(),
    ));
    Some(passes_of_a_recorded_tick(
        &recordings,
        &helper,
        (&kept, 1),
        counts_graphics_work,
    ))
}

/// Whether the card of `helper` counts what a pass does and tells when it ran.
pub(super) fn counts_and_tells_when(helper: &HelperDeclaringPrograms) -> bool {
    let it_does = helper
        .sandbox
        .host_inner()
        .device()
        .inner
        .counts_the_work_of_passes()
        && super::the_card_tells_when_a_pass_ran(&helper.sandbox);
    if !it_does {
        println!("Skipping - this card does not count, or does not tell when a pass ran");
    }
    it_does
}

/// The passes on the card in a recording, with `counts_graphics_work`, of the tick `tick` of `kept`.
fn passes_of_a_recorded_tick(
    recordings: &PerformanceRecordingsOfThisRuntime,
    helper: &HelperDeclaringPrograms,
    (kept, tick): (&EscalateResponseFrameProgramRetained, u64),
    counts_graphics_work: bool,
) -> Vec<SliceOfAFile> {
    let started = recordings
        .start_a_recording_of_the_project(
            WhatARecordingIsOf {
                counts_graphics_work,
                ..the_show("show")
            },
            None,
            None,
            |_| None,
        )
        .expect("a recording starts");
    naming_whose_work_this_thread_submits(
        helper.sandbox.host_inner().recorder_of_its_project(),
        || vec![(NODE.to_owned(), Some(tick as i64))],
        || helper.tick_ran(&a_delta_of(kept, tick)),
    );
    read_until_no_list_runs(helper);
    let saved = recordings
        .stop_the_recording(&started.recording_id)
        .expect("the recording is saved");
    let mut slices = slices_of_the_file_at(&saved.path);
    assert_eq!(
        slices.last().unwrap().fact("counts_graphics_work"),
        Some(if counts_graphics_work { "1" } else { "0" })
    );
    slices.retain(|slice| slice.track_name.starts_with("graphics card"));
    slices
}

/// Each count of the pass, by its name.
fn counts_of(pass: &SliceOfAFile) -> Vec<(&'static str, u64)> {
    COUNTS
        .into_iter()
        .filter_map(|name| Some((name, pass.fact(name)?.parse().unwrap())))
        .collect()
}

#[test]
fn a_pass_says_what_it_was_given_and_what_the_card_counted_in_it() {
    let Some(passes) = passes_recorded(true) else {
        return;
    };
    let (drawn, computed) = match &passes[..] {
        [drawn, copied, computed] => {
            assert_eq!(counts_of(copied), [], "the card counts nothing in a copy");
            (drawn, computed)
        }
        // A copy finished within one step of the card's clock is one pass with the draw before it.
        [drawn_and_copied, computed] => (drawn_and_copied, computed),
        _ => panic!("a draw, a copy and a dispatch: {passes:?}"),
    };
    let [drawn, computed] = [drawn, computed].map(counts_of);
    let instances = u64::from(INSTANCES);
    assert_eq!(
        drawn[..5],
        [
            ("draws", 1),
            ("instances", instances),
            ("picture_width", SIDE.into()),
            ("picture_height", SIDE.into()),
            ("vertices", 3 * instances),
        ]
    );
    // The shader reads no instance, so an NVIDIA card runs it once for each of the three corners,
    // for every instance at once. Others run it for each instance, and may for one more than once.
    assert_eq!(drawn[5].0, "vertex_shader_runs");
    assert!(
        (3..=6 * instances).contains(&drawn[5].1),
        "{drawn:?}"
    );
    assert_eq!(drawn[6], ("triangles", instances));
    // A card may cut a triangle across the picture's edge into more than one, or leave it whole.
    assert_eq!(drawn[7].0, "triangles_after_clipping");
    assert!(
        (instances..=instances * 5).contains(&drawn[7].1),
        "{drawn:?}"
    );
    // It may run the shader a little past the triangle's edge.
    let pixels = u64::from(SIDE * SIDE) * instances;
    assert_eq!(drawn[8].0, "pixel_shader_runs");
    assert!((pixels..=pixels * 5 / 4).contains(&drawn[8].1), "{drawn:?}");
    assert_eq!(drawn.len(), 9);
    assert_eq!(
        computed[..],
        [
            ("dispatches", 1),
            ("workgroups", 1),
            ("compute_shader_runs", ELEMENTS as u64)
        ]
    );
}

#[test]
fn a_recording_not_asked_to_count_holds_no_count() {
    let Some(passes) = passes_recorded(false) else {
        return;
    };
    assert_eq!(
        passes[0].fact("what_it_draws"),
        Some(r#"["Chrome","Panel, \"left\""]"#),
        "whether it counts or not"
    );
    assert_eq!(passes.last().unwrap().fact("what_it_draws"), None);
    assert!(
        passes.iter().all(|pass| counts_of(pass).is_empty()),
        "{passes:?}"
    );
}

/// Fail-without-fix: name the counts in the list's order and not in the order recorded, keep the
/// room the first recording made, or keep counting in a recording that did not ask, and one of the
/// three recordings here is wrong.
#[test]
fn each_of_many_draws_keeps_its_own_counts_in_the_recordings_that_ask() {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (recordings, helper, _project_clock) = recordings_and_the_helper_of(NODE, directory.path());
    if !counts_and_tells_when(&helper) {
        return;
    }
    let _drawn = ["many-one", "many-other"]
        .map(|surface| a_registered_texture(&helper.sandbox, surface, SIDE));
    let instances_of = |draw: u32| draw % 7 + 1;
    let a_program_of = |name: &str, draws: u32| {
        let paint = helper.a_paint_kernel_whose_ring_holds(draws);
        let passes = (0..draws)
            .map(|draw| {
                let mut pass = a_draw(&paint, draw % 2, None, Some(GREEN), a_fixed_square(SIDE));
                pass.name = Some(format!("draw {draw}"));
                pass.draw.instance_count = instances_of(draw);
                pass.color_targets[0].load = EscalateRequestTargetLoadOp::Load;
                a_draw_pass(pass)
            })
            .collect();
        let surfaces = ["many-one", "many-other"].map(a_surface).to_vec();
        helper.declare_ok(a_program(name, surfaces, passes, Vec::new()))
    };
    let few = a_program_of("few draws", 4);
    let many = a_program_of("many draws", MANY_DRAWS);
    for (tick, (kept, draws, counts_graphics_work)) in (1..).zip([
        (&few, 4, true),
        (&many, MANY_DRAWS, false),
        (&many, MANY_DRAWS, true),
    ]) {
        let passes =
            passes_of_a_recorded_tick(&recordings, &helper, (kept, tick), counts_graphics_work);
        let mut drawn = Vec::new();
        for pass in passes.iter().filter(|pass| pass.name.starts_with("draw ")) {
            // Draws a card finished within one step of its clock are one pass, of all their names.
            let of_the_pass: Vec<u32> = pass
                .name
                .split(", ")
                .map(|name| name["draw ".len()..].parse().unwrap())
                .collect();
            let triangles = pass
                .fact("triangles")
                .map(|count| count.parse::<u32>().unwrap());
            let expected = of_the_pass.iter().map(|draw| instances_of(*draw)).sum();
            assert_eq!(
                triangles,
                counts_graphics_work.then_some(expected),
                "{pass:?}"
            );
            drawn.extend(of_the_pass);
        }
        drawn.sort_unstable();
        assert!(drawn.into_iter().eq(0..draws));
    }
}

/// Fail-without-fix: a pass list that writes a mark for each pass is timed by those, and what its
/// copies upload is said by none.
#[test]
fn a_copy_out_of_a_pixel_buffer_says_what_it_uploads_in_a_recording_that_does_not_count() {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (recordings, helper, _project_clock) = recordings_and_the_helper_of(NODE, directory.path());
    if !super::the_card_tells_when_a_pass_ran(&helper.sandbox) {
        println!("Skipping - this card does not tell when a pass ran");
        return;
    }
    let filled = APictureFilledFromAPixelBuffer::registered(&helper.sandbox, "uploaded");
    let _copied = a_registered_texture(&helper.sandbox, "copied-on-the-card", PIXEL_BUFFER_SIDE);
    let kept = helper.declare_ok(a_program(
        "an upload",
        [
            &filled.pixel_buffer_surface_id,
            "uploaded",
            "copied-on-the-card",
        ]
        .map(a_surface)
        .to_vec(),
        vec![a_copy(0, 1, None), a_copy(1, 2, None)],
        Vec::new(),
    ));
    let passes = passes_of_a_recorded_tick(&recordings, &helper, (&kept, 1), false);
    let uploaded: Vec<_> = passes
        .iter()
        .map(|pass| pass.fact("bytes_uploaded").map(str::to_owned))
        .collect();
    let bytes = (PIXEL_BUFFER_SIDE * PIXEL_BUFFER_SIDE * 4).to_string();
    assert_eq!(uploaded, [Some(bytes), None], "{passes:?}");
}

/// Two quads, the first over the left half of the picture and the second outside of it, as the
/// draws of [`what_each_mesh_was_drawn_with`] read them: the first, the second, the first again.
const CORNERS_OF_TWO_QUADS: [[f32; 2]; 8] = [
    [-1.0, -1.0],
    [0.0, -1.0],
    [0.0, 1.0],
    [-1.0, 1.0],
    [2.0, -1.0],
    [3.0, -1.0],
    [3.0, 1.0],
    [2.0, 1.0],
];
const INDICES_OF_THE_DRAW: [u16; 18] = [0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7, 0, 1, 2, 0, 2, 3];

/// The mesh, and how often it was counted, drawn as triangles and ran the pixel shader.
type CountsOfAMesh = (Option<String>, u64, u64, u64);

/// What each mesh was drawn with in `ticks` ticks of a list drawing `instances` of two quads, the vertex buffer's
/// meshes named `names`, in a recording that counts each, and every pixel drawn. `None` where the
/// card does not count.
fn what_each_mesh_was_drawn_with(
    names: &[&str],
    instances: u32,
    ticks: u64,
) -> Option<(Vec<CountsOfAMesh>, Vec<u8>)> {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (recordings, helper, _project_clock) = recordings_and_the_helper_of(NODE, directory.path());
    if !counts_and_tells_when(&helper) {
        return None;
    }
    let (sandbox, registry) = (&helper.sandbox, &helper.registry);
    let picture = a_registered_texture(sandbox, "meshes-drawn", SIDE);
    let kernel = register_position_attribute_kernel(sandbox, registry);
    let vertices = create_geometry_buffer_or_panic(
        sandbox,
        registry,
        &bytes_of_the_corners(&CORNERS_OF_TWO_QUADS),
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let indices = create_geometry_buffer_or_panic(
        sandbox,
        registry,
        &index_bytes(&INDICES_OF_THE_DRAW),
        vec![EscalateGeometryBufferUsage::Index],
    );
    expect_ok(
        name_the_meshes(&helper, &vertices, (0..).step_by(4), names),
        "naming the meshes",
    );
    let mut draw = a_draw(&kernel, 0, None, None, a_fixed_square(SIDE));
    draw.name = Some("quads".to_owned());
    draw.vertex_buffers = vec![EscalateRequestDrawPassVertexBuffer {
        binding: 0,
        offset: "0".to_owned(),
        resource: 1,
    }];
    draw.index_buffer = Some(EscalateRequestDrawPassIndexBuffer {
        index_type: EscalateRequestDrawPassIndexType::Uint16,
        offset: "0".to_owned(),
        resource: 2,
    });
    draw.draw.kind = EscalateRequestDrawPassDrawKind::DrawIndexed;
    draw.draw.vertex_count = 0;
    draw.draw.index_count = INDICES_OF_THE_DRAW.len() as u32;
    draw.draw.instance_count = instances;
    let kept = helper.declare_ok(a_program(
        "two quads",
        ["meshes-drawn", &vertices, &indices]
            .map(a_surface)
            .to_vec(),
        vec![a_draw_pass(draw)],
        Vec::new(),
    ));
    let recording_id = a_recording_of_ticks(
        &recordings,
        &helper,
        &kept,
        1..=ticks,
        WhatARecordingIsOf {
            counts_graphics_work: true,
            counts_each_mesh: true,
            ..the_show("show")
        },
    );
    let answered = recordings
        .saved()
        .unwrap()
        .totals_of_meshes(&recording_id, None, Some("quads"), None)
        .expect("the recording counted each mesh");
    let counts = answered.meshes.into_iter().map(|total| {
        assert_eq!(total.instances, u64::from(instances));
        (
            total.mesh,
            total.counted_in_passes,
            total.triangles,
            total.pixel_shader_runs,
        )
    });
    Some((
        counts.collect(),
        every_pixel_of(sandbox, picture.texture(), SIDE),
    ))
}

/// The id of a recording, `what_it_is_of`, of `ticks` of `kept`, which the card ran.
pub(super) fn a_recording_of_ticks(
    recordings: &PerformanceRecordingsOfThisRuntime,
    helper: &HelperDeclaringPrograms,
    kept: &EscalateResponseFrameProgramRetained,
    ticks: std::ops::RangeInclusive<u64>,
    what_it_is_of: WhatARecordingIsOf,
) -> String {
    let started = recordings
        .start_a_recording_of_the_project(what_it_is_of, None, None, |_| None)
        .expect("a recording starts");
    for tick in ticks {
        naming_whose_work_this_thread_submits(
            helper.sandbox.host_inner().recorder_of_its_project(),
            || vec![(NODE.to_owned(), Some(tick as i64))],
            || helper.tick_ran(&a_delta_of(kept, tick)),
        );
    }
    read_until_no_list_runs(helper);
    recordings
        .stop_the_recording(&started.recording_id)
        .expect("the recording is saved");
    started.recording_id
}

fn name_the_meshes(
    helper: &HelperDeclaringPrograms,
    vertex_buffer: &str,
    first_vertices: impl Iterator<Item = u32>,
    names: &[&str],
) -> EscalateResponse {
    answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::NameTheMeshesOfAVertexBuffer(
            EscalateRequestNameTheMeshesOfAVertexBuffer {
                request_id: "name-the-meshes".to_owned(),
                first_vertices: first_vertices.take(names.len()).collect(),
                names: names.iter().map(|name| (*name).to_owned()).collect(),
                surface_id: vertex_buffer.to_owned(),
            },
        ),
    )
}

/// Fail-without-fix: count the pass as one, give a mesh the triangles of the next, or end a query
/// around the wrong part, and the quad outside the picture has pixels, or the one in it has not.
#[test]
fn each_mesh_of_a_draw_is_counted_by_itself_and_drawn_as_before() {
    let Some((named, drawn_apart)) = what_each_mesh_was_drawn_with(&["Left", "Outside"], 1, 2)
    else {
        return;
    };
    let [outside, left] = &named[..] else {
        panic!("two meshes: {named:?}");
    };
    assert_eq!(*outside, (Some("Outside".to_owned()), 2, 4, 0));
    let (name, counted_in, triangles, pixels) = left;
    assert_eq!(
        (name.as_deref(), *counted_in, *triangles),
        (Some("Left"), 2, 8)
    );
    // Half the picture, drawn twice in each of two ticks, and a little past a triangle's edge.
    let half_the_picture = u64::from(SIDE * SIDE / 2);
    assert!(
        (half_the_picture * 4..=half_the_picture * 6).contains(pixels),
        "{pixels}"
    );

    let (unnamed, drawn_whole) = what_each_mesh_was_drawn_with(&[], 1, 2).expect("the card counts");
    let [all_of_it] = &unnamed[..] else {
        panic!("one total of the whole pass: {unnamed:?}");
    };
    assert_eq!(*all_of_it, (None, 2, 12, *pixels));
    assert!(drawn_apart == drawn_whole, "the same pixels either way");

    let (in_two_places, _) =
        what_each_mesh_was_drawn_with(&["Both", "Both"], 1, 2).expect("the card counts");
    assert_eq!(in_two_places, [(Some("Both".to_owned()), 2, 12, *pixels)]);

    // Without a depth to keep the nearest, two instances drawn mesh by mesh could show in another
    // order than one after the other.
    let (two_instances, _) =
        what_each_mesh_was_drawn_with(&["Left", "Outside"], 2, 2).expect("the card counts");
    assert_eq!(two_instances, [(None, 2, 24, 2 * pixels)]);
}

#[test]
fn meshes_are_named_only_in_a_vertex_buffer_the_helper_holds_and_from_its_first_vertex() {
    let directory =
        crate::core::test_support::a_temporary_directory_at_owner_only_mode().expect("a directory");
    let (_recordings, helper, _project_clock) =
        recordings_and_the_helper_of(NODE, directory.path());
    let indices = create_geometry_buffer_or_panic(
        &helper.sandbox,
        &helper.registry,
        &index_bytes(&INDICES_OF_THE_DRAW),
        vec![EscalateGeometryBufferUsage::Index],
    );
    for (surface_id, first_vertex, what_it_says) in [
        (indices.as_str(), 0, "the buffer whose meshes are named"),
        ("nothing-held", 0, "not a geometry buffer"),
        (indices.as_str(), 4, "starts at vertex 0"),
    ] {
        let refusal = refusal_message(name_the_meshes(
            &helper,
            surface_id,
            std::iter::once(first_vertex),
            &["Left"],
        ));
        assert!(refusal.contains(what_it_says), "{refusal}");
    }
}
