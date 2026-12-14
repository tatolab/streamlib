// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A texture with a mip chain through the ops a helper sends: acquired with a
//! level count, level 0 drawn, the chain filled, a level drawn alone, and a
//! kernel sampling it through the sampler the helper chose.

use super::*;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestAcquireTexture, EscalateRequestFillMipChain, EscalateRequestKernelSampler,
    EscalateRequestKernelSamplerAddress, EscalateRequestKernelSamplerFilter,
    EscalateRequestKernelSamplerMipmap,
};

const FLOOR_SIDE: u32 = 256;
const CHECKERBOARD_SIDE: u32 = 256;

/// The floor rows close to the horizon, where a texel is far smaller than a
/// pixel.
const FAR_FLOOR_ROWS: std::ops::RangeInclusive<u32> = 66..=96;

/// 1-texel checks of black and white, from the pixel's own position.
const CHECKERBOARD_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    uint2 texel = uint2(fragment_position.xy);
    float shade = ((texel.x + texel.y) & 1u) == 0u ? 0.0 : 1.0;
    return float4(shade, shade, shade, 1.0);
}
";

/// A floor seen from one unit above it, looking along it, in a 256x256
/// target: the horizon crosses row 64 and the rows below it are the floor,
/// tiled with the bound texture once per unit and sampled with implicit
/// derivatives, so the sampler picks the level and the anisotropy from each
/// pixel's footprint.
const GRAZING_FLOOR_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D floor_texture;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    float2 ndc = fragment_position.xy / 128.0 - 1.0;
    float3 view_ray = float3(ndc.x, -ndc.y - 0.5, 1.0);
    if (view_ray.y >= -0.001) {
        return float4(0.0, 0.0, 0.0, 1.0);
    }
    float distance_along_the_ray = 1.0 / -view_ray.y;
    float2 floor_point = view_ray.xz * distance_along_the_ray;
    return floor_texture.Sample(floor_point);
}
";

/// Every pixel the bound texture's center, read from the level the push
/// constant names alone.
const SAMPLE_A_CHOSEN_LEVEL_FRAGMENT_SLANG: &str = "\
[[vk::binding(0, 0)]] Sampler2D chain;
struct ChosenLevel {
    float level;
};
[[vk::push_constant]] ConstantBuffer<ChosenLevel> chosen;
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return chain.SampleLevel(float2(0.5, 0.5), chosen.level);
}
";

/// Every pixel a quarter gray.
const QUARTER_GRAY_FRAGMENT_SLANG: &str = "\
float4 main(float4 fragment_position : SV_Position) : SV_Target {
    return float4(0.25, 0.25, 0.25, 1.0);
}
";

/// A `side`² RGBA8 texture with `mip_level_count` levels, acquired the way a
/// helper acquires one, answered with its id.
fn acquired_with_levels(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    side: u32,
    mip_level_count: u32,
) -> String {
    match answered(
        sandbox,
        registry,
        EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
            depth: None,
            request_id: "acquire-chain".to_string(),
            width: side,
            height: side,
            format: "rgba8_unorm".to_string(),
            mip_level_count: Some(mip_level_count),
            texture_shape: None,
            node_output_pool: None,
            usage: vec![
                "texture_binding".to_string(),
                "render_attachment".to_string(),
            ],
        }),
    ) {
        EscalateResponse::Ok(ok) => ok.handle_id,
        other => panic!("acquiring a texture with {mip_level_count} levels failed: {other:?}"),
    }
}

fn fill_mip_chain(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    surface_id: &str,
) -> EscalateResponse {
    answered(
        sandbox,
        registry,
        EscalateRequest::FillMipChain(EscalateRequestFillMipChain {
            request_id: "fill".to_string(),
            surface_id: surface_id.to_string(),
        }),
    )
}

