// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::compiler::compiler_ops::shader_node_island_program::tests::{
    blur, chain_of, tint,
};
use crate::core::descriptors::{NodeClassImportPath, NodeClassShortName};
use crate::core::compiler::compiler_ops::subprocess_escalate::registered_texture_readback_test_fixture::bytes_of_a_registered_texture;
use crate::core::context::{
    GpuContext, GpuContextLimitedAccess, NodeOutputPixelBufferPoolOfOneNativeNode, ProjectClock,
    ProjectClockSpec,
};
#[cfg(target_os = "linux")]
use crate::core::context::NodesOnTheBeatAndTheirLinks;
#[cfg(target_os = "linux")]
use crate::core::execution::continuous_schedule::{TicksOfANodesRuns, run_on_a_tick};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
#[cfg(target_os = "linux")]
use crate::core::test_support::rig_only_capability_skip::{RigOnlyCapability, skip_unless_this_machine_has};
#[cfg(target_os = "linux")]
use crate::vulkan::rhi::{HostVulkanTimelineSemaphore, gpu_let_go_on_drop_test_fixture::GpuLetGoOnDrop};
use streamlib_ipc_types::ImageFrameH273Color;

const SIDE: u32 = 16;

/// A picture in a pool of its own whose every pixel is `pixel`, as an input port takes it.
fn a_picture_taken_at_an_input_port(
    source_pool: &mut NodeOutputPixelBufferPoolOfOneNativeNode,
    format: TextureFormat,
    pixel: &[u8],
) -> ImageFrameTakenAtAnInputPort {
    let source = source_pool
        .acquire_the_next_output_pixel_buffer(
            SIDE,
            SIDE,
            format.host_view_pixel_format().expect("a pixel format"),
        )
        .expect("the source's pixel buffer");
    source
        .pixel_buffer
        .write_this_plane_from(0, &pixel.repeat((SIDE * SIDE) as usize))
        .expect("the source is written");
    taken_at_an_input_port(ImageFrameDescriptorBody {
        slot: source.gpu_pool_slot_frame.expect("a leased slot"),
        width: SIDE,
        height: SIDE,
        format: format as u32,
        color: ImageFrameH273Color::UNSPECIFIED,
        color_space: 0,
    })
}

fn taken_at_an_input_port(image: ImageFrameDescriptorBody) -> ImageFrameTakenAtAnInputPort {
    ImageFrameTakenAtAnInputPort {
        image,
        timestamp_ns: 0,
        group_boundary: MessageGroupBoundary::StartsGroup,
    }
}

/// The shader node `node_name` evaluating `island` on `project_clock`, set up.
fn a_shader_node_evaluating(
    node_name: &str,
    island: ShaderNodeIslandProgram,
    gpu: &GpuContext,
    project_clock: &Arc<ProjectClock>,
) -> ShaderNodeNativeEvaluator {
    ShaderNodeNativeEvaluator {
        node_name: node_name.into(),
        descriptor: NodeDescriptor::new(
            NodeClassShortName::new(node_name).unwrap(),
            NodeClassImportPath::new(format!("test_shaders:{node_name}")).unwrap(),
            "a shader node type for a test",
        ),
        fused_group: None,
        island_handed_over: None,
        output_writer: None,
        input_mailboxes: None,
        gpu_work: Some(Arc::new(GpuWorkOfOneNativeNode::of_the_node(
            node_name.to_owned(),
            GpuContextLimitedAccess::new(gpu.clone()),
            Arc::clone(project_clock),
            Arc::default(),
            Arc::default(),
        ))),
        kernels_by_slang_source: HashMap::new(),
        newest_image_frame_by_input_port: HashMap::new(),
        numbers_by_input_port: the_numbers_each_input_port_of_an_island_reads(&island, |_| None),
        island,
        first_frame_timestamp_ns: None,
        refusal_last_logged: None,
    }
}

/// Have `evaluator` draw over `picture`, handing each picture it draws to `written`.
fn draw_over(
    evaluator: &mut ShaderNodeNativeEvaluator,
    picture: ImageFrameTakenAtAnInputPort,
    mut written: impl FnMut(ImageFrameDescriptorBody),
) {
    let waited_on = evaluator
        .island
        .the_input_port_each_evaluation_waits_on()
        .to_string();
    evaluator
        .newest_image_frame_by_input_port
        .insert(waited_on, picture);
    let gpu_work = evaluator.gpu_work.clone().expect("the node is set up");
    gpu_work
        .run_a_frame(
            || false,
            |frame| {
                evaluator.draw_the_newest_frames(frame, |_, drawn| {
                    written(drawn);
                    Ok(())
                })
            },
        )
        .expect("the shader node draws");
}

