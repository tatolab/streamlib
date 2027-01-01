// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a helper's batch of graphics draws reads, the textures it binds and
//! draws into and its geometry buffers, stays alive until its submission
//! completes, and a refill of its geometry waits for that submission with the
//! geometry let go.
//!
//! The batch's work is held back on the GPU behind a host timeline while the
//! helper refills the vertex buffer the draw reads, releases the texture it
//! samples, resizes the node output pool it draws into and is torn down as a
//! stopped node's helper is. Under the validation layer, a texture or a buffer
//! freed while the held work still reads it is an error the layer reports.

use std::sync::Arc;

use super::batches_held_back_under_test::A_BATCH_REACHES_THE_QUEUE_WITHIN;
use super::concurrent_helper_draw_batch_tests::{wait_for_the_batch_count_to_reach, wait_until};
use super::geometry_buffer_draw_tests::{
    LEFT_HALF_QUAD_INDICES, POSITION_ATTRIBUTE_VERTEX_SLANG, bytes_of_the_corners, corner_bytes,
    expect_ok, index_bytes, register_position_attribute_kernel,
};
use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::gpu_held_back_by_a_test_fixture::GpuLetGoOnDrop;
use crate::core::compiler::compiler_ops::subprocess_escalate::handle_lifecycle::{
    MOST_BYTES_OF_REFILLS_IN_FLIGHT, release_everything_a_torn_down_helper_held,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquireTexture, EscalateRequestNodeOutputPool, EscalateRequestReleaseHandle,
};
use crate::core::context::OneOffAcquisitionShape;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 64;

/// The pixel at the fragment's position of `source_image`.
const SAMPLED_INPUT_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D source_image;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return source_image.Load(int3(int2(fragment_position.xy), 0));
}
";

/// The color the sampled texture is seeded with, before the batch samples it.
const SEED_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(0.2, 0.6, 0.8, 1.0);
}
";

/// A quad over the right half of the target, which the refill writes over the
/// left half's corners while the batch drawing those is held.
const RIGHT_HALF_QUAD_CORNERS: [[f32; 2]; 4] = [[0.0, -1.0], [1.0, -1.0], [1.0, 1.0], [0.0, 1.0]];

/// A `side`² render-target image the helper holds as a one-off, as an
/// `acquire_image` gives one, registered where a draw resolves it; answered
/// with its id. Released, nothing but a draw still reading it keeps it.
/// `None`, with the skip line printed, where this device has no DMA-BUF
/// render target (the software device CI's lane runs on).
fn image_the_helper_holds(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    side: u32,
) -> Option<String> {
    use crate::core::test_support::rig_only_capability_skip::{
        RigOnlyCapability, skip_because_this_machine_lacks_naming_the_refusal,
    };
    let mut render_target_refused = None;
    let held = registry.acquire_a_one_off_for_the_helper_counted_under_its_shape(
        sandbox,
        OneOffAcquisitionShape::RenderTargetImage {
            width: side,
            height: side,
            format: TextureFormat::Rgba8Unorm,
        },
        |full| {
            let texture = full
                .host_inner()
                .acquire_render_target_dma_buf_image(side, side, TextureFormat::Rgba8Unorm)
                .inspect_err(|refusal| render_target_refused = Some(format!("{refusal:?}")))?;
            let handle_id = uuid::Uuid::new_v4().to_string();
            full.register_texture(&handle_id, texture.clone());
            Ok((
                handle_id,
                RegisteredHandle::Image {
                    texture,
                    produce_done: None,
                    consume_done: None,
                },
            ))
        },
    );
    match (held, render_target_refused) {
        (Ok(surface_id), _) => Some(surface_id),
        (Err(_), Some(refusal)) => {
            skip_because_this_machine_lacks_naming_the_refusal(
                RigOnlyCapability::DmaBufModifiers,
                format!("no DMA-BUF render target on this device: {refusal}"),
            );
            None
        }
        (Err(failed), None) => {
            panic!("acquiring the helper's image failed past its render target: {failed:?}")
        }
    }
}

/// The texture of the image `surface_id` the helper holds.
fn texture_of_the_image(
    registry: &EscalateHandleRegistry,
    surface_id: &str,
) -> crate::core::rhi::Texture {
    registry.read_the_one_off_held_under(surface_id, |held| match held {
        Some(RegisteredHandle::Image { texture, .. }) => texture.clone(),
        _ => panic!("{surface_id} is no image the helper holds"),
    })
}

