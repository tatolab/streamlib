// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A retained program's imported storage buffer reads the tensor frame of a
//! node output pool each delta names, bound to a dispatch's storage buffer;
//! a frame that is not a tensor storage buffer of the slot's layout, a
//! texture or a tensor of another element type or shape, is refused as of
//! another shape, naming the import.

use super::retained_frame_program_under_test::{
    HelperDeclaringPrograms, RED, a_camera_frame_painted, a_compute_kernel, a_delta_of, a_program,
    generation_of, importing, refusal_of,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_sandbox_test_fixture::a_gpu;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestAcquireStorageBuffer, EscalateRequestDispatchPass,
    EscalateRequestDispatchPassBinding, EscalateRequestFrameProgramResource,
    EscalateRequestImportedKind, EscalateRequestImportedPerFrame, EscalateRequestNodeOutputPool,
    EscalateRequestPass,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseFrameProgramRetained, EscalateResponseGpuPoolSlotFrame,
};
use crate::core::rhi::{TensorElementType, TensorStorageBufferLayout};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::iceoryx2::{FrameProgramTickOutcome, FrameProgramTickRefusal};

/// Elements in each tensor the tests write: one work group.
pub(super) const ELEMENTS: usize = 64;

/// Writes each element of the tensor it binds its index plus a half.
const FILL_THE_POINTS_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<float> filled_points;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    filled_points[invocation.x] = float(invocation.x) + 0.5;
}
";

/// Writes each element of `source_points`, doubled, into `doubled_points`.
pub(super) const DOUBLE_THE_POINTS_SLANG: &str = "\
[[vk::binding(0, 0)]] StructuredBuffer<float> source_points;
[[vk::binding(1, 0)]] RWStructuredBuffer<float> doubled_points;
[numthreads(64, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    doubled_points[invocation.x] = source_points[invocation.x] * 2.0;
}
";

/// The dispatch of `kernel_id` binding each of `bindings`, a storage buffer
/// name and the resource at its place, over one work group.
pub(super) fn a_dispatch(kernel_id: &str, bindings: &[(&str, u32)]) -> EscalateRequestPass {
    EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
        name: Some("double the points".to_string()),
        kernel_id: kernel_id.to_string(),
        bindings: bindings
            .iter()
            .map(|(name, resource)| EscalateRequestDispatchPassBinding {
                kind: EscalateComputeBindingKind::StorageBuffer,
                name: (*name).to_string(),
                resource: *resource,
            })
            .collect(),
        group_count_x: 1,
        group_count_y: 1,
        group_count_z: 1,
        push_constants_hex: String::new(),
        enable_bit: None,
        slots: Default::default(),
    })
}

/// The tensor frame of the node output pool `points` a one-shot dispatch
/// filled, each element its index plus a half, as its acquire names it.
pub(super) fn a_points_frame_filled(
    helper: &HelperDeclaringPrograms,
) -> EscalateResponseGpuPoolSlotFrame {
    let response = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::AcquireStorageBuffer(EscalateRequestAcquireStorageBuffer {
            dtype: "float32".to_string(),
            node_output_pool: Some(EscalateRequestNodeOutputPool {
                pool_key: "points".to_string(),
                rotation_depth: 1,
            }),
            request_id: "acquire the points".to_string(),
            shape: vec![ELEMENTS as u64],
        }),
    );
    let EscalateResponse::Ok(acquired) = response else {
        panic!("acquiring the points was refused: {response:?}");
    };
    let fill = a_compute_kernel(helper, FILL_THE_POINTS_SLANG);
    let mut one_shot = a_program(
        "unused",
        vec![EscalateRequestFrameProgramResource::SurfaceId(
            acquired.handle_id,
        )],
        vec![a_dispatch(&fill, &[("filled_points", 0)])],
        Vec::new(),
    );
    one_shot.program = None;
    let filled = answered(
        &helper.sandbox,
        &helper.registry,
        EscalateRequest::DeclareFrameProgram(one_shot),
    );
    assert!(
        matches!(filled, EscalateResponse::Ok(_)),
        "filling the points was refused: {filled:?}"
    );
    acquired
        .gpu_pool_slot_frame
        .expect("a frame of a pool whose slots lease claim-table rows names its row")
}

/// A host-visible float32 tensor of [`ELEMENTS`] registered as `surface_id`,
/// every element zero.
pub(super) fn a_doubled_tensor(
    helper: &HelperDeclaringPrograms,
    surface_id: &str,
) -> crate::core::rhi::Buffer {
    let layout = TensorStorageBufferLayout::new(vec![ELEMENTS as u64], TensorElementType::Float32)
        .expect("a tensor of one dimension");
    let host = helper.sandbox.host_inner();
    let buffer = host
        .acquire_storage_buffer(&layout)
        .expect("a host-visible tensor");
    assert!(!buffer.mapped_ptr().is_null(), "the tensor is host-visible");
    // SAFETY: a host-visible storage buffer is mapped for its lifetime, and
    // nothing has been submitted that reads or writes it yet.
    unsafe { std::ptr::write_bytes(buffer.mapped_ptr(), 0, buffer.byte_size() as usize) };
    host.register_tensor_buffer_in_the_parent_wide_map(surface_id, buffer.clone(), layout);
    buffer
}