fn tear_down_the_gpu_work_of(mut evaluator: ShaderNodeNativeEvaluator) {
    if let Some(gpu_work) = evaluator.gpu_work.take() {
        gpu_work.tear_down();
    }
}

/// The bytes of `drawn`, a picture a shader node wrote, once the GPU has drawn it.
fn bytes_of_a_picture_drawn(gpu: &GpuContext, drawn: &ImageFrameDescriptorBody) -> Vec<u8> {
    let bytes_per_texel = match TextureFormat::from_repr_value(drawn.format) {
        Some(TextureFormat::Rgba16Float) => 8,
        _ => 4,
    };
    bytes_of_a_registered_texture(
        gpu,
        &gpu.published_frame_id_of_the_gpu_pool_slot_frame(&drawn.slot)
            .expect("a leased slot"),
        bytes_per_texel,
    )
}

/// What a tint by half into a blur, stored between the two, draws of a picture whose every
/// pixel is `pixel`: the drawn picture's format and its bytes.
fn a_tint_by_half_into_a_blur_drawn_over(
    gpu: &GpuContext,
    format: TextureFormat,
    pixel: &[u8],
) -> (Option<TextureFormat>, Vec<u8>) {
    let mut source_pool = gpu.create_node_output_pixel_buffer_pool_for_a_native_node("source");
    let picture = a_picture_taken_at_an_input_port(&mut source_pool, format, pixel);
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::real()));
    let mut evaluator = a_shader_node_evaluating(
        "blur",
        chain_of(vec![("tint", tint()), ("blur", blur())]),
        gpu,
        &project_clock,
    );
    let mut drawn = None;
    draw_over(&mut evaluator, picture, |picture| drawn = Some(picture));
    let drawn = drawn.expect("a frame has arrived");
    let bytes = bytes_of_a_picture_drawn(gpu, &drawn);
    tear_down_the_gpu_work_of(evaluator);
    (TextureFormat::from_repr_value(drawn.format), bytes)
}

/// Light brighter than white, and darker than black, comes out of a chain of shaders as it
/// went in, through the picture stored between them; an 8-bit picture is drawn as 8-bit.
///
/// Fail-without-fix: store or write 8-bit pictures, and 2.25 comes out as 1.
#[test]
fn a_chain_over_a_float_picture_keeps_light_brighter_than_white() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a shader chain over a float picture: no GPU — skipping");
        return;
    };
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    // 4.5, -4.5, 0.5 and 1.0, then each color halved.
    let light = [0x4480_u16, 0xc480, 0x3800, 0x3c00].map(u16::to_ne_bytes);
    let half_the_light = [0x4080_u16, 0xc080, 0x3400, 0x3c00].map(u16::to_ne_bytes);
    assert_eq!(
        a_tint_by_half_into_a_blur_drawn_over(
            &gpu,
            TextureFormat::Rgba16Float,
            light.as_flattened()
        ),
        (
            Some(TextureFormat::Rgba16Float),
            half_the_light.as_flattened().repeat((SIDE * SIDE) as usize)
        )
    );
    assert_eq!(
        a_tint_by_half_into_a_blur_drawn_over(&gpu, TextureFormat::Rgba8Unorm, &[200, 100, 0, 255]),
        (
            Some(TextureFormat::Rgba8Unorm),
            [100, 50, 0, 255].repeat((SIDE * SIDE) as usize)
        )
    );
}

/// A picture stored between the kernels of an island is let go once a live edit has the node
/// evaluate an island storing none.
///
/// Fail-without-fix: keep every pool until the node is torn down, and the stored picture's
/// pool is still there.
#[test]
fn an_island_handed_over_lets_go_of_the_pictures_the_one_before_it_stored() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("an island handed over letting go of stored pictures: no GPU — skipping");
        return;
    };
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let mut source_pool = gpu.create_node_output_pixel_buffer_pool_for_a_native_node("source");
    let mut draw_a_picture_over = |evaluator: &mut ShaderNodeNativeEvaluator| {
        let picture = a_picture_taken_at_an_input_port(
            &mut source_pool,
            TextureFormat::Rgba8Unorm,
            &[200, 100, 0, 255],
        );
        draw_over(evaluator, picture, |_| {});
        let mut pool_keys = evaluator
            .gpu_work
            .as_ref()
            .expect("the node is set up")
            .pool_keys();
        pool_keys.sort();
        pool_keys
    };
    let mut evaluator = a_shader_node_evaluating(
        "blur",
        chain_of(vec![("tint", tint()), ("blur", blur())]),
        &gpu,
        &Arc::new(ProjectClock::starting_now(ProjectClockSpec::real())),
    );
    assert_eq!(
        draw_a_picture_over(&mut evaluator),
        [POOL_OF_THE_IMAGE_THE_ISLAND_WRITES, "stored-member-0"]
    );

    let handed_over = Arc::new(ShaderNodeIslandHandedToItsEvaluator::default());
    handed_over.hand_over(ShaderNodeIslandWithItsFusedGroup {
        island: chain_of(vec![("tint", tint())]),
        fused_group: Arc::new(ShaderNodeFusedGroupOfAnIsland::of_the_members(
            "tint".to_owned(),
            vec!["tint".to_owned()],
        )),
    });
    evaluator.island_handed_over = Some(handed_over);
    evaluator.take_the_island_handed_over();
    assert_eq!(
        draw_a_picture_over(&mut evaluator),
        [POOL_OF_THE_IMAGE_THE_ISLAND_WRITES]
    );
    tear_down_the_gpu_work_of(evaluator);
}