/// A full-screen kernel over `fragment_source` sampling through `samplers`.
fn full_screen_kernel(
    sandbox: &GpuContextLimitedAccess,
    registry: &EscalateHandleRegistry,
    label: &str,
    fragment_source: &str,
    push_constant_size: u32,
    samplers: Vec<EscalateRequestKernelSampler>,
) -> String {
    let mut req = register_from_slang(label, fragment_source);
    req.push_constant_size = push_constant_size;
    req.push_constant_stages = if push_constant_size > 0 { 2 } else { 0 };
    req.samplers = samplers;
    register_graphics_kernel_or_panic(sandbox, registry, req).handle_id
}

/// Trilinear, tiled, filtering anisotropically with `anisotropy` samples, or
/// from level 0 alone when `mipmap` says so.
fn floor_sampler(
    mipmap: EscalateRequestKernelSamplerMipmap,
    anisotropy: u32,
) -> EscalateRequestKernelSampler {
    EscalateRequestKernelSampler {
        name: "floor_texture".to_string(),
        filter: EscalateRequestKernelSamplerFilter::Linear,
        mipmap,
        address: EscalateRequestKernelSamplerAddress::Repeat,
        anisotropy,
    }
}

/// The most anisotropic filtering the device serves, as the wire counts it;
/// the rig is asserted to serve some.
fn the_most_anisotropy_the_device_serves(sandbox: &GpuContextLimitedAccess) -> u32 {
    let limit = sandbox
        .escalate(|full| Ok(full.host_vulkan_device_arc()?.sampler_anisotropy_limit()))
        .expect("the device answers its anisotropy limit");
    [16, 8, 4, 2]
        .into_iter()
        .find(|samples| *samples <= limit)
        .expect("the rig must serve anisotropic filtering")
}

/// A `side`² RGBA8 target a draw renders into and a readback reads,
/// registered as `surface_id`.
fn registered_target(
    sandbox: &GpuContextLimitedAccess,
    surface_id: &str,
    side: u32,
) -> crate::core::context::PooledTextureHandle {
    sandbox
        .escalate(|full| {
            let target = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(side, side, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC),
            )?;
            full.register_texture(surface_id, target.texture().clone());
            Ok(target)
        })
        .expect("a color target")
}

/// One draw of a full-screen kernel into one level of a target.
struct LevelDraw<'a> {
    kernel_id: &'a str,
    target: &'a str,
    mip_level: u32,
    /// The drawn level's side.
    extent: u32,
    /// The binding name and the surface it samples, when the kernel samples.
    sampled: Option<(&'a str, &'a str)>,
    push_constants_hex: String,
}

impl<'a> LevelDraw<'a> {
    fn of(kernel_id: &'a str, target: &'a str, mip_level: u32, extent: u32) -> Self {
        Self {
            kernel_id,
            target,
            mip_level,
            extent,
            sampled: None,
            push_constants_hex: String::new(),
        }
    }

    fn sampling(mut self, binding_name: &'a str, surface_id: &'a str) -> Self {
        self.sampled = Some((binding_name, surface_id));
        self
    }

    fn pushing(mut self, push_constants: &[u8]) -> Self {
        self.push_constants_hex = hex_of(push_constants);
        self
    }

    fn drawn(
        self,
        sandbox: &GpuContextLimitedAccess,
        registry: &EscalateHandleRegistry,
    ) -> EscalateResponse {
        let mut run = make_run_req("draw", self.kernel_id, self.target);
        run.extent_width = self.extent;
        run.extent_height = self.extent;
        run.color_target_mip_levels = vec![self.mip_level];
        run.push_constants_hex = self.push_constants_hex;
        if let Some((binding_name, surface_id)) = self.sampled {
            run.bindings = vec![EscalateRequestRunGraphicsDrawBinding {
                element: 0,
                kind: EscalateGraphicsBindingKind::SampledTexture,
                name: binding_name.to_string(),
                surface_uuid: surface_id.to_string(),
            }];
        }
        draw(sandbox, registry, run)
    }
}

fn succeeded(response: EscalateResponse, what: &str) {
    if let EscalateResponse::Err(err) = response {
        panic!("{what} failed: {}", err.message);
    }
}

