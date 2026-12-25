// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A batch of compute dispatches signals, in its own submission, the
//! completion timeline of each texture it writes, as a batch of draws does,
//! so it may return at its submit.

use std::sync::Arc;

use super::*;
use crate::vulkan::rhi::HostVulkanTimelineSemaphore;

/// A dispatch writing a texture whose writes signal a completion timeline
/// leaves the timeline signaled past where it stood: the batch signals the
/// value it takes for its write, which the timeline reaches once that work is
/// done, and the reply names that value beside the layout it left the texture
/// in. The reply may come at the submit, before the GPU has run it.
///
/// Fail-without-fix: leave a compute pass's storage images out of what a
/// batch writes and the timeline stays at 0; answer no value for a texture's
/// layout and the reply names none.
#[cfg(unix)]
#[test]
fn a_dispatch_signals_the_completion_timeline_of_a_texture_it_writes() {
    let Some(sandbox) = make_gpu_sandbox_if_available() else {
        println!("a dispatch signals what it writes: no GPU — skipping");
        return;
    };
    let brighten = register_slang_kernel(&sandbox, BRIGHTEN_SLANG);
    let held = seeded_chain_textures(&sandbox, ["signaled-seed"]);
    let (written, completion_timeline) = sandbox
        .escalate(|full| {
            let written = full.host_inner().acquire_texture(
                &TexturePoolDescriptor::new(64, 64, TextureFormat::Rgba8Unorm).with_usage(
                    TextureUsages::TEXTURE_BINDING
                        | TextureUsages::STORAGE_BINDING
                        | TextureUsages::COPY_SRC,
                ),
            )?;
            let completion_timeline = Arc::new(HostVulkanTimelineSemaphore::new(
                full.host_vulkan_device_arc()?.device(),
                0,
            )?);
            full.register_texture_with_completion_timeline(
                "signaled-written",
                written.texture().clone(),
                Some(Arc::clone(&completion_timeline)),
            );
            Ok((written, completion_timeline))
        })
        .expect("a texture whose writes signal a completion timeline");

    let response = run_a_dispatch_batch(
        &sandbox,
        "signaled".to_string(),
        DispatchBatchUnderTest {
            dispatches: vec![batched_dispatch(
                &brighten,
                ("unbrightened_image", "signaled-seed"),
                ("brightened_image", "signaled-written"),
            )],
            request_id: "signaled".to_string(),
        },
    );
    let EscalateResponse::Ok(ok) = response else {
        panic!("the dispatch runs: {response:?}");
    };
    // The reply may come at the batch's submit, so the GPU may not have run it
    // yet: a slow device, such as a software one, is still drawing.
    completion_timeline
        .wait(1, std::time::Duration::from_secs(10).as_nanos() as u64)
        .expect("the dispatch's submission signals the texture's completion timeline");
    let signaled = completion_timeline
        .current_value()
        .expect("the completion timeline reads");
    assert!(
        signaled >= 1,
        "the dispatch's submission signals the texture's completion timeline, which reads \
         {signaled}"
    );
    let written_layout = ok
        .texture_layouts_after_the_run
        .iter()
        .flatten()
        .find(|layout| layout.surface_id == "signaled-written")
        .expect("the reply names the layout the written texture rests in");
    assert_eq!(
        written_layout.timeline_value,
        Some(signaled.to_string()),
        "the reply names the value the dispatch signaled on the written texture's timeline"
    );
    drop((held, written));
}
