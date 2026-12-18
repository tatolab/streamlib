// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One pass list mixing a draw, a dispatch and a copy, recorded under the one
//! lock every list submits under, signals each surface it writes in the order
//! its lists reach the queue, whatever kinds of pass they hold; and a list of
//! a dispatch alone is answered at its submit, as one that draws is.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::compute::handle_register_compute_kernel;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateComputeBindingKind, EscalateRequestDeclareFrameProgram, EscalateRequestDispatchPass,
    EscalateRequestDispatchPassBinding, EscalateRequestPass, EscalateRequestRegisterComputeKernel,
};
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// Every channel of what it samples brightened by 40/255.
const BRIGHTEN_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D unbrightened_image;
[[vk::binding(1, 0)]] [format(\"rgba8\")] RWTexture2D<float4> brightened_image;
[numthreads(8, 8, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float4 source = unbrightened_image.Load(int3(invocation.xy, 0));
    brightened_image[invocation.xy] = float4(source.rgb + 40.0 / 255.0, source.a);
}
";

/// The longest a test waits for a completion timeline to reach a value.
const LONGEST_A_TIMELINE_IS_WAITED_ON: Duration = Duration::from_secs(10);

/// A `SIDE`² texture registered as `surface_id`, drawn, sampled, written
/// as storage and copied both ways, whose writes signal a completion
/// timeline of its own.
fn a_picture_with_a_completion_timeline(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> (
    crate::core::context::PooledTextureHandle,
    Arc<HostVulkanTimelineSemaphore>,
) {
    sandbox
        .escalate(|full| {
            let picture = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::RENDER_ATTACHMENT
                        | TextureUsages::TEXTURE_BINDING
                        | TextureUsages::STORAGE_BINDING
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                surface_id,
                picture.texture().clone(),
                Some(Arc::clone(&completion_timeline)),
            );
            Ok((picture, completion_timeline))
        })
        .expect("a picture whose writes signal a completion timeline")
}

/// The list of passes `passes` names `drawn`, `brightened` and `copied` in:
/// draw into `drawn` where it draws, brighten `drawn` into `brightened`, copy
/// `brightened` into `copied` where it copies.
fn the_list(
    request_id: &str,
    draw_kernel_id: &str,
    brighten_kernel_id: &str,
    draws_and_copies: bool,
) -> EscalateRequest {
    let mut list = BatchUnderTest {
        request_id: request_id.to_string(),
        draws: Vec::new(),
        copies_after_the_draws: Vec::new(),
        copies_before_the_draws: Vec::new(),
        frame_number: None,
    };
    if draws_and_copies {
        let mut draw = make_run_req(request_id, draw_kernel_id, "mixed-drawn");
        draw.extent_width = SIDE;
        draw.extent_height = SIDE;
        list.draws.push(draw.wire_draw);
        list.copies_after_the_draws.push(CopyUnderTest {
            source_surface_id: "mixed-brightened".to_string(),
            destination_surface_id: "mixed-copied".to_string(),
        });
    }
    let EscalateRequest::DeclareFrameProgram(mut passes) = frame_program_of(list) else {
        unreachable!("a list under test is a declare_frame_program op")
    };
    let resource_of = |passes: &mut EscalateRequestDeclareFrameProgram, surface_id: &str| {
        let index = passes
            .resources
            .iter()
            .position(|named| {
                *named == crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestFrameProgramResource::SurfaceId(surface_id.to_string())
            })
            .unwrap_or_else(|| {
                passes.resources.push(
                    crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestFrameProgramResource::SurfaceId(surface_id.to_string()),
                );
                passes.resources.len() - 1
            });
        u32::try_from(index).expect("a handful of surfaces")
    };
    let drawn = resource_of(&mut passes, "mixed-drawn");
    let brightened = resource_of(&mut passes, "mixed-brightened");
    let dispatch = EscalateRequestPass::Dispatch(EscalateRequestDispatchPass {
        name: Some("brighten".to_string()),
        kernel_id: brighten_kernel_id.to_string(),
        bindings: vec![
            EscalateRequestDispatchPassBinding {
                kind: EscalateComputeBindingKind::SampledTexture,
                name: "unbrightened_image".to_string(),
                resource: drawn,
            },
            EscalateRequestDispatchPassBinding {
                kind: EscalateComputeBindingKind::StorageImage,
                name: "brightened_image".to_string(),
                resource: brightened,
            },
        ],
        group_count_x: SIDE / 8,
        group_count_y: SIDE / 8,
        group_count_z: 1,
        push_constants_hex: String::new(),
        enable_bit: None,
        slots: Default::default(),
    });
    // The dispatch runs after the draw and before the copy.
    let at = usize::from(draws_and_copies);
    passes.passes.insert(at, dispatch);
    EscalateRequest::DeclareFrameProgram(passes)
}

/// Wait until `timeline` reads at least `value`, at most
/// [`LONGEST_A_TIMELINE_IS_WAITED_ON`].
fn wait_until_it_reads(timeline: &HostVulkanTimelineSemaphore, value: u64) {
    let deadline = Instant::now() + LONGEST_A_TIMELINE_IS_WAITED_ON;
    while timeline.current_value().expect("the timeline reads") < value {
        assert!(
            Instant::now() < deadline,
            "the timeline never reached {value}; it reads {}",
            timeline.current_value().expect("the timeline reads")
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A list of a draw, a dispatch and a copy, then a list of the dispatch
/// alone, then the first again: each surface's completion value rises from
/// list to list in the order they reach the queue, a draw's surface, a
/// dispatch's and a copy's alike, and each timeline reaches the value its
/// latest list names.
///
/// Fail-without-fix: leave a compute pass's storage image out of what a list
/// writes and the dispatch's surface names no value; take compute's values
/// under a lock of its own and a dispatch-only list can take a value below a
/// mixed list's.
#[test]
fn a_list_of_a_draw_a_dispatch_and_a_copy_signals_each_surface_in_queue_order() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_list_of_a_draw_a_dispatch_and_a_copy: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let draw_kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-mixed-draw", &frame_number_fragment_slang(80)),
    )
    .handle_id;
    let brighten_kernel_id = match handle_register_compute_kernel(
        &sandbox,
        &registry,
        "reg-mixed-brighten".to_string(),
        EscalateRequestRegisterComputeKernel {
            samplers: Vec::new(),
            bindings: Vec::new(),
            push_constant_size: 0,
            request_id: "reg-mixed-brighten".to_string(),
            source: BRIGHTEN_SLANG.to_string(),
            stage: "compute".to_string(),
            entry_point: String::new(),
            spv_hex: String::new(),
        },
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("registering the brighten kernel failed: {other:?}"),
    };
    let surfaces = ["mixed-drawn", "mixed-brightened", "mixed-copied"]
        .map(|surface_id| a_picture_with_a_completion_timeline(&sandbox, surface_id));

    let mut values_of_each_list = Vec::new();
    for (request_id, draws_and_copies) in [
        ("mixed-1", true),
        ("dispatch-only", false),
        ("mixed-2", true),
    ] {
        let response = handle_escalate_op(
            &sandbox,
            &registry,
            &WhatAHelperPlacedNodeReaches::default(),
            the_list(
                request_id,
                &draw_kernel_id,
                &brighten_kernel_id,
                draws_and_copies,
            ),
        )
        .expect("must produce a response");
        assert!(matches!(response, EscalateResponse::Ok(_)), "{response:?}");
        values_of_each_list.push(
            ["mixed-drawn", "mixed-brightened", "mixed-copied"]
                .map(|surface_id| completion_value_the_reply_names(&response, surface_id)),
        );
    }
    let [first, dispatch_only, second] = [
        values_of_each_list[0],
        values_of_each_list[1],
        values_of_each_list[2],
    ];
    for (index, surface_id) in ["mixed-drawn", "mixed-brightened", "mixed-copied"]
        .into_iter()
        .enumerate()
    {
        let (first, second) = (
            first[index].unwrap_or_else(|| panic!("the mixed list signals {surface_id}")),
            second[index].unwrap_or_else(|| panic!("the mixed list signals {surface_id}")),
        );
        assert!(
            second > first,
            "the later mixed list signals {surface_id} past the earlier: {first} then {second}"
        );
        wait_until_it_reads(&surfaces[index].1, second);
    }
    let dispatch_only_value = dispatch_only[1].expect("the dispatch alone signals its surface");
    assert!(
        first[1].expect("signaled") < dispatch_only_value
            && dispatch_only_value < second[1].expect("signaled"),
        "the dispatch alone signals its surface between the two mixed lists: {first:?} \
         {dispatch_only:?} {second:?}"
    );
    assert_eq!(
        dispatch_only[0], None,
        "the dispatch alone only reads the drawn surface"
    );
    drop(surfaces);
}

/// A list of a dispatch alone, writing a picture whose writes signal a
/// completion timeline, is answered at its submit while the GPU is held back
/// from running it, as a list that draws is: the reply names the value the
/// picture's timeline reaches once the GPU is let go, and nothing waited on
/// the GPU for it.
///
/// Mental-revert: answer only a list that draws at its submit, and the
/// dispatch alone waits on the GPU, refused once its wait runs out while the
/// GPU is held back.
#[cfg(target_os = "linux")]
#[test]
fn a_list_of_a_dispatch_alone_is_answered_at_its_submit() {
    use super::a_picture_handed_off_at_its_submit_tests::A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER;
    use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;

    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_list_of_a_dispatch_alone_is_answered_at_its_submit: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let draw_kernel_id = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-alone-draw", &frame_number_fragment_slang(80)),
    )
    .handle_id;
    let brighten_kernel_id = match handle_register_compute_kernel(
        &sandbox,
        &registry,
        "reg-alone-brighten".to_string(),
        EscalateRequestRegisterComputeKernel {
            samplers: Vec::new(),
            bindings: Vec::new(),
            push_constant_size: 0,
            request_id: "reg-alone-brighten".to_string(),
            source: BRIGHTEN_SLANG.to_string(),
            stage: "compute".to_string(),
            entry_point: String::new(),
            spv_hex: String::new(),
        },
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("registering the brighten kernel failed: {other:?}"),
    };
    let surfaces = ["mixed-drawn", "mixed-brightened", "mixed-copied"]
        .map(|surface_id| a_picture_with_a_completion_timeline(&sandbox, surface_id));
    // The picture the dispatch samples is drawn, and the GPU has run that,
    // before the GPU is held back.
    let drawn = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        the_list("alone-drawn", &draw_kernel_id, &brighten_kernel_id, true),
    )
    .expect("must produce a response");
    for (index, surface_id) in ["mixed-drawn", "mixed-brightened", "mixed-copied"]
        .into_iter()
        .enumerate()
    {
        let value = completion_value_the_reply_names(&drawn, surface_id)
            .unwrap_or_else(|| panic!("the mixed list signals {surface_id}"));
        wait_until_it_reads(&surfaces[index].1, value);
    }

    let host_device = Arc::clone(&sandbox.host_inner().device().inner);
    let gate = Arc::new(
        HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
    );
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let mut gpu = GpuLetGoOnDrop {
        host_device: &host_device,
        timeline: &gate,
        let_go: false,
    };
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_WHILE_HELD_BACK_AFTER));
    let waits_before = sandbox.host_inner().counted_host_waits_on_gpu_work_count();
    let dispatched_alone = handle_escalate_op(
        &sandbox,
        &registry,
        &WhatAHelperPlacedNodeReaches::default(),
        the_list("alone", &draw_kernel_id, &brighten_kernel_id, false),
    )
    .expect("must produce a response");
    let waited = sandbox.host_inner().counted_host_waits_on_gpu_work_count() - waits_before;
    sandbox
        .host_inner()
        .wait_on_a_batchs_submission_at_most(None);
    assert!(
        matches!(dispatched_alone, EscalateResponse::Ok(_)),
        "the dispatch alone was not answered at its submit: {dispatched_alone:?}"
    );
    assert_eq!(waited, 0, "the dispatch alone waited on the GPU");
    let brightened = completion_value_the_reply_names(&dispatched_alone, "mixed-brightened")
        .expect("the dispatch alone signals the picture it writes");
    assert!(
        surfaces[1].1.current_value().expect("the timeline reads") < brightened,
        "the picture's timeline reached the dispatch's value while the GPU was held back"
    );
    gpu.let_go();
    gpu.drain();
    wait_until_it_reads(&surfaces[1].1, brightened);
    drop(surfaces);
}