/// The mean and standard deviation of the red channel along `row` of a
/// [`FLOOR_SIDE`]-wide RGBA8 image.
fn red_mean_and_deviation_of_row(pixels: &[u8], row: u32) -> (f64, f64) {
    let reds: Vec<f64> = (0..FLOOR_SIDE)
        .map(|x| f64::from(pixels[((row * FLOOR_SIDE + x) * 4) as usize]))
        .collect();
    let mean = reds.iter().sum::<f64>() / reds.len() as f64;
    let variance = reds.iter().map(|red| (red - mean).powi(2)).sum::<f64>() / reds.len() as f64;
    (mean, variance.sqrt())
}

/// A checkerboard drawn into level 0 of a texture a helper acquired with a
/// full chain, the chain filled by the op, and a floor at a grazing angle
/// sampling it through the trilinear anisotropic sampler the helper chose:
/// the far rows are an even gray, where level 0 alone aliases into noise.
#[test]
fn a_helper_drawn_checkerboard_floor_comes_out_an_even_gray_far_away_through_its_chain() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_helper_drawn_checkerboard_floor: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let full_chain =
        crate::core::rhi::full_mip_chain_level_count(CHECKERBOARD_SIDE, CHECKERBOARD_SIDE);
    let checkerboard = acquired_with_levels(&sandbox, &registry, CHECKERBOARD_SIDE, full_chain);
    let checks = full_screen_kernel(
        &sandbox,
        &registry,
        "checkerboard",
        CHECKERBOARD_FRAGMENT_SLANG,
        0,
        Vec::new(),
    );
    succeeded(
        LevelDraw::of(&checks, &checkerboard, 0, CHECKERBOARD_SIDE).drawn(&sandbox, &registry),
        "drawing the checkerboard into level 0",
    );
    succeeded(
        fill_mip_chain(&sandbox, &registry, &checkerboard),
        "filling the chain",
    );

    let anisotropy = the_most_anisotropy_the_device_serves(&sandbox);
    let floor_through = |label: &str, mipmap: EscalateRequestKernelSamplerMipmap| {
        let kernel = full_screen_kernel(
            &sandbox,
            &registry,
            label,
            GRAZING_FLOOR_FRAGMENT_SLANG,
            0,
            vec![floor_sampler(mipmap, anisotropy)],
        );
        let target_id = format!("{label}-target");
        let target = registered_target(&sandbox, &target_id, FLOOR_SIDE);
        succeeded(
            LevelDraw::of(&kernel, &target_id, 0, FLOOR_SIDE)
                .sampling("floor_texture", &checkerboard)
                .drawn(&sandbox, &registry),
            "drawing the floor",
        );
        every_pixel_of(&sandbox, target.texture(), FLOOR_SIDE)
    };

    let filtered = floor_through(
        "floor-through-the-chain",
        EscalateRequestKernelSamplerMipmap::Linear,
    );
    for row in FAR_FLOOR_ROWS {
        let (mean, deviation) = red_mean_and_deviation_of_row(&filtered, row);
        assert!(
            deviation < 3.0,
            "far floor row {row} through the chain must be an even gray, but its red channel \
             deviates by {deviation:.2}"
        );
        assert!(
            (mean - 127.5).abs() < 8.0,
            "far floor row {row} through the chain must be halfway between the checks, but its \
             mean red is {mean:.2}"
        );
    }

    let aliased = floor_through(
        "floor-from-level-zero",
        EscalateRequestKernelSamplerMipmap::BaseLevelOnly,
    );
    let mean_deviation_of = |pixels: &[u8]| {
        FAR_FLOOR_ROWS
            .map(|row| red_mean_and_deviation_of_row(pixels, row).1)
            .sum::<f64>()
            / FAR_FLOOR_ROWS.clone().count() as f64
    };
    let aliased_deviation = mean_deviation_of(&aliased);
    let filtered_deviation = mean_deviation_of(&filtered);
    assert!(
        aliased_deviation > 6.0 && aliased_deviation > 4.0 * filtered_deviation.max(0.5),
        "the far rows read from level 0 alone must alias into noise, but their red channel \
         deviates by {aliased_deviation:.2} on average (through the chain: \
         {filtered_deviation:.2})"
    );
}