/// The next `side`² frame of the helper's node output pool `pool_key`, one
/// slot deep, over the escalate op a helper sends; answered with its id or the
/// refusal's message.
fn next_node_output_frame(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    pool_key: &str,
    side: u32,
) -> std::result::Result<String, String> {
    match answered(
        sandbox,
        registry,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            mip_level_count: None,
            texture_shape: None,
            request_id: "node-output-frame".to_string(),
            width: side,
            height: side,
            format: TextureFormat::Rgba8Unorm.wire_name().to_string(),
            node_output_pool: Some(EscalateRequestNodeOutputPool {
                pool_key: pool_key.to_string(),
                rotation_depth: 1,
            }),
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: vec!["render_attachment".to_string(), "copy_src".to_string()],
        }),
    ) {
        EscalateResponse::Ok(ok) => Ok(ok.handle_id),
        EscalateResponse::Err(err) => Err(err.message),
    }
}

/// A `SIDE`² texture registered under `surface_id` that a copy may land in,
/// returned held so it outlives the helper as the test's witness.
fn witness_texture(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let witness = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::RENDER_ATTACHMENT
                        | TextureUsages::COPY_SRC
                        | TextureUsages::COPY_DST,
                ),
            )?;
            full.register_texture(surface_id, witness.texture().clone());
            Ok(witness)
        })
        .expect("a witness texture")
}

