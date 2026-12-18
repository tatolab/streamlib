// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Resolvers of one registered texture a checkout holder released: the one
//! that does not acquire it back waits for the one that does, and reads the
//! layout the helper left it in; an acquire back refused before it was
//! submitted leaves the release for the next resolver.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::core::context::PooledTextureHandle;
use crate::core::context::{GpuContext, TexturePoolDescriptor};
use crate::core::rhi::{TextureFormat, TextureUsages, VulkanLayout};
use crate::core::test_support::LiveSurfaceShareServiceForATest;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

const SIDE: u32 = 32;
const SURFACE_ID: &str = "a-texture-two-resolvers-read-after-a-helper-released-it";
/// How long the test waits for the first resolver to take the release.
const THE_RELEASE_IS_TAKEN_WITHIN: Duration = Duration::from_secs(5);
/// How long the second resolver is given to answer while the first one's
/// acquire back is kept from submitting.
const THE_SECOND_RESOLVER_IS_GIVEN: Duration = Duration::from_millis(300);

/// A texture whose writes signal a completion timeline, registered under
/// `surface_id`, checked out by a helper that released it in
/// `layout_the_helper_released_in`, a layout other than the one it starts in.
fn a_texture_a_helper_released_in(
    gpu: &GpuContext,
    service: &LiveSurfaceShareServiceForATest,
    surface_id: &str,
    layout_the_helper_released_in: VulkanLayout,
) -> PooledTextureHandle {
    let texture = gpu
        .acquire_texture(
            &TexturePoolDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm).with_usage(
                TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
            ),
        )
        .expect("a texture");
    let completion_timeline = Arc::new(
        HostVulkanTimelineSemaphore::new(gpu.device().inner.device(), 0)
            .expect("a completion timeline"),
    );
    gpu.register_texture_with_completion_timeline(
        surface_id,
        texture.texture().clone(),
        Some(completion_timeline),
    );
    assert_ne!(
        gpu.producer_registered_texture_for_surface_id(surface_id)
            .expect("the texture is registered")
            .current_layout(),
        layout_the_helper_released_in,
        "the texture starts in a layout other than the one the helper releases it in"
    );
    let check_out_leases = service.check_out_leases();
    let helper = check_out_leases.mint_holder_id();
    check_out_leases
        .record_check_out_lease(surface_id, helper)
        .expect("the helper checks the texture out");
    assert!(
        check_out_leases
            .record_image_layout_a_check_out_holder_released_in(
                surface_id,
                helper,
                layout_the_helper_released_in.0,
            )
            .expect("the release is recorded"),
        "the helper holding a lease released the texture"
    );
    texture
}

/// A texture whose writes signal a completion timeline, released by a helper
/// in `SHADER_READ_ONLY_OPTIMAL`, resolved twice at once while the lock
/// every write submits under is held, so the first resolver has taken the
/// release and cannot yet submit its acquire back: the second resolver does
/// not answer until the first has published the layout, and reads that
/// layout.
///
/// Fail-without-fix: let a resolver finding no release answer at once, and
/// the second resolver answers while the first still waits to submit, reading
/// the layout from before the release.
#[test]
fn a_second_resolver_waits_for_the_acquire_back_the_first_runs() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("a_second_resolver_waits_for_the_acquire_back: no GPU — skipping");
        return;
    };
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let layout_the_helper_released_in = VulkanLayout::SHADER_READ_ONLY_OPTIMAL;
    let texture =
        a_texture_a_helper_released_in(&gpu, &service, SURFACE_ID, layout_the_helper_released_in);
    let check_out_leases = service.check_out_leases();
    let resolve_the_layout = || {
        gpu.resolve_texture_registration_by_surface_id(SURFACE_ID, None, SIDE, SIDE)
            .map(|registration| registration.current_layout())
    };

    let (first, second) = std::thread::scope(|scope| {
        let every_write_submits_under = gpu.latest_submission_per_kernel_descriptor_set.lock();
        let first = scope.spawn(resolve_the_layout);
        let deadline = Instant::now() + THE_RELEASE_IS_TAKEN_WITHIN;
        while check_out_leases
            .whether_a_released_layout_waits_to_be_taken(SURFACE_ID)
            .expect("the lease table reads")
        {
            assert!(
                Instant::now() < deadline,
                "the first resolver took no release"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let second = scope.spawn(resolve_the_layout);
        std::thread::sleep(THE_SECOND_RESOLVER_IS_GIVEN);
        let second_answered_before_the_acquire_back_submitted = second.is_finished();
        drop(every_write_submits_under);
        let first = first.join().expect("the first resolver's thread");
        let second = second.join().expect("the second resolver's thread");
        assert!(
            !second_answered_before_the_acquire_back_submitted,
            "the second resolver answered while the first one's acquire back could not submit, \
             reading {second:?}"
        );
        (first, second)
    });
    assert_eq!(
        first.expect("the first resolver resolves"),
        layout_the_helper_released_in
    );
    assert_eq!(
        second.expect("the second resolver resolves"),
        layout_the_helper_released_in,
        "the second resolver reads the layout the helper left the texture in"
    );
    drop(texture);
    service.stop();
}

/// An acquire back refused before it was submitted puts the release back:
/// the texture keeps its layout, and the next resolver takes the release,
/// acquires the texture back and reads the layout the helper left it in.
///
/// Fail-without-fix: drop the release when the acquire back is refused, and
/// the next resolver finds none, reading the layout from before the release.
#[test]
fn an_acquire_back_refused_before_its_submit_leaves_the_release_for_the_next_resolver() {
    let Ok(gpu) = GpuContext::init_for_platform_sync() else {
        println!("an_acquire_back_refused_before_its_submit: no GPU — skipping");
        return;
    };
    const REFUSED_SURFACE_ID: &str = "a-texture-whose-first-acquire-back-is-refused";
    let service = LiveSurfaceShareServiceForATest::wired_into(&gpu);
    let layout_the_helper_released_in = VulkanLayout::SHADER_READ_ONLY_OPTIMAL;
    let texture = a_texture_a_helper_released_in(
        &gpu,
        &service,
        REFUSED_SURFACE_ID,
        layout_the_helper_released_in,
    );
    let layout_before_the_release = gpu
        .producer_registered_texture_for_surface_id(REFUSED_SURFACE_ID)
        .expect("the texture is registered")
        .current_layout();

    gpu.refuse_noting_the_next_write_outside_a_pass_list();
    let Err(refusal) =
        gpu.resolve_texture_registration_by_surface_id(REFUSED_SURFACE_ID, None, SIDE, SIDE)
    else {
        panic!("the resolve whose acquire back is refused resolved");
    };
    assert!(
        refusal.to_string().contains("refused noting"),
        "the refusal names the acquire back's: {refusal}"
    );
    assert_eq!(
        gpu.producer_registered_texture_for_surface_id(REFUSED_SURFACE_ID)
            .expect("the texture stays registered")
            .current_layout(),
        layout_before_the_release,
        "a refused acquire back publishes no layout"
    );
    assert!(
        service
            .check_out_leases()
            .whether_a_released_layout_waits_to_be_taken(REFUSED_SURFACE_ID)
            .expect("the lease table reads"),
        "the refused acquire back put the release back"
    );

    let resolved = gpu
        .resolve_texture_registration_by_surface_id(REFUSED_SURFACE_ID, None, SIDE, SIDE)
        .expect("the next resolver acquires the texture back");
    assert_eq!(
        resolved.current_layout(),
        layout_the_helper_released_in,
        "the next resolver reads the layout the helper left the texture in"
    );
    drop(resolved);
    drop(texture);
    service.stop();
}
