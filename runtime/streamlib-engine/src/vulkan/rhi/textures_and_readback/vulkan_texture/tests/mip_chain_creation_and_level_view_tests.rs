// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Creating textures with mip chains, the refusals that keep chains on
//! device-local textures, and the views of a chain and of one level.

use super::*;

use crate::core::rhi::full_mip_chain_level_count;

fn try_vulkan_device() -> Option<Arc<HostVulkanDevice>> {
    match HostVulkanDevice::new() {
        Ok(device) => Some(device),
        Err(_) => {
            println!("Skipping - no Vulkan device available");
            None
        }
    }
}

fn chained_descriptor(width: u32, height: u32, mip_level_count: u32) -> TextureDescriptor<'static> {
    TextureDescriptor::new(width, height, TextureFormat::Rgba8Unorm)
        .with_usage(
            crate::core::rhi::TextureUsages::TEXTURE_BINDING
                | crate::core::rhi::TextureUsages::COPY_SRC
                | crate::core::rhi::TextureUsages::COPY_DST,
        )
        .with_mip_level_count(mip_level_count)
}

#[test]
fn a_full_chain_halves_down_to_one_by_one() {
    assert_eq!(full_mip_chain_level_count(1, 1), 1);
    assert_eq!(full_mip_chain_level_count(2, 1), 2);
    assert_eq!(full_mip_chain_level_count(256, 256), 9);
    assert_eq!(full_mip_chain_level_count(255, 3), 8);
    assert_eq!(full_mip_chain_level_count(1920, 1080), 11);
    assert_eq!(full_mip_chain_level_count(0, 0), 1);
    assert_eq!(
        TextureDescriptor::new(64, 16, TextureFormat::Rgba8Unorm)
            .with_full_mip_chain()
            .mip_level_count,
        7
    );
    assert_eq!(
        TextureDescriptor::new(64, 16, TextureFormat::Rgba8Unorm).mip_level_count,
        1,
        "a texture is one level unless it asks for a chain"
    );
}

#[test]
fn a_descriptor_asking_for_no_levels_more_than_the_full_chain_or_a_planar_chain_is_refused() {
    let none = chained_descriptor(64, 64, 0)
        .refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
        .expect_err("no levels is refused")
        .to_string();
    assert!(none.contains("at least one mip level"), "{none}");
    let too_many = chained_descriptor(64, 64, 8)
        .refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
        .expect_err("more than the full chain is refused")
        .to_string();
    assert!(too_many.contains("at most 7 mip levels"), "{too_many}");
    chained_descriptor(64, 64, 7)
        .refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
        .expect("the full chain is allowed");

    let planar_chain = TextureDescriptor::new(64, 64, TextureFormat::Nv12)
        .with_mip_level_count(2)
        .refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
        .expect_err("a chain on a multi-planar format is refused")
        .to_string();
    assert!(planar_chain.contains("multi-planar"), "{planar_chain}");
    assert!(planar_chain.contains("nv12"), "{planar_chain}");
    TextureDescriptor::new(64, 64, TextureFormat::Nv12)
        .refuse_a_mip_level_count_or_shape_the_texture_cannot_have()
        .expect("a one-level multi-planar texture is allowed");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_device_local_texture_takes_a_chain_and_refuses_more_levels_than_the_full_one() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let texture = HostVulkanTexture::new_device_local(&device, &chained_descriptor(64, 32, 7))
        .expect("a 64x32 texture takes its full chain of 7 levels");
    assert_eq!(texture.mip_level_count(), 7);
    assert_eq!(texture.mip_level_extent(0), (64, 32));
    assert_eq!(texture.mip_level_extent(3), (8, 4));
    assert_eq!(texture.mip_level_extent(6), (1, 1));

    let refusal = HostVulkanTexture::new_device_local(&device, &chained_descriptor(64, 32, 8))
        .err()
        .expect("8 levels on a 64x32 texture is refused")
        .to_string();
    assert!(refusal.contains("at most 7 mip levels"), "{refusal}");
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_chain_on_a_texture_shared_across_processes_or_apis_is_refused() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let refusal = HostVulkanTexture::new(&device, &chained_descriptor(64, 64, 2))
        .err()
        .expect("the exportable allocation refuses a chain")
        .to_string();
    assert!(refusal.contains("has one level"), "{refusal}");

    #[cfg(target_os = "linux")]
    {
        let refusal = HostVulkanTexture::new_exported_as_an_opaque_handle(
            &device,
            &chained_descriptor(64, 64, 2),
        )
        .err()
        .expect("an OPAQUE_FD export refuses a chain")
        .to_string();
        assert!(refusal.contains("has one level"), "{refusal}");
        let refusal = HostVulkanTexture::new_render_target_dma_buf(
            &device,
            &chained_descriptor(64, 64, 2),
            &[0],
        )
        .err()
        .expect("a DMA-BUF render target refuses a chain")
        .to_string();
        assert!(refusal.contains("has one level"), "{refusal}");
    }
    #[cfg(target_os = "macos")]
    {
        let refusal =
            HostVulkanTexture::new_iosurface_backed(&device, &chained_descriptor(64, 64, 2))
                .err()
                .expect("an IOSurface-backed image refuses a chain")
                .to_string();
        assert!(refusal.contains("has one level"), "{refusal}");
    }
}

#[cfg_attr(
    not(feature = "hardware-tests"),
    ignore = "hardware integration — set --features streamlib/hardware-tests + run with --test-threads=1"
)]
#[test]
fn a_chain_has_a_view_of_every_level_and_one_cached_view_per_level() {
    let Some(device) = try_vulkan_device() else {
        return;
    };
    let texture = HostVulkanTexture::new_device_local(&device, &chained_descriptor(16, 16, 5))
        .expect("a 16x16 texture with its full chain");
    let whole = texture.image_view().expect("the view of every level");
    let levels: Vec<vk::ImageView> = (0..5)
        .map(|level| texture.image_view_of_level(level).expect("a level's view"))
        .collect();
    assert!(
        levels.iter().all(|level_view| *level_view != whole),
        "a level's view is its own, not the whole chain's"
    );
    for (level, view) in levels.iter().enumerate() {
        assert_eq!(
            texture
                .image_view_of_level(level as u32)
                .expect("the cached view"),
            *view,
            "level {level}'s view is made once and cached"
        );
    }
    let refusal = texture
        .image_view_of_level(5)
        .expect_err("a level past the chain has no view")
        .to_string();
    assert!(refusal.contains("mip level 5"), "{refusal}");

    let one_level = HostVulkanTexture::new_device_local(&device, &chained_descriptor(16, 16, 1))
        .expect("a one-level texture");
    assert_eq!(
        one_level.image_view_of_level(0).expect("level 0"),
        one_level.image_view().expect("the whole image"),
        "a one-level texture's level-0 view is its whole-image view"
    );
    // Dropping a texture with cached level views destroys them before the
    // image; the validation layer names a leaked or dangling view.
    drop(texture);
    drop(one_level);
}
