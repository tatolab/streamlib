// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list lowered on a device: the passes lowering refuses by name, and
//! how a color target starts.

use super::*;
use crate::core::context::TextureAccessLeft;
use crate::core::rhi::TextureDescriptor;

/// A texture of one level holds no chain below it to fill.
///
/// Mental-revert: lowering the fill of a one-level texture records a blit
/// into a level the texture does not hold.
#[test]
fn a_mip_chain_fill_of_a_texture_of_one_level_is_refused_by_name() {
    let Some(gpu) = a_device() else {
        println!("a_mip_chain_fill_of_a_texture_of_one_level_is_refused_by_name: no GPU, skipping");
        return;
    };
    let (_held, registration) = a_color_target(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let chained = bound_texture(&mut bound, "chained", &registration);
    bound
        .push(pass_of(
            "downsample",
            PassKind::MipChainFill,
            vec![
                ResourceAccess::of(chained, AccessUsage::TransferSource, PassStages::TRANSFER),
                ResourceAccess::of(
                    chained,
                    AccessUsage::TransferDestination,
                    PassStages::TRANSFER,
                )
                .of_subresources(SubresourceRange::level_of_layer(1, 0)),
            ],
        ))
        .expect("the mip-chain fill declares");

    let refusal = lowering_refusal(&gpu, &bound);

    assert!(
        refusal.contains("downsample: ")
            && refusal.contains("surface chained has one mip level, so it has no chain to fill"),
        "the refusal names the pass and the surface: {refusal}"
    );
}

#[test]
fn a_color_target_whose_contents_do_not_matter_clears_to_that_of_one_never_written() {
    let Some(gpu) = a_device() else {
        println!(
            "a_color_target_whose_contents_do_not_matter_clears_to_that_of_one_never_written: no GPU, skipping"
        );
        return;
    };
    let kernel_id = red_full_screen_kernel(&gpu);
    let (_held, registration) = a_color_target(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let kernel_id = bind_the_graphics_kernel(&gpu, &mut bound, &kernel_id);
    let picture = bound_texture(&mut bound, "picture", &registration);
    bound
        .push(full_screen_raster_pass(
            "paint",
            &kernel_id,
            vec![ResourceAccess::target(
                picture,
                AccessUsage::ColorTarget { location: 0 },
                LoadOp::DontCare,
            )],
        ))
        .expect("the raster pass declares");

    let lowered = match gpu.lower_the_pass_list(&bound) {
        Ok(lowered) => lowered,
        Err(refusal) => panic!("the list was refused: {refusal}"),
    };

    let [target] = the_one_raster_pass(&lowered).color_targets.as_slice() else {
        panic!("the pass lowered into other than one color target");
    };
    assert_eq!(
        target.cleared_to, [0.0; 4],
        "a pass naming no value to clear to is cleared to transparent black"
    );
}

/// Whether the one color target a full-screen draw over [`SIDE`]² clears is
/// lowered as leaving texels of its level alone, drawn into `target`.
fn a_clearing_draw_leaves_texels_alone(gpu: &GpuContext, target: &TextureDescriptor) -> bool {
    let texture = gpu
        .device()
        .create_texture_local(target)
        .expect("a color target");
    let registration = TextureRegistration::new(texture, TextureAccessLeft::never_written());
    let kernel_id = red_full_screen_kernel(gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let kernel_id = bind_the_graphics_kernel(gpu, &mut bound, &kernel_id);
    let picture = bound_texture(&mut bound, "picture", &registration);
    bound
        .push(full_screen_raster_pass(
            "paint",
            &kernel_id,
            vec![ResourceAccess::target(
                picture,
                AccessUsage::ColorTarget { location: 0 },
                LoadOp::Clear(ClearValue::Color([0.0; 4])),
            )],
        ))
        .expect("the raster pass declares");
    let lowered = gpu.lower_the_pass_list(&bound).expect("the list lowers");
    let [paint] = lowered.as_slice() else {
        panic!("one pass lowered into {}", lowered.len());
    };
    let [target] = paint.accesses.as_slice() else {
        panic!("the draw makes {} accesses", paint.accesses.len());
    };
    target.leaves_texels_alone
}

/// A draw clears only the slice of a volume, and only the part of a level,
/// it covers, so its target's barrier may not forget the rest.
///
/// Fail-without-fix: answer that no draw leaves texels alone, and painting a
/// volume's second slice lets the driver discard its first.
#[test]
fn a_draw_over_one_slice_or_part_of_a_level_leaves_the_rest_alone() {
    let Some(gpu) = a_device() else {
        println!("a_draw_over_one_slice_or_part_of_a_level: no GPU, skipping");
        return;
    };
    let target = |side| {
        TextureDescriptor::new(side, side, TextureFormat::Rgba8Unorm)
            .with_usage(TextureUsages::RENDER_ATTACHMENT)
    };
    let leaves_texels_alone = |target| a_clearing_draw_leaves_texels_alone(&gpu, &target);

    assert!(!leaves_texels_alone(target(SIDE)));
    assert!(!leaves_texels_alone(target(SIDE).with_volume_depth(1)));
    assert!(leaves_texels_alone(target(SIDE).with_volume_depth(2)));
    assert!(leaves_texels_alone(target(SIDE * 2)));
}

#[test]
fn color_targets_that_skip_a_location_are_refused() {
    let Some(gpu) = a_device() else {
        println!("color_targets_that_skip_a_location_are_refused: no GPU, skipping");
        return;
    };
    let kernel_id = red_full_screen_kernel(&gpu);
    let (_first_held, first) = a_color_target(&gpu);
    let (_third_held, third) = a_color_target(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let kernel_id = bind_the_graphics_kernel(&gpu, &mut bound, &kernel_id);
    let first = bound_texture(&mut bound, "first", &first);
    let third = bound_texture(&mut bound, "third", &third);
    let cleared = LoadOp::Clear(ClearValue::Color([0.0; 4]));
    bound
        .push(full_screen_raster_pass(
            "paint",
            &kernel_id,
            vec![
                ResourceAccess::target(first, AccessUsage::ColorTarget { location: 0 }, cleared),
                ResourceAccess::target(third, AccessUsage::ColorTarget { location: 2 }, cleared),
            ],
        ))
        .expect("the raster pass declares");

    let refusal = lowering_refusal(&gpu, &bound);

    assert!(
        refusal.contains("paint: ") && refusal.contains("the pass's color targets skip location 1"),
        "the refusal names the pass and the location skipped: {refusal}"
    );
}

/// A depth cleared into a color target is refused as its pass is pushed, so
/// this lowers the target alone, as a raster pass lowers each of its targets.
#[test]
fn a_color_target_cleared_to_a_depth_is_refused() {
    let Some(gpu) = a_device() else {
        println!("a_color_target_cleared_to_a_depth_is_refused: no GPU, skipping");
        return;
    };
    let (_held, registration) = a_color_target(&gpu);
    let access = ResourceAccess::target(
        ResourceIndex::new(0),
        AccessUsage::ColorTarget { location: 0 },
        LoadOp::Clear(ClearValue::Depth(1.0)),
    );

    let refusal = target_refusal(lowered_target(
        "picture",
        &registration,
        &access,
        [0.0; 4],
        color_clear_value,
    ));

    assert!(
        refusal.contains(
            "color target 0 of surface \"picture\" is cleared to a value of another kind of target"
        ),
        "the refusal names the target and its surface: {refusal}"
    );
}

/// A target over more than one mip level is refused as its pass is pushed,
/// so this lowers the target alone, as a raster pass lowers each of its
/// targets.
#[test]
fn a_target_over_more_than_one_mip_level_is_refused() {
    let Some(gpu) = a_device() else {
        println!("a_target_over_more_than_one_mip_level_is_refused: no GPU, skipping");
        return;
    };
    let (_held, registration) = a_color_target(&gpu);
    let access = ResourceAccess::target(
        ResourceIndex::new(0),
        AccessUsage::ColorTarget { location: 0 },
        LoadOp::Clear(ClearValue::Color([0.0; 4])),
    )
    .of_subresources(SubresourceRange {
        mip_levels: 0..2,
        array_layers: 0..1,
    });

    let refusal = target_refusal(lowered_target(
        "picture",
        &registration,
        &access,
        [0.0; 4],
        color_clear_value,
    ));

    assert!(
        refusal.contains("a target is one mip level of one array layer"),
        "the refusal says a target is one subresource: {refusal}"
    );
}

/// What lowering a draw into `subresources` of a [`SIDE`]² target of one
/// level and one layer refused.
fn refusal_of_a_draw_into(gpu: &GpuContext, subresources: SubresourceRange) -> String {
    let kernel_id = red_full_screen_kernel(gpu);
    let (_held, registration) = a_color_target(gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let kernel_id = bind_the_graphics_kernel(gpu, &mut bound, &kernel_id);
    let picture = bound_texture(&mut bound, "picture", &registration);
    bound
        .push(full_screen_raster_pass(
            "paint",
            &kernel_id,
            vec![
                ResourceAccess::target(
                    picture,
                    AccessUsage::ColorTarget { location: 0 },
                    LoadOp::Load,
                )
                .of_subresources(subresources),
            ],
        ))
        .expect("an imported texture's shape is not known as the pass declares");
    lowering_refusal(gpu, &bound)
}

/// An imported texture's shape arrives with it, so a draw into a level or
/// layer it does not hold is refused as the list lowers.
///
/// Fail-without-fix: the list lowers, and compiling its render graph indexes
/// past the states of the texture's one subresource and panics.
#[test]
fn a_target_past_the_levels_or_layers_of_an_imported_texture_is_refused() {
    let Some(gpu) = a_device() else {
        println!("a_target_past_the_levels_or_layers_of_an_imported_texture: no GPU, skipping");
        return;
    };
    for past_the_texture in [
        SubresourceRange::level_of_layer(1, 0),
        SubresourceRange::level_of_layer(0, 1),
    ] {
        let refusal = refusal_of_a_draw_into(&gpu, past_the_texture.clone());
        assert!(
            refusal.contains("paint: ")
                && refusal.contains(&format!("\"picture\" names {past_the_texture}"))
                && refusal.contains("holds 1 mip level(s) of 1 array layer(s)"),
            "the refusal names the pass, the surface and what it holds: {refusal}"
        );
    }
}

/// A binding over more levels than an imported texture holds is refused as a
/// target past them is.
///
/// Fail-without-fix: the pass's accesses are lowered over a level the texture
/// has no state for, which the render graph's compile indexes and panics.
#[test]
fn a_binding_past_the_levels_of_an_imported_texture_is_refused() {
    let Some(gpu) = a_device() else {
        println!("a_binding_past_the_levels_of_an_imported_texture: no GPU, skipping");
        return;
    };
    let (_held, registration) = a_color_target(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let picture = bound_texture(&mut bound, "picture", &registration);
    let sampled = ResourceAccess::of(
        picture,
        AccessUsage::SampledRead {
            binding: 0,
            element: 0,
        },
        PassStages::COMPUTE_SHADER,
    )
    .of_subresources(SubresourceRange {
        mip_levels: 0..2,
        array_layers: 0..1,
    });
    let blur = pass_of(
        "blur",
        PassKind::Compute(ComputePass {
            kernel: DeclaredKernel {
                kernel_id: "blur".to_owned(),
                interface: Arc::new(KernelInterface::default()),
            },
            group_count: [1, 1, 1],
            push_constants: Vec::new(),
            uniform_buffers: Vec::new(),
            acceleration_structures: Vec::new(),
        }),
        vec![sampled],
    );

    let refusal = match the_accesses_of(&bound, &blur) {
        Ok(_) => panic!("the accesses lowered, where a refusal was expected"),
        Err(refusal) => refusal.to_string(),
    };

    assert!(
        refusal.contains("\"picture\" names mip levels 0..2 of array layers 0..1"),
        "the refusal names the surface and the levels: {refusal}"
    );
}

#[test]
fn a_raster_pass_whose_kernel_is_bound_to_nothing_is_refused_naming_the_pass() {
    let Some(gpu) = a_device() else {
        println!(
            "a_raster_pass_whose_kernel_is_bound_to_nothing_is_refused_naming_the_pass: no GPU, \
             skipping"
        );
        return;
    };
    let kernel_id = red_full_screen_kernel(&gpu);
    let (_held, registration) = a_color_target(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let picture = bound_texture(&mut bound, "picture", &registration);
    bound
        .push(full_screen_raster_pass(
            "paint",
            &kernel_id,
            vec![ResourceAccess::target(
                picture,
                AccessUsage::ColorTarget { location: 0 },
                LoadOp::DontCare,
            )],
        ))
        .expect("the raster pass declares");

    let refusal = lowering_refusal(&gpu, &bound);

    assert!(
        refusal.contains("paint: ")
            && refusal.contains("is bound to no kernel for this submission"),
        "the refusal names the pass and the unbound kernel: {refusal}"
    );
}

#[test]
fn a_compute_pass_of_a_graphics_kernel_is_refused_naming_the_pass() {
    let Some(gpu) = a_device() else {
        println!(
            "a_compute_pass_of_a_graphics_kernel_is_refused_naming_the_pass: no GPU, skipping"
        );
        return;
    };
    let kernel_id = red_full_screen_kernel(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    let kernel_id = bind_the_graphics_kernel(&gpu, &mut bound, &kernel_id);
    bound
        .push(pass_of(
            "blur",
            PassKind::Compute(ComputePass {
                kernel: DeclaredKernel {
                    kernel_id: kernel_id.clone(),
                    interface: Arc::new(KernelInterface::default()),
                },
                group_count: [1, 1, 1],
                push_constants: Vec::new(),
                uniform_buffers: Vec::new(),
                acceleration_structures: Vec::new(),
            }),
            Vec::new(),
        ))
        .expect("the compute pass declares");

    let refusal = lowering_refusal(&gpu, &bound);

    assert!(
        refusal.contains("blur: ") && refusal.contains("which a compute pass cannot dispatch"),
        "the refusal names the pass and the kernel's kind: {refusal}"
    );
}

/// One texture under two registrations is two resources of a list, as an
/// in-process compute batch declares them; a dispatch sampling it through one
/// while it writes it through the other is refused naming both, since the
/// declaration checks each resource apart and nothing ahead of the lowering
/// compares the images of an in-process batch.
///
/// Mental-revert: the dispatch samples the image it writes, in the general
/// layout its storage binding holds it in.
#[test]
fn a_dispatch_sampling_one_texture_while_it_writes_it_under_another_resource_is_refused() {
    let Some(gpu) = a_device() else {
        println!(
            "a_dispatch_sampling_one_texture_while_it_writes_it_under_another_resource: no GPU, \
             skipping"
        );
        return;
    };
    let (held, registration) = a_color_target(&gpu);
    let under_a_second_registration =
        TextureRegistration::new(held.texture().clone(), TextureAccessLeft::never_written());
    let mut bound = PassListBoundForOneSubmission::default();
    let sampled = bound_texture(&mut bound, "sampled-registration", &registration);
    let written = bound_texture(
        &mut bound,
        "written-registration",
        &under_a_second_registration,
    );
    assert_ne!(sampled, written, "two registrations are two resources");
    let binding = |binding, kind| KernelBindingInterface {
        binding,
        name: None,
        kind,
        stages: PassStages::COMPUTE_SHADER,
        count: 1,
    };
    bound
        .push(pass_of(
            "blur in place",
            PassKind::Compute(ComputePass {
                kernel: DeclaredKernel {
                    kernel_id: "blur".to_owned(),
                    interface: Arc::new(KernelInterface {
                        bindings: vec![
                            binding(0, KernelBindingKind::SampledTexture),
                            binding(1, KernelBindingKind::StorageImage),
                        ],
                    }),
                },
                group_count: [1, 1, 1],
                push_constants: Vec::new(),
                uniform_buffers: Vec::new(),
                acceleration_structures: Vec::new(),
            }),
            vec![
                ResourceAccess::of(
                    sampled,
                    AccessUsage::SampledRead {
                        binding: 0,
                        element: 0,
                    },
                    PassStages::COMPUTE_SHADER,
                ),
                ResourceAccess::of(
                    written,
                    AccessUsage::StorageImage {
                        binding: 1,
                        access: StorageAccess::ReadWrite,
                    },
                    PassStages::COMPUTE_SHADER,
                ),
            ],
        ))
        .expect("the declaration sees two resources");

    let refusal = lowering_refusal(&gpu, &bound);

    assert!(
        refusal.contains("blur in place: ")
            && refusal
                .contains("\"sampled-registration\" and \"written-registration\" are one texture"),
        "the refusal names the pass and both resources: {refusal}"
    );
}
