// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A block-compressed texture: acquired with a whole mip chain, every level
//! filled from one pixel buffer of blocks, and sampled level by level.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate::pass_lists::one_pass_lists_for_tests::{
    a_copy_of, a_mip_chain_fill_of,
};
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestAcquireTexture;

/// A chain of 20x12, 10x6, 5x3, 2x1 and 1x1 pixels, which is 5x3, 3x2, 2x1,
/// 1x1 and 1x1 blocks: 25 of them, a picture of blocks 5 across and 5 down.
const WIDTH: u32 = 20;
const HEIGHT: u32 = 12;
const LEVELS: u32 = 5;
const BLOCKS_ACROSS: u32 = 5;
const BLOCKS_DOWN: u32 = 5;

/// Reads the first pixel of the block whose place in the picture of blocks the
/// pixel drawn has.
const READ_EACH_BLOCK_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D sampled;
static const int first_block[5] = { 0, 15, 21, 23, 24 };
static const int blocks_across[5] = { 5, 3, 2, 1, 1 };
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    int block = int(fragment_position.y) * 5 + int(fragment_position.x);
    int level = 0;
    while (level < 4 && block >= first_block[level + 1]) {
        level += 1;
    }
    int within = block - first_block[level];
    int2 at = int2(within % blocks_across[level], within / blocks_across[level]) * 4;
    return sampled.Load(int3(at, level));
}
";

/// The shade of the block at `index`, different for every block.
fn shade_of(index: u32) -> u8 {
    (index * 8) as u8
}

/// A BC7 block of one color, red `shade` and opaque to within a step: mode 6,
/// whose two endpoints hold seven bits a channel and every index is 0.
fn one_red_bc7_block(shade: u8) -> [u8; 16] {
    const MODE_6: u128 = 1 << 6;
    let red = u128::from(shade >> 1);
    let alpha = 127;
    (MODE_6 | red << 7 | red << 14 | alpha << 49 | alpha << 56).to_le_bytes()
}

/// A BC5 block of `red` and `green`, each channel's first endpoint at every
/// pixel.
fn one_bc5_block(red: u8, green: u8) -> [u8; 16] {
    let mut block = [0; 16];
    block[0] = red;
    block[8] = green;
    block
}

fn acquire(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    format: TextureFormat,
    usage: &[&str],
) -> EscalateResponse {
    answered(
        sandbox,
        registry,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            request_id: "acquire-blocks".to_string(),
            width: WIDTH,
            height: HEIGHT,
            format: format.wire_name().to_string(),
            mip_level_count: Some(LEVELS),
            texture_shape: None,
            node_output_pool: None,
            copied_into_by_a_frame_program: false,
            stays_in_the_node: false,
            usage: usage.iter().map(|usage| usage.to_string()).collect(),
        }),
    )
}

/// The surface id of a `rgba32_float` pixel buffer, whose pixel is a block,
/// holding `blocks`.
fn a_pixel_buffer_of_blocks(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    (blocks_across, blocks_down): (u32, u32),
    blocks: &[[u8; 16]],
) -> String {
    let acquired = answered(
        sandbox,
        registry,
        EscalateRequest::AcquirePixelBuffer(EscalateRequestAcquirePixelBuffer {
            request_id: "acquire-blocks-staging".to_string(),
            format: "rgba32_float".to_string(),
            width: blocks_across,
            height: blocks_down,
        }),
    );
    let EscalateResponse::Ok(acquired) = acquired else {
        panic!("acquiring the pixel buffer of blocks failed: {acquired:?}");
    };
    registry.read_the_one_off_held_under(&acquired.handle_id, |held| {
        let Some(RegisteredHandle::PixelBuffer(staging)) = held else {
            panic!("the blocks are staged in no pixel buffer");
        };
        staging
            .write_this_plane_from(0, blocks.as_flattened())
            .expect("the pixel buffer takes the blocks");
    });
    acquired.handle_id
}

/// Every block of a texture of `format` read back through a draw, once a copy
/// filled it from a pixel buffer of `blocks`.
fn every_block_sampled(format: TextureFormat, blocks: &[[u8; 16]]) -> Option<Vec<[u8; 4]>> {
    let sandbox = make_gpu_sandbox_if_available()?;
    let registry = EscalateHandleRegistry::new();
    let texture = match acquire(&sandbox, &registry, format, &["texture_binding"]) {
        EscalateResponse::Ok(acquired) => acquired.handle_id,
        refused => {
            println!("a_block_compressed_texture: {refused:?} — skipping");
            return None;
        }
    };
    let staging =
        a_pixel_buffer_of_blocks(&sandbox, &registry, (BLOCKS_ACROSS, BLOCKS_DOWN), blocks);
    let copied = answered(&sandbox, &registry, a_copy_of("fill", &staging, &texture));
    assert!(
        matches!(copied, EscalateResponse::Ok(_)),
        "filling the texture failed: {copied:?}"
    );

    let kernel = register_graphics_kernel_or_panic(
        &sandbox,
        &registry,
        register_from_slang("read-each-block", READ_EACH_BLOCK_FRAGMENT_SLANG),
    )
    .handle_id;
    let (target, _depth_target) = registered_color_and_depth_targets(
        &sandbox,
        "blocks-read",
        "blocks-read-depth",
        BLOCKS_ACROSS,
        BLOCKS_DOWN,
    );
    let mut run = make_run_req("read", &kernel, "blocks-read");
    run.bindings = vec![DrawBindingUnderTest {
        element: 0,
        kind: EscalateGraphicsBindingKind::SampledTexture,
        name: "sampled".to_string(),
        surface_uuid: texture,
    }];
    run.extent_width = BLOCKS_ACROSS;
    run.extent_height = BLOCKS_DOWN;
    let response = draw(&sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "sampling the texture failed: {response:?}"
    );
    Some(
        every_pixel_of(&sandbox, target.texture(), BLOCKS_ACROSS)
            .as_chunks::<4>()
            .0
            .to_vec(),
    )
}

