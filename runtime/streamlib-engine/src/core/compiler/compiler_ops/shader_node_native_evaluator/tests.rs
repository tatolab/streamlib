// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::compiler::compiler_ops::shader_node_island_program::tests::{
    blur, chain_of, tint,
};
use crate::core::descriptors::{NodeClassImportPath, NodeClassShortName};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use streamlib_ipc_types::ImageFrameH273Color;

const SIDE: u32 = 16;

/// What a tint by half into a blur, stored between the two, draws of a picture whose every
/// pixel is `pixel`: the drawn picture's format and its bytes.
fn a_tint_by_half_into_a_blur_drawn_over(
    gpu: &GpuContext,
    format: TextureFormat,
    pixel: &[u8],
) -> (TextureFormat, Vec<u8>) {
    let mut source_pool = gpu.create_node_output_pixel_buffer_pool_for_a_native_node("source");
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

    let island = chain_of(vec![("tint", tint()), ("blur", blur())]);
    let mut evaluator = ShaderNodeNativeEvaluator {
        node_name: "blur".into(),
        descriptor: NodeDescriptor::new(
            NodeClassShortName::new("blur").unwrap(),
            NodeClassImportPath::new("test_shaders:blur").unwrap(),
            "a shader node type for a test",
        ),
        fused_group: None,
        island_handed_over: None,
        output_writer: None,
        input_mailboxes: None,
        output_pixel_buffer_pool: Some(
            gpu.create_node_output_pixel_buffer_pool_for_a_native_node("blur"),
        ),
        stored_pixel_buffer_pool_by_member: HashMap::new(),
        kernels_by_slang_source: HashMap::new(),
        newest_image_frame_by_input_port: HashMap::from([(
            island.the_input_port_each_evaluation_waits_on().to_string(),
            ImageFrameTakenAtAnInputPort {
                image: ImageFrameDescriptorBody {
                    slot: source.gpu_pool_slot_frame.expect("a leased slot"),
                    width: SIDE,
                    height: SIDE,
                    format: format as u32,
                    color: ImageFrameH273Color::UNSPECIFIED,
                    color_space: 0,
                },
                timestamp_ns: 0,
                group_boundary: MessageGroupBoundary::StartsGroup,
            },
        )]),
        numbers_by_input_port: the_numbers_each_input_port_of_an_island_reads(&island, |_| None),
        island,
        first_frame_timestamp_ns: None,
        refusal_last_logged: None,
    };
    let drawn = evaluator
        .draw_the_newest_frames(gpu)
        .expect("the chain draws")
        .expect("a frame has arrived");
    assert_eq!(evaluator.stored_pixel_buffer_pool_by_member.len(), 1);
    let pixel_buffer = &drawn.output_frame.pixel_buffer;
    // SAFETY: the plane is mapped for as long as `drawn` holds the pixel buffer, and the
    // evaluation has finished writing it.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            pixel_buffer.plane_base_address(0),
            pixel_buffer.plane_size(0) as usize,
        )
    };
    (drawn.format, bytes.to_vec())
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
            TextureFormat::Rgba16Float,
            half_the_light.as_flattened().repeat((SIDE * SIDE) as usize)
        )
    );
    assert_eq!(
        a_tint_by_half_into_a_blur_drawn_over(&gpu, TextureFormat::Rgba8Unorm, &[200, 100, 0, 255]),
        (
            TextureFormat::Rgba8Unorm,
            [100, 50, 0, 255].repeat((SIDE * SIDE) as usize)
        )
    );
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