/// A shader node's graphics time is measured as it draws, by the name of each shader fused into it.
///
/// Fail-without-fix: let go of the times of a node running in this process, and none is shown.
#[test]
fn a_shader_nodes_graphics_time_is_measured_as_it_draws() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("the graphics time of a shader node: no GPU — skipping");
        return;
    };
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let mut source_pool = gpu.create_node_output_pixel_buffer_pool_for_a_native_node("source");
    let mut evaluator = a_shader_node_evaluating(
        "blur",
        chain_of(vec![("tint", tint()), ("blur", blur())]),
        &gpu,
        &Arc::new(ProjectClock::starting_now(ProjectClockSpec::real())),
    );
    for _ in 0..4 {
        let picture = a_picture_taken_at_an_input_port(
            &mut source_pool,
            TextureFormat::Rgba8Unorm,
            &[200, 100, 0, 255],
        );
        draw_over(&mut evaluator, picture, |drawn| {
            bytes_of_a_picture_drawn(&gpu, &drawn);
        });
    }

    let measured = evaluator
        .gpu_work
        .as_ref()
        .and_then(|gpu_work| gpu_work.graphics_time())
        .expect("its first frames are measured");
    let names: Vec<&str> = measured
        .passes
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(names, ["tint", "blur"]);
    tear_down_the_gpu_work_of(evaluator);
}

/// Two shader nodes on one tick of the project's beat, the second drawing over what the first
/// writes on that tick, go to the GPU in one submission, and both are done with the tick while
/// the GPU has yet to run it.
///
/// Fail-without-fix: have each evaluation dispatch its own batch and wait for it, and the tick
/// makes two submissions, or never ends while the GPU is held back.
#[cfg(target_os = "linux")]
#[test]
fn shader_nodes_on_one_tick_of_the_beat_share_one_submission_no_node_waits_for() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("shader nodes sharing one submission: no GPU — skipping");
        return;
    };
    let _live_service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let project_clock = Arc::new(ProjectClock::starting_now(ProjectClockSpec::Stepped {
        step_ns: 16_666_667,
        pace: None,
        stop_after_steps: None,
    }));
    project_clock
        .frame_program_compile_point()
        .tell_the_nodes_on_the_beat(NodesOnTheBeatAndTheirLinks {
            depth_of_each_node: [("tint".to_owned(), 0), ("blur".to_owned(), 1)].into(),
            links: [("tint".to_owned(), "blur".to_owned())].into(),
        });
    let mut source_pool = gpu.create_node_output_pixel_buffer_pool_for_a_native_node("source");
    let mut tint_node = a_shader_node_evaluating(
        "tint",
        chain_of(vec![("tint", tint())]),
        &gpu,
        &project_clock,
    );
    let mut blur_node = a_shader_node_evaluating(
        "blur",
        chain_of(vec![("blur", blur())]),
        &gpu,
        &project_clock,
    );
    let mut ticks = TicksOfANodesRuns::on_the_projects_beat_with_a_period_of(16_666_667);

    // The ticks before the last compile the kernels and allocate every texture of each pool.
    //
    // A picture of an output pool carries a completion timeline only where one exports, and
    // without one each evaluation waits for the GPU, so the last tick is held back only there.
    let the_last_tick_is_held_back = !skip_unless_this_machine_has(
        RigOnlyCapability::TimelineSemaphoreExport,
        gpu.device().inner.supports_semaphore_export(),
    );
    for tick in 1..=6_i64 {
        let held_back = tick == 6 && the_last_tick_is_held_back;
        let picture = a_picture_taken_at_an_input_port(
            &mut source_pool,
            TextureFormat::Rgba8Unorm,
            &[200, 100, 0, 255],
        );
        let tick = ticks.of_a_run_due(tick, tick * 16_666_667, 0);
        let host_device = Arc::clone(&gpu.device().inner);
        let gate = Arc::new(
            HostVulkanTimelineSemaphore::new(host_device.device(), 0).expect("a host timeline"),
        );
        let submissions_before = gpu.queue_submission_count();
        let blurred = std::thread::scope(|scope| {
            let gpu_held_back = GpuLetGoOnDrop::holding_back(&host_device, &gate);
            if held_back {
                gpu.hold_every_compute_batch_back_until(Arc::clone(&gate), 1);
            }
            let (tinted, take_the_tinted) = std::sync::mpsc::channel();
            let tint_node = &mut tint_node;
            let tinting = scope.spawn(move || {
                run_on_a_tick(tick, || {
                    draw_over(tint_node, picture, |drawn| {
                        tinted.send(drawn).expect("the blur waits for it");
                    });
                });
            });
            let blur_node = &mut blur_node;
            let blurring = scope.spawn(move || {
                let tinted = take_the_tinted.recv().expect("the tint writes its picture");
                let mut blurred = None;
                run_on_a_tick(tick, || {
                    draw_over(blur_node, taken_at_an_input_port(tinted), |drawn| {
                        blurred = Some(drawn);
                    });
                });
                blurred.expect("the blur writes its picture")
            });
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while !(tinting.is_finished() && blurring.is_finished()) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "a shader node waits for the GPU to run its tick"
                );
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            gpu_held_back.let_go();
            tinting.join().expect("the tint's thread");
            blurring.join().expect("the blur's thread")
        });
        if held_back {
            assert_eq!(gpu.queue_submission_count() - submissions_before, 1);
        }
        assert_eq!(
            bytes_of_a_picture_drawn(&gpu, &blurred),
            [100, 50, 0, 255].repeat((SIDE * SIDE) as usize)
        );
    }
    tear_down_the_gpu_work_of(tint_node);
    tear_down_the_gpu_work_of(blur_node);
}

