// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A binding the shaders declare as an array of textures: each element is
//! supplied as its own entry naming it, a fragment reads the element its own
//! index picks, an element a run leaves out reads element 0's texture, and a
//! run that names an element past the array, or one twice, is refused before
//! anything is submitted.

use super::*;

/// Reads `textures[i]` with `i` from the fragment's column: the left third of
/// a 48-pixel-wide target reads element 0, the middle third element 1, the
/// right third element 2.
const READ_THE_ELEMENT_OF_ITS_COLUMN_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D textures[3];
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    uint element = min(uint(fragment_position.x) * 3u / 48u, 2u);
    return textures[NonUniformResourceIndex(element)].Load(int3(0, 0, 0));
}
";

/// The colour each element's texture is filled with.
const ELEMENT_RGBA: [[u8; 4]; 3] = [[200, 10, 10, 255], [10, 200, 10, 255], [10, 10, 200, 255]];

/// The side of the target, and of each element's texture.
const SIDE: u32 = 48;

/// Three textures each filled with its element's colour, registered as
/// `element-<n>`, and a colour target registered as `array-target`; held so no
/// slot is recycled under its registration.
fn three_filled_textures_and_a_target(
    sandbox: &GpuContextLimitedAccess,
) -> Vec<crate::core::context::PooledTextureHandle> {
    sandbox
        .escalate(|full| {
            let mut held = Vec::new();
            for (element, rgba) in ELEMENT_RGBA.iter().enumerate() {
                let surface_id = format!("element-{element}");
                let texture = full.host_inner().acquire_texture(
                    &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                        .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST),
                )?;
                full.register_texture(&surface_id, texture.texture().clone());
                let (_pool_id, filled) =
                    full.acquire_pixel_buffer(SIDE, SIDE, PixelFormat::Rgba32)?;
                let plane = filled.buffer_ref().plane_base_address(0);
                unsafe {
                    for pixel in 0..(SIDE * SIDE) as usize {
                        std::ptr::copy_nonoverlapping(rgba.as_ptr(), plane.add(pixel * 4), 4);
                    }
                }
                full.copy_pixel_buffer_to_texture(
                    &filled,
                    texture.texture(),
                    &surface_id,
                    SIDE,
                    SIDE,
                )?;
                held.push(texture);
            }
            let target = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture("array-target", target.texture().clone());
            held.push(target);
            Ok(held)
        })
        .expect("three filled textures and a colour target")
}

/// The draw's entries for `textures`, one per element in `elements`, each
/// bound to `element-<n>`.
fn entries_for(elements: &[u32]) -> Vec<EscalateRequestRunGraphicsDrawBinding> {
    elements
        .iter()
        .map(|&element| EscalateRequestRunGraphicsDrawBinding {
            element,
            kind: EscalateGraphicsBindingKind::SampledTexture,
            name: "textures".to_string(),
            surface_uuid: format!("element-{}", element.min(2)),
        })
        .collect()
}

fn the_array_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
) -> String {
    register_graphics_kernel_or_panic(
        sandbox,
        registry,
        register_from_slang("reg-array", READ_THE_ELEMENT_OF_ITS_COLUMN_FRAGMENT_SLANG),
    )
    .handle_id
}

#[test]
fn each_fragment_reads_the_element_of_a_texture_array_its_index_picks() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("each_fragment_reads_the_element_of_a_texture_array: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = the_array_kernel(&sandbox, &registry);
    let held = three_filled_textures_and_a_target(&sandbox);

    let mut run = make_run_req("run-array", &kernel_id, "array-target");
    run.bindings = entries_for(&[2, 0, 1]);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    let response = draw(&sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the draw failed: {response:?}"
    );

    let rendered = every_pixel_of(&sandbox, held[3].texture(), SIDE);
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        let column = pixel_index as u32 % SIDE;
        let element = (column * 3 / SIDE) as usize;
        assert_eq!(
            *pixel, ELEMENT_RGBA[element],
            "pixel {pixel_index}, in column {column}, must read element {element}'s texture"
        );
    }
    drop(held);
}

#[test]
fn an_element_of_a_texture_array_a_draw_leaves_out_reads_element_0() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("an_element_a_draw_leaves_out_reads_element_0: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = the_array_kernel(&sandbox, &registry);
    let held = three_filled_textures_and_a_target(&sandbox);

    let mut run = make_run_req("run-array-short", &kernel_id, "array-target");
    run.bindings = entries_for(&[0, 1]);
    run.extent_width = SIDE;
    run.extent_height = SIDE;
    let response = draw(&sandbox, &registry, run);
    assert!(
        matches!(response, EscalateResponse::Ok(_)),
        "the draw failed: {response:?}"
    );

    let rendered = every_pixel_of(&sandbox, held[3].texture(), SIDE);
    for (pixel_index, pixel) in rendered.as_chunks::<4>().0.iter().enumerate() {
        let column = pixel_index as u32 % SIDE;
        let read = match column * 3 / SIDE {
            1 => 1,
            // Element 2 was left out, so it reads element 0's texture.
            _ => 0,
        };
        assert_eq!(
            *pixel, ELEMENT_RGBA[read],
            "pixel {pixel_index}, in column {column}, must read element {read}'s texture"
        );
    }
    drop(held);
}

#[test]
fn a_draw_that_names_an_element_past_a_texture_array_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_that_names_an_element_past_the_array: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = the_array_kernel(&sandbox, &registry);
    let held = three_filled_textures_and_a_target(&sandbox);

    let mut run = make_run_req("run-array-long", &kernel_id, "array-target");
    run.bindings = entries_for(&[0, 1, 2, 3]);
    let refusal = refusal_message(draw(&sandbox, &registry, run));
    assert!(
        refusal.contains("binding `textures` holds 3 resources, so it has no element 3"),
        "the refusal must name the element past the array: {refusal}"
    );
    drop(held);
}

#[test]
fn a_draw_that_names_one_element_of_a_texture_array_twice_is_refused() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_that_names_one_element_twice: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_id = the_array_kernel(&sandbox, &registry);
    let held = three_filled_textures_and_a_target(&sandbox);

    let mut run = make_run_req("run-array-twice", &kernel_id, "array-target");
    run.bindings = entries_for(&[0, 1, 2, 1]);
    let refusal = refusal_message(draw(&sandbox, &registry, run));
    assert!(
        refusal.contains("element 1 of binding `textures` was supplied twice"),
        "the refusal must name the element supplied twice: {refusal}"
    );
    drop(held);
}
