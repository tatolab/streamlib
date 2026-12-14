// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A pass list lowered on a device: the passes lowering refuses by name, and
//! how a color target starts.

use super::*;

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
fn a_color_target_whose_contents_do_not_matter_starts_cleared() {
    let Some(gpu) = a_device() else {
        println!("a_color_target_whose_contents_do_not_matter_starts_cleared: no GPU, skipping");
        return;
    };
    let kernel_id = red_full_screen_kernel(&gpu);
    let (_held, registration) = a_color_target(&gpu);
    let mut bound = PassListBoundForOneSubmission::default();
    bind_the_graphics_kernel(&gpu, &mut bound, &kernel_id);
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
    assert!(
        matches!(target.start, LoweredTargetStart::ClearTo(value) if value == [0.0; 4]),
        "a target whose contents do not matter starts cleared to transparent black, never kept"
    );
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
    bind_the_graphics_kernel(&gpu, &mut bound, &kernel_id);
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
    bind_the_graphics_kernel(&gpu, &mut bound, &kernel_id);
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