/// The elements of the host-visible float32 tensor `buffer`.
pub(super) fn elements_of(buffer: &crate::core::rhi::Buffer) -> Vec<f32> {
    // SAFETY: a host-visible storage buffer is mapped for its lifetime, and
    // the tick writing it completed before its answer.
    unsafe { std::slice::from_raw_parts(buffer.mapped_ptr() as *const f32, ELEMENTS).to_vec() }
}

/// A program importing a storage buffer of `element_type` and `shape` and
/// doubling it into the tensor registered as `doubled`.
fn a_doubler_of_imported_points(
    helper: &HelperDeclaringPrograms,
    name: &str,
    (element_type, shape): (&str, &[u64]),
    doubled: &str,
) -> EscalateResponseFrameProgramRetained {
    let double = a_compute_kernel(helper, DOUBLE_THE_POINTS_SLANG);
    helper.declare_ok(a_program(
        name,
        vec![
            EscalateRequestFrameProgramResource::Imported(EscalateRequestImportedPerFrame {
                kind: EscalateRequestImportedKind::StorageBuffer,
                format: element_type.to_string(),
                usage: Vec::new(),
                shape: shape.to_vec(),
            }),
            EscalateRequestFrameProgramResource::SurfaceId(doubled.to_string()),
        ],
        vec![a_dispatch(
            &double,
            &[("source_points", 0), ("doubled_points", 1)],
        )],
        Vec::new(),
    ))
}

/// A dispatch reads the tensor frame an imported storage buffer names: each
/// element the producer wrote, doubled.
///
/// Red with the tensor buffers a helper acquires registered with no tensor
/// layout: the frame is refused as of another shape.
#[test]
fn a_dispatch_reads_the_tensor_frame_an_imported_storage_buffer_names() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "points_reader",
        GpuContextLimitedAccess::new(gpu),
    );
    let points = a_points_frame_filled(&helper);
    let doubled = a_doubled_tensor(&helper, "doubled-points");
    let kept = a_doubler_of_imported_points(
        &helper,
        "points doubler",
        ("float32", &[ELEMENTS as u64]),
        "doubled-points",
    );
    assert_eq!(kept.imports, vec![0]);

    let mut delta = a_delta_of(&kept, 1);
    delta.imported[0] = importing(&points, generation_of(&points));
    let ran = helper.tick_ran(&delta);
    assert_eq!(ran.outcome(), Some(FrameProgramTickOutcome::Completed));

    let expected: Vec<f32> = (0..ELEMENTS)
        .map(|index| (index as f32 + 0.5) * 2.0)
        .collect();
    assert_eq!(
        elements_of(&doubled),
        expected,
        "the producer's points, doubled"
    );
}

/// A storage-buffer slot is refused a texture frame and a tensor frame of
/// another element type or another shape, each as of another shape, naming
/// the import.
///
/// Red with the claim's check reading no storage buffer: every frame is
/// claimed as the slot's, and the dispatch binds the texture's surface, the
/// float32 tensor as int32, or a tensor shorter than the slot declares. Red
/// with the claim checking the element type alone: the shorter tensor is
/// claimed, and a shader reading the slot's shape reads past its end.
#[test]
fn a_storage_buffer_slot_is_refused_a_texture_another_element_type_and_another_shape() {
    let gpu = a_gpu();
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let helper = HelperDeclaringPrograms::of_the_node_over(
        "points_refused",
        GpuContextLimitedAccess::new(gpu),
    );
    let texture = a_camera_frame_painted(&helper, RED);
    let points = a_points_frame_filled(&helper);
    let _doubled = a_doubled_tensor(&helper, "refused-doubled-points");

    let of_floats = a_doubler_of_imported_points(
        &helper,
        "float32 points",
        ("float32", &[ELEMENTS as u64]),
        "refused-doubled-points",
    );
    let mut naming_a_texture = a_delta_of(&of_floats, 1);
    naming_a_texture.imported[0] = importing(&texture, generation_of(&texture));
    let refused = helper.tick(&naming_a_texture);
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            0
        ),
        "a texture frame in a storage-buffer slot"
    );

    let of_integers = a_doubler_of_imported_points(
        &helper,
        "int32 points",
        ("int32", &[ELEMENTS as u64]),
        "refused-doubled-points",
    );
    let mut naming_floats = a_delta_of(&of_integers, 1);
    naming_floats.imported[0] = importing(&points, generation_of(&points));
    let refused = helper.tick(&naming_floats);
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            0
        ),
        "a float32 tensor frame in an int32 slot"
    );

    let of_more_points = a_doubler_of_imported_points(
        &helper,
        "more points",
        ("float32", &[ELEMENTS as u64 * 2]),
        "refused-doubled-points",
    );
    let mut naming_fewer = a_delta_of(&of_more_points, 1);
    naming_fewer.imported[0] = importing(&points, generation_of(&points));
    let refused = helper.tick(&naming_fewer);
    assert_eq!(
        (refusal_of(&refused), refused.refused_subject),
        (
            Some(FrameProgramTickRefusal::ImportedFrameOfAnotherShape),
            0
        ),
        "a tensor frame of fewer points than its slot declares"
    );
}