#[test]
fn an_image_a_shader_node_does_not_take_is_refused_naming_its_format_the_port_and_the_conversion() {
    for format in [
        TextureFormat::Bgra8Unorm,
        TextureFormat::Bgra8UnormSrgb,
        TextureFormat::Nv12,
    ] {
        let refusal = refusal_of_an_image_a_shader_node_does_not_take(
            "tint",
            "image",
            Some(format),
            format as u32,
        )
        .to_string();
        assert!(refusal.contains(format.wire_name()), "{refusal}");
        assert!(refusal.contains("input `image`"), "{refusal}");
        assert!(
            refusal.contains("converts its Image to rgba8_unorm"),
            "{refusal}"
        );
        assert!(
            refusal.contains("rgba32_float, r8_unorm, r16_float, r32_float or rg16_float"),
            "{refusal}"
        );
    }
}

#[test]
fn an_input_of_numbers_reads_the_last_sample_of_each_channel() {
    let samples: Vec<u8> = [0.25f32, 0.75, 0.5, 1.0]
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    let block_of = |channel_count: u32, samples_per_channel: u32| {
        DataChannelPayloadDescriptor::channels_block(ChannelsBlockDescriptorBody {
            start_sample: 0,
            sample_rate: 100,
            channel_count,
            samples_per_channel,
            sample_type: ChannelsBlockSampleType::F32 as u32,
        })
    };
    assert_eq!(
        last_sample_of_each_channel(block_of(1, 4), &samples),
        Some(vec![1.0])
    );
    assert_eq!(
        last_sample_of_each_channel(block_of(2, 2), &samples),
        Some(vec![0.75, 1.0])
    );
    assert_eq!(
        last_sample_of_each_channel(block_of(4, 1), &samples),
        Some(vec![0.25, 0.75, 0.5, 1.0])
    );
    assert_eq!(
        last_sample_of_each_channel(DataChannelPayloadDescriptor::bytes(), &samples),
        None
    );
}

#[test]
fn a_color_input_reads_a_vector_or_one_number_with_the_free_conversion() {
    let color = ShaderNodeInputValueType::Numbers(crate::core::descriptors::PinType::Color {});
    assert_eq!(
        color.numbers_a_control_message_carries(&[0.25, 0.5, 0.75, 1.0]),
        Some(vec![0.25, 0.5, 0.75, 1.0])
    );
    assert_eq!(
        color.numbers_a_control_message_carries(&[0.5]),
        Some(vec![0.5, 0.5, 0.5, 1.0])
    );
    assert_eq!(
        color.numbers_a_stored_value_holds(Some(&serde_json::json!({
            "red": 1.0, "green": 0.5, "blue": 0.25, "alpha": 0.75,
        }))),
        vec![1.0, 0.5, 0.25, 0.75]
    );
    assert_eq!(
        color.numbers_a_stored_value_holds(None),
        vec![0.0, 0.0, 0.0, 1.0]
    );
}
