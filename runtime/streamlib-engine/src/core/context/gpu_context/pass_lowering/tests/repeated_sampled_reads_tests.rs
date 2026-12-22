// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A resource a pass samples through several bindings or array elements, as
//! the one access the render graph plans from.

use super::super::super::render_graph_compile::GraphAccessKind;
use super::*;
use crate::core::rhi::TextureDescriptor;
use crate::vulkan::rhi::VulkanStage;

/// Fail-without-fix: merge by resource alone, and the sample of one level
/// goes missing from what the graph plans; merge whatever the usage, and the
/// write does.
#[test]
fn a_texture_sampled_again_over_the_same_levels_is_one_access_in_every_stage() {
    let Some(gpu) = a_device() else {
        println!("a_texture_sampled_again_over_the_same_levels: no GPU, skipping");
        return;
    };
    let mut bound = PassListBoundForOneSubmission::default();
    let mut texture_of_two_levels = |surface_id| {
        let texture = gpu
            .device()
            .create_texture_local(
                &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING)
                    .with_mip_level_count(2),
            )
            .expect("a texture of two levels");
        let registration = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        bound_texture(&mut bound, surface_id, &registration)
    };
    let base_color = texture_of_two_levels("base color");
    let normals = texture_of_two_levels("normals");
    let sampled = |resource, element, stages, mip_levels| {
        ResourceAccess::of(
            resource,
            AccessUsage::SampledRead {
                binding: 0,
                element,
            },
            stages,
        )
        .of_subresources(SubresourceRange {
            mip_levels,
            array_layers: 0..1,
        })
    };
    let draw = full_screen_raster_pass(
        "draw",
        "never run",
        vec![
            sampled(base_color, 0, PassStages::FRAGMENT_SHADER, 0..2),
            sampled(normals, 1, PassStages::FRAGMENT_SHADER, 0..1),
            sampled(base_color, 2, PassStages::VERTEX_SHADER, 0..2),
            sampled(base_color, 3, PassStages::FRAGMENT_SHADER, 1..2),
            ResourceAccess::of(
                normals,
                AccessUsage::StorageImage {
                    binding: 1,
                    access: StorageAccess::Write,
                },
                PassStages::FRAGMENT_SHADER,
            ),
        ],
    );

    let accesses: Vec<_> = the_accesses_of(&bound, &draw)
        .expect("every access is bound")
        .into_iter()
        .map(|access| {
            (
                access.surface_id().to_owned(),
                access.kind,
                access.shader_stages,
                access.levels,
            )
        })
        .collect();

    let fragment = VulkanStage::FRAGMENT_SHADER;
    let in_both = VulkanStage::VERTEX_SHADER | fragment;
    let written = GraphAccessKind::StorageImage {
        reads: false,
        writes: true,
    };
    let read = GraphAccessKind::SampledRead;
    assert_eq!(
        accesses,
        [
            ("base color".to_owned(), read, in_both, 0..2),
            ("normals".to_owned(), read, fragment, 0..1),
            ("base color".to_owned(), read, fragment, 1..2),
            ("normals".to_owned(), written, fragment, 0..1),
        ]
    );
}