/// A draw into one level of a chain changes that level alone: the filled
/// level below it keeps its gray, and the level drawn reads back the draw's
/// color.
#[test]
fn a_helper_draws_into_one_level_and_the_filled_levels_around_it_keep_theirs() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_helper_draws_into_one_level: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let chain = acquired_with_levels(&sandbox, &registry, 64, 7);
    let checks = full_screen_kernel(
        &sandbox,
        &registry,
        "checkerboard",
        CHECKERBOARD_FRAGMENT_SLANG,
        0,
        Vec::new(),
    );
    succeeded(
        LevelDraw::of(&checks, &chain, 0, 64).drawn(&sandbox, &registry),
        "drawing the checkerboard into level 0",
    );
    succeeded(
        fill_mip_chain(&sandbox, &registry, &chain),
        "filling the chain",
    );
    let quarter_gray = full_screen_kernel(
        &sandbox,
        &registry,
        "quarter-gray",
        QUARTER_GRAY_FRAGMENT_SLANG,
        0,
        Vec::new(),
    );
    succeeded(
        LevelDraw::of(&quarter_gray, &chain, 3, 8).drawn(&sandbox, &registry),
        "drawing into level 3",
    );

    let sample_level = full_screen_kernel(
        &sandbox,
        &registry,
        "sample-a-level",
        SAMPLE_A_CHOSEN_LEVEL_FRAGMENT_SLANG,
        4,
        vec![EscalateRequestKernelSampler {
            name: "chain".to_string(),
            filter: EscalateRequestKernelSamplerFilter::Nearest,
            mipmap: EscalateRequestKernelSamplerMipmap::Nearest,
            address: EscalateRequestKernelSamplerAddress::ClampToEdge,
            anisotropy: 1,
        }],
    );
    let red_of_level = |level: u32| {
        let target_id = format!("level-{level}-sample");
        let target = registered_target(&sandbox, &target_id, 4);
        succeeded(
            LevelDraw::of(&sample_level, &target_id, 0, 4)
                .sampling("chain", &chain)
                .pushing(&(level as f32).to_le_bytes())
                .drawn(&sandbox, &registry),
            "sampling a level",
        );
        every_pixel_of(&sandbox, target.texture(), 4)[0]
    };
    let quarter = red_of_level(3);
    assert!(
        quarter.abs_diff(64) <= 2,
        "level 3 must read back the quarter gray drawn into it, but reads {quarter}"
    );
    for level in [2, 4] {
        let red = red_of_level(level);
        assert!(
            red.abs_diff(128) <= 3,
            "level {level} must keep the gray the fill left, but reads {red}"
        );
    }
}