#[test]
fn one_copy_fills_every_level_of_a_bc7_texture() {
    let indices = 0..BLOCKS_ACROSS * BLOCKS_DOWN;
    let blocks: Vec<_> = indices
        .clone()
        .map(|index| one_red_bc7_block(shade_of(index)))
        .collect();
    let Some(sampled) = every_block_sampled(TextureFormat::Bc7Unorm, &blocks) else {
        return;
    };
    let expected: Vec<_> = indices.map(|index| [shade_of(index), 0, 0, 254]).collect();
    assert_eq!(sampled, expected);
}

#[test]
fn one_copy_fills_every_level_of_a_bc5_texture() {
    let indices = 0..BLOCKS_ACROSS * BLOCKS_DOWN;
    let blocks: Vec<_> = indices
        .clone()
        .map(|index| one_bc5_block(shade_of(index), 255 - shade_of(index)))
        .collect();
    let Some(sampled) = every_block_sampled(TextureFormat::Bc5Unorm, &blocks) else {
        return;
    };
    let expected: Vec<_> = indices
        .map(|index| [shade_of(index), 255 - shade_of(index), 0, 255])
        .collect();
    assert_eq!(sampled, expected);
}

#[test]
fn a_block_compressed_texture_is_drawn_into_by_nothing_and_filled_only_by_its_blocks() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_block_compressed_texture_is_drawn_into_by_nothing: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    for usage in ["render_attachment", "storage_binding"] {
        let refusal = refusal_message(acquire(
            &sandbox,
            &registry,
            TextureFormat::Bc7Unorm,
            &["texture_binding", usage],
        ));
        assert!(
            refusal.contains("bc7_unorm is block-compressed"),
            "{refusal}"
        );
    }
    let EscalateResponse::Ok(acquired) = acquire(
        &sandbox,
        &registry,
        TextureFormat::Bc7Unorm,
        &["texture_binding"],
    ) else {
        println!("a_block_compressed_texture_is_drawn_into_by_nothing: no BC7 — skipping the rest");
        return;
    };

    let one_row_short = a_pixel_buffer_of_blocks(
        &sandbox,
        &registry,
        (BLOCKS_ACROSS, BLOCKS_DOWN - 1),
        &[[0; 16]; (BLOCKS_ACROSS * (BLOCKS_DOWN - 1)) as usize],
    );
    let refusal = refusal_message(answered(
        &sandbox,
        &registry,
        a_copy_of("short", &one_row_short, &acquired.handle_id),
    ));
    assert!(
        refusal.contains("extent mismatch") && refusal.contains("5x4"),
        "{refusal}"
    );

    let all_of_it = a_pixel_buffer_of_blocks(
        &sandbox,
        &registry,
        (BLOCKS_ACROSS, BLOCKS_DOWN),
        &[[0; 16]; (BLOCKS_ACROSS * BLOCKS_DOWN) as usize],
    );
    let copied = answered(
        &sandbox,
        &registry,
        a_copy_of("fill", &all_of_it, &acquired.handle_id),
    );
    assert!(matches!(copied, EscalateResponse::Ok(_)), "{copied:?}");
    let read_back = sandbox.escalate(|full| {
        full.create_texture_readback("blocks", WIDTH, HEIGHT, TextureFormat::Bc7Unorm)
    });
    let refusal = read_back.err().expect("blocks are no pixels").to_string();
    assert!(refusal.contains("no pixels to read back"), "{refusal}");
    let refusal = refusal_message(answered(
        &sandbox,
        &registry,
        a_mip_chain_fill_of("chain", &acquired.handle_id),
    ));
    assert!(refusal.contains("bc7_unorm"), "{refusal}");
}

#[test]
fn every_level_s_blocks_are_copied_out_of_a_texture_as_they_were_copied_in() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("every_level_s_blocks_are_copied_out: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let EscalateResponse::Ok(texture) = acquire(
        &sandbox,
        &registry,
        TextureFormat::Bc7Unorm,
        &["texture_binding"],
    ) else {
        println!("every_level_s_blocks_are_copied_out: no BC7 — skipping");
        return;
    };
    let blocks: Vec<_> = (0..BLOCKS_ACROSS * BLOCKS_DOWN)
        .map(|index| one_red_bc7_block(shade_of(index)))
        .collect();
    let extent = (BLOCKS_ACROSS, BLOCKS_DOWN);
    let copied_in = a_pixel_buffer_of_blocks(&sandbox, &registry, extent, &blocks);
    let landing = vec![[0; 16]; blocks.len()];
    let copied_out = a_pixel_buffer_of_blocks(&sandbox, &registry, extent, &landing);
    for (source, destination) in [
        (&copied_in, &texture.handle_id),
        (&texture.handle_id, &copied_out),
    ] {
        let copied = answered(&sandbox, &registry, a_copy_of("copy", source, destination));
        assert!(matches!(copied, EscalateResponse::Ok(_)), "{copied:?}");
    }
    sandbox
        .escalate(|full| full.wait_device_idle())
        .expect("the copies are done");
    registry.read_the_one_off_held_under(&copied_out, |held| {
        let Some(RegisteredHandle::PixelBuffer(landed)) = held else {
            panic!("the blocks landed in no pixel buffer");
        };
        // SAFETY: the plane is mapped for the host, and the GPU is done with it.
        let bytes = unsafe {
            std::slice::from_raw_parts(landed.plane_base_address(0), landed.plane_size(0) as usize)
        };
        assert_eq!(bytes, blocks.as_flattened());
    });
}
