// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Draws over one target recorded in one rendering scope: what they draw is
//! what they would draw apart, and each keeps its own GPU time.

use std::sync::atomic::Ordering;

use super::*;

const SIDE: u32 = 64;

/// A draw moved up past one into another target, to join the scope of the
/// draw it draws over, still draws last over it.
///
/// Fail-without-fix: start the scope's target again at the later draw, and the
/// first draw's half is lost; record each draw in a scope of its own, and three
/// are begun.
#[test]
fn a_draw_over_part_of_an_earlier_draws_target_keeps_the_rest_across_a_draw_elsewhere() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a_draw_over_part_of_an_earlier_draws_target: no GPU, skipping");
        return;
    };
    let registry = EscalateHandleRegistry::new();
    let kernel_painting = |red: u8| {
        register_graphics_kernel_or_panic(
            &sandbox,
            &registry,
            register_from_slang(
                &format!("reg-scope-{red}"),
                &frame_number_fragment_slang(red),
            ),
        )
        .handle_id
    };
    let [below, elsewhere, above] = [40, 80, 120].map(kernel_painting);
    let (shared, _shared_depth) = registered_color_and_depth_targets(
        &sandbox,
        "scope-shared",
        "scope-shared-depth",
        SIDE,
        SIDE,
    );
    let (other, _other_depth) = registered_color_and_depth_targets(
        &sandbox,
        "scope-other",
        "scope-other-depth",
        SIDE,
        SIDE,
    );
    let whole = |kernel: &str, target: &str| {
        let mut run = make_run_req("", kernel, target);
        run.extent_width = SIDE;
        run.extent_height = SIDE;
        run
    };
    let mut over_the_top_half = whole(&above, "scope-shared");
    over_the_top_half.keep_color_targets = vec![true];
    over_the_top_half.scissor = Some(EscalateRequestDrawPassScissor {
        x: 0,
        y: 0,
        width: SIDE,
        height: SIDE / 2,
    });

    let scopes_begun = || -> u64 {
        [&below, &elsewhere, &above]
            .map(|kernel_id| {
                registry
                    .graphics_kernel_the_helper_draws(sandbox.host_inner(), kernel_id)
                    .expect("a registered kernel")
                    .host_inner()
                    .rendering_scopes_begun
                    .load(Ordering::Relaxed)
            })
            .iter()
            .sum()
    };
    let begun_before = scopes_begun();
    let response = answered(
        &sandbox,
        &registry,
        batch_of(
            "share-a-scope",
            vec![
                whole(&below, "scope-shared"),
                whole(&elsewhere, "scope-other"),
                over_the_top_half,
            ],
        ),
    );
    let EscalateResponse::Ok(ok) = &response else {
        panic!("the batch was refused: {response:?}");
    };
    assert_eq!(
        scopes_begun() - begun_before,
        2,
        "one scope for the two draws into the shared target, one for the other"
    );

    if let Some(times) =
        &gpu_times_a_later_reply_carries_for(&sandbox, &registry, ok).gpu_time_of_each_pass
    {
        let names: Vec<&str> = times.iter().map(|pass| pass.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "draw 0 of this batch",
                "draw 1 of this batch",
                "draw 2 of this batch"
            ],
            "one GPU time per pass, in the list's order"
        );
    }
    let reds_of = |texture| -> Vec<u8> {
        every_pixel_of(&sandbox, texture, SIDE)
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[0])
            .collect()
    };
    let half = (SIDE * SIDE / 2) as usize;
    let shared = reds_of(shared.texture());
    assert!(shared[..half].iter().all(|red| *red == 120));
    assert!(shared[half..].iter().all(|red| *red == 40));
    assert!(reds_of(other.texture()).iter().all(|red| *red == 80));
}