/// A fill names what it cannot fill by name: a texture of one level, and a
/// chain nothing has drawn into yet; and a chain from a node output pool, a
/// level count of 0, a sampler for a binding the shaders lack and an
/// anisotropy the wire does not count are refused.
#[test]
fn a_fill_or_a_sampler_or_a_chain_that_cannot_be_is_refused_by_name() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_fill_or_a_sampler_that_cannot_be: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();

    let one_level = acquired_with_levels(&sandbox, &registry, 64, 1);
    let refusal = refusal_message(fill_mip_chain(&sandbox, &registry, &one_level));
    assert!(refusal.contains("has one mip level"), "{refusal}");

    let never_drawn = acquired_with_levels(&sandbox, &registry, 64, 7);
    let refusal = refusal_message(fill_mip_chain(&sandbox, &registry, &never_drawn));
    assert!(refusal.contains("never been written"), "{refusal}");

    let checks = full_screen_kernel(
        &sandbox,
        &registry,
        "checkerboard-refusals",
        CHECKERBOARD_FRAGMENT_SLANG,
        0,
        Vec::new(),
    );
    let mut levels_for_two_targets = make_run_req("draw", &checks, &never_drawn);
    levels_for_two_targets.extent_width = 8;
    levels_for_two_targets.extent_height = 8;
    levels_for_two_targets.color_target_mip_levels = vec![3, 0];
    let refusal = refusal_message(draw(&sandbox, &registry, levels_for_two_targets));
    assert!(refusal.contains("color_target_mip_levels"), "{refusal}");

    let acquire = |mip_level_count: u32, from_a_pool: bool| {
        answered(
            &sandbox,
            &registry,
            EscalateRequest::AcquireTexture(EscalateRequestAcquireTexture {
                depth: None,
                request_id: "acquire-refused".to_string(),
                width: 64,
                height: 64,
                format: "rgba8_unorm".to_string(),
                mip_level_count: Some(mip_level_count),
                texture_shape: None,
                node_output_pool: from_a_pool.then(|| {
                    crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::EscalateRequestNodeOutputPool {
                        pool_key: "chained-pool".to_string(),
                        rotation_depth: 2,
                    }
                }),
                usage: vec!["texture_binding".to_string()],
            }),
        )
    };
    let refusal = refusal_message(acquire(7, true));
    assert!(refusal.contains("not a node output pool"), "{refusal}");
    let refusal = refusal_message(acquire(0, false));
    assert!(refusal.contains("mip_level_count is 0"), "{refusal}");
    let refusal = refusal_message(acquire(8, false));
    assert!(refusal.contains("at most 7 mip levels"), "{refusal}");

    let register_with_sampler = |sampler: EscalateRequestKernelSampler| {
        let mut req = register_from_slang("refused-sampler", GRAZING_FLOOR_FRAGMENT_SLANG);
        req.samplers = vec![sampler];
        answered(
            &sandbox,
            &registry,
            EscalateRequest::RegisterGraphicsKernel(req),
        )
    };
    let mut for_a_missing_binding = floor_sampler(EscalateRequestKernelSamplerMipmap::Linear, 1);
    for_a_missing_binding.name = "no_such_binding".to_string();
    let refusal = refusal_message(register_with_sampler(for_a_missing_binding));
    assert!(
        refusal.contains("`no_such_binding`, which its shaders do not declare"),
        "{refusal}"
    );
    let refusal = refusal_message(register_with_sampler(floor_sampler(
        EscalateRequestKernelSamplerMipmap::Linear,
        3,
    )));
    assert!(refusal.contains("anisotropy 3"), "{refusal}");

    let mut chosen_twice = register_from_slang("sampler-twice", GRAZING_FLOOR_FRAGMENT_SLANG);
    chosen_twice.samplers = vec![
        floor_sampler(EscalateRequestKernelSamplerMipmap::Linear, 1),
        floor_sampler(EscalateRequestKernelSamplerMipmap::Nearest, 1),
    ];
    let refusal = refusal_message(answered(
        &sandbox,
        &registry,
        EscalateRequest::RegisterGraphicsKernel(chosen_twice),
    ));
    assert!(
        refusal.contains("sampler for binding `floor_texture` twice"),
        "{refusal}"
    );
}

/// A color target's mip level or array layer of `u32::MAX`, which no texture
/// holds and one past which no count reaches, is refused by name.
#[test]
fn a_target_level_or_layer_of_the_largest_u32_is_refused_by_name() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_target_level_or_layer_of_the_largest_u32: no GPU — skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let chain = acquired_with_levels(&sandbox, &registry, 64, 7);
    let checks = full_screen_kernel(
        &sandbox,
        &registry,
        "checkerboard-largest-u32",
        CHECKERBOARD_FRAGMENT_SLANG,
        0,
        Vec::new(),
    );
    let refused_naming = |field: &str, set: fn(&mut EscalateRequestRunGraphicsDraw)| {
        let mut run = make_run_req("draw", &checks, &chain);
        run.extent_width = 8;
        run.extent_height = 8;
        set(&mut run);
        let refusal = refusal_message(draw(&sandbox, &registry, run));
        assert!(
            refusal.contains(&format!("{field} names {} for color target 0", u32::MAX)),
            "{refusal}"
        );
    };
    refused_naming("color_target_mip_levels", |run| {
        run.color_target_mip_levels = vec![u32::MAX];
    });
    refused_naming("color_target_array_layers", |run| {
        run.color_target_array_layers = vec![u32::MAX];
    });
}