/// A kernel whose vertex stage reads `float2` positions from binding 0 and
/// whose fragment stage reads `source_image` at its pixel.
fn register_sampling_kernel_over_positions(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> String {
    let mut req = make_register_req("reg-sampling-positions", "", "");
    req.vertex_source = POSITION_ATTRIBUTE_VERTEX_SLANG.to_string();
    req.fragment_source = SAMPLED_INPUT_FRAGMENT_SLANG.to_string();
    req.pipeline_state.vertex_input_bindings =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBinding {
            binding: 0,
            stride: 8,
            input_rate:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputBindingInputRate::Vertex,
        }];
    req.pipeline_state.vertex_input_attributes =
        vec![EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttribute {
            location: 0,
            binding: 0,
            format:
                EscalateRequestRegisterGraphicsKernelPipelineStateVertexInputAttributeFormat::Rg32Float,
            offset: 0,
        }];
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

/// A `SIDE`² draw of `kernel_id` into `target_surface_id`.
fn draw_into(kernel_id: &str, target_surface_id: &str) -> DrawRequest {
    let mut run = make_run_req("draw", kernel_id, target_surface_id);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    run
}

/// One helper's batch, which samples a texture, draws the quad its vertex and
/// index buffers hold into its node output pool's frame and copies that frame
/// into a witness, is held back on the GPU. Meanwhile:
///
/// - the helper refills the vertex buffer, which waits for the batch's
///   submission with the geometry let go, so the helper's next batch reading
///   the vertex buffer reaches the queue while the refill waits;
/// - the helper releases the texture the batch samples;
/// - the pool is asked for a frame twice the size, which retires the drawn
///   frame's slot, kept since the batch reads it;
/// - the helper is torn down as a stopped node's is, which lets go of every
///   handle and keeps the retired slot for the batch reading it.
///
/// The asking and the tear-down each end in an escalate, whose device-idle
/// wait returns only once the held batch has run, so their threads are joined
/// after it. Nothing the batch reads is freed before its submission completes:
/// the layer reports no error, the witness holds the quad as it was before the
/// refill, the refill lands only after, and once the batches have run nothing
/// they held keeps the retired slot.
#[test]
fn what_a_batch_reads_outlives_its_helpers_release_resize_and_teardown() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("what a batch reads outlives its helper's teardown: no GPU — skipping");
        return;
    };
    let validation_error_count = || {
        sandbox
            .host_inner()
            .device()
            .inner
            .validation_layer_message_counts()
            .map(|counts| counts.error_count)
    };
    let validation_errors_before = validation_error_count();
    let registry = EscalateHandleRegistry::new();
    let sampling_kernel = register_sampling_kernel_over_positions(&sandbox, &registry);
    let seeding_kernel = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("reg-seed", SEED_FRAGMENT_SLANG),
    )
    .handle_id;
    let red_kernel = register_position_attribute_kernel(&sandbox, &registry);
    // More bytes than a refill submitted behind the batch may copy, so the refill waits for it.
    let past_what_a_refill_stages = MOST_BYTES_OF_REFILLS_IN_FLIGHT as usize + 4;
    let mut left_half_corners = corner_bytes();
    left_half_corners.resize(past_what_a_refill_stages, 0);
    let vertex_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &left_half_corners,
        vec![EscalateGeometryBufferUsage::Vertex],
    );
    let index_buffer = create_geometry_buffer_or_panic(
        &sandbox,
        &registry,
        &index_bytes(&LEFT_HALF_QUAD_INDICES),
        vec![EscalateGeometryBufferUsage::Index],
    );
    let Some(sampled) = image_the_helper_holds(&sandbox, &registry, SIDE) else {
        return;
    };
    let Some(drawn_by_the_next_batch) = image_the_helper_holds(&sandbox, &registry, SIDE) else {
        return;
    };
    let pool_key = format!("held-batch-pool-{}", uuid::Uuid::new_v4().simple());
    let drawn = next_node_output_frame(&sandbox, &registry, &pool_key, SIDE)
        .expect("the node output pool's frame");
    let witness_surface_id = format!("held-batch-witness-{}", uuid::Uuid::new_v4().simple());
    let witness = witness_texture(&sandbox, &witness_surface_id);
    expect_ok(
        draw(&sandbox, &registry, draw_into(&seeding_kernel, &sampled)),
        "seeding the sampled texture",
    );
    let seeded_pixel: [u8; 4] =
        every_pixel_of(&sandbox, &texture_of_the_image(&registry, &sampled), SIDE)[..4]
            .try_into()
            .expect("a pixel");
    // Staged now: an acquisition waits for the device to idle, which the held batch keeps it from.
    let mut right_half_corners = bytes_of_the_corners(&RIGHT_HALF_QUAD_CORNERS);
    right_half_corners.resize(past_what_a_refill_stages, 0);
    let refill_staging = staged_in_a_pixel_buffer(&sandbox, &registry, &right_half_corners);

    let mut held_batch = batch_under_test_of(
        "held-batch",
        vec![{
            let mut run = draw_into(&sampling_kernel, &drawn);
            run.bindings = vec![DrawBindingUnderTest {
                element: 0,
                kind: EscalateGraphicsBindingKind::SampledTexture,
                name: "source_image".to_string(),
                surface_uuid: sampled.clone(),
            }];
            with_indexed_geometry(&mut run, &vertex_buffer, &index_buffer, 6);
            run
        }],
    );
    {
        let batch = &mut held_batch;
        batch.copies_after_the_draws.push(CopyUnderTest {
            source_surface_id: drawn.clone(),
            destination_surface_id: witness_surface_id.clone(),
        });
    }
    let held_batch = frame_program_of(held_batch);
    let mut next_batch = draw_into(&red_kernel, &drawn_by_the_next_batch);
    next_batch.vertex_buffers = vec![VertexBufferUnderTest {
        binding: 0,
        offset: "0".to_string(),
        surface_uuid: vertex_buffer.clone(),
    }];
    let refill = EscalateRequest::RefillGeometryBuffer(EscalateRequestRefillGeometryBuffer {
        request_id: "refill-while-the-batch-is-held".to_string(),
        surface_id: vertex_buffer.clone(),
        staging_surface_id: refill_staging.clone(),
        byte_offset: "0".to_string(),
        byte_count: right_half_corners.len().to_string(),
    });

    let device = Arc::clone(&sandbox.host_inner().device().inner);
    let gate =
        Arc::new(HostVulkanTimelineSemaphore::new(device.device(), 0).expect("a host timeline"));
    sandbox
        .host_inner()
        .hold_the_next_pass_list_back_until(Arc::clone(&gate), 1);
    let batches_before = sandbox.host_inner().graphics_batches_submitted();
    let (sandbox, registry) = (&sandbox, &registry);
    let producers_awaiting_their_readers = || {
        sandbox
            .host_inner()
            .slots_outliving_their_producers()
            .producers_awaiting_their_readers()
    };
    std::thread::scope(|scope| {
        // Dropped before the scope joins the threads, a panic included.
        let gpu = GpuLetGoOnDrop::holding_back(&device, &gate);
        let held_batch_thread = scope.spawn(move || answered(sandbox, registry, held_batch));
        wait_for_the_batch_count_to_reach(
            sandbox,
            batches_before + 1,
            "the helper's batch never reached the queue",
        );
        wait_until(
            || !registry.helper_buffers_are_held(),
            "the batch never let go of the geometry buffers after its submit",
        );

        let (refill_answer_sender, refill_answer) = std::sync::mpsc::channel();
        scope.spawn(move || {
            // A test that already failed is no longer listening.
            let _ = refill_answer_sender.send(answered(sandbox, registry, refill));
        });
        wait_until(
            || registry.rewrites_waiting_for_a_submission_reading_the_buffers() >= 1,
            "the refill never went to wait for the submission reading the geometry",
        );
        assert!(
            refill_answer.try_recv().is_err(),
            "the refill landed while the batch reading the geometry was held on the GPU"
        );
        let next_batch_thread = scope.spawn(move || draw(sandbox, registry, next_batch));
        wait_for_the_batch_count_to_reach(
            sandbox,
            batches_before + 2,
            "the helper's next batch never reached the queue while a refill of its geometry \
             waited: the refill waits on the GPU holding the geometry buffers",
        );
        wait_until(
            || !registry.helper_buffers_are_held(),
            "the geometry buffers stay held while the refill waits on the GPU",
        );
        assert!(
            registry.rewrites_waiting_for_a_submission_reading_the_buffers() >= 1,
            "the refill went to wait for the submissions reading the geometry"
        );

        expect_ok(
            answered(
                sandbox,
                registry,
                EscalateRequest::ReleaseHandle(EscalateRequestReleaseHandle {
                    request_id: "release-the-sampled-texture".to_string(),
                    handle_id: sampled.clone(),
                }),
            ),
            "releasing the sampled texture",
        );
        let pool_key = &pool_key;
        let resized =
            scope.spawn(move || next_node_output_frame(sandbox, registry, pool_key, 2 * SIDE));
        wait_until(
            || registry.node_output_pools().has_retiring_slots(),
            "asking for a frame of another size never retired the drawn frame's slot, or freed \
             it while the batch draws into it",
        );
        let torn_down =
            scope.spawn(move || release_everything_a_torn_down_helper_held(sandbox, registry));
        wait_until(
            || producers_awaiting_their_readers() == 1,
            "the teardown did not keep the drawn frame's slot for the batch reading it",
        );
        assert_eq!(
            registry.handle_count(),
            0,
            "the teardown let go of every handle"
        );
        assert_eq!(
            sandbox
                .host_inner()
                .pass_list_holds_awaiting_their_submissions(),
            2,
            "the two batches hold what they read until their submissions complete"
        );
        assert!(
            refill_answer.try_recv().is_err(),
            "the refill landed while the batch reading the geometry was held on the GPU"
        );

        gpu.let_go();
        expect_ok(
            held_batch_thread.join().expect("the held batch's thread"),
            "the held batch",
        );
        expect_ok(
            next_batch_thread.join().expect("the next batch's thread"),
            "the next batch",
        );
        match refill_answer.recv_timeout(A_BATCH_REACHES_THE_QUEUE_WITHIN) {
            Ok(EscalateResponse::Ok(_)) => {}
            other => panic!("the refill did not land once the batches ran: {other:?}"),
        }
        torn_down.join().expect("the teardown's thread");
        let refusal = resized
            .join()
            .expect("the resize's thread")
            .expect_err("a frame asked for across the helper's teardown is refused");
        assert!(refusal.contains("torn down"), "{refusal}");
    });

    assert_eq!(
        sandbox
            .host_inner()
            .pass_list_holds_awaiting_their_submissions(),
        0,
        "the batches let go of what they read once their submissions completed"
    );
    sandbox
        .host_inner()
        .slots_outliving_their_producers()
        .release_each_slot_nobody_holds(sandbox);
    assert_eq!(
        producers_awaiting_their_readers(),
        0,
        "the drawn frame's slot stayed kept after the batches reading it completed"
    );
    let witness_pixels = every_pixel_of(sandbox, witness.texture(), SIDE);
    for (pixel_index, pixel) in witness_pixels.as_chunks::<4>().0.iter().enumerate() {
        let expected = if pixel_index % (SIDE as usize) < (SIDE / 2) as usize {
            seeded_pixel
        } else {
            TRANSPARENT_BLACK_RGBA
        };
        assert_eq!(
            *pixel, expected,
            "pixel {pixel_index}: the batch drew the quad its vertex buffer held before the \
             refill, the left half, sampled from the texture it bound"
        );
    }
    assert_eq!(
        validation_error_count(),
        validation_errors_before,
        "the validation layer reported an error"
    );
}
