// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A shared Direct3D 11 texture adopted over a real surface-share service. An
//! unnamed file stands in for the texture: registering it never opens it.

use std::os::windows::io::AsHandle as _;

use streamlib::sdk::rhi::PixelFormat;

use super::windows_foreign_d3d11_texture::ForeignD3D11Texture;
use crate::python_surface_share_service_for_tests::SurfaceShareUnderTest;

#[test]
fn an_adopted_texture_resolves_as_a_texture_in_the_general_layout_until_it_is_unregistered() {
    let share = SurfaceShareUnderTest::start("d3d11-texture-adoption");
    let exchange_client = share.exchange_client_labeled("d3d11-texture-adoption");
    let shared_texture = tempfile::tempfile().expect("an unnamed file");
    let texture =
        ForeignD3D11Texture::described_by(PixelFormat::Bgra32, 64, 16).expect("bgra32 is imported");

    let surface_id = exchange_client
        .register_a_foreign_d3d11_texture(shared_texture.as_handle(), &texture)
        .expect("the service adopts the texture");
    drop(shared_texture);

    let (checked_out, handles) = exchange_client
        .check_out_surface(&surface_id)
        .expect("the adopted texture checks out");
    assert!(checked_out.get("error").is_none(), "{checked_out}");
    assert_eq!(checked_out["resource_type"], "texture");
    assert_eq!(checked_out["handle_type"], "d3d11_texture");
    assert_eq!(checked_out["format"], "bgra8_unorm");
    assert_eq!(checked_out["current_image_layout"], 1);
    assert_eq!(checked_out["vk_image_usage"], 5);
    assert_eq!(handles.len(), 1);
    drop(handles);
    let _ = exchange_client.release_check_out(&surface_id);

    exchange_client
        .unregister_foreign_surface(&surface_id)
        .expect("the adoption unregisters");
    let (after_release, _) = exchange_client
        .check_out_surface(&surface_id)
        .expect("the round trip completes");
    assert!(after_release.get("error").is_some(), "{after_release}");
}

#[test]
fn a_texture_the_parent_cannot_sample_as_rgba_is_refused_by_name() {
    let nv12 = ForeignD3D11Texture::described_by(PixelFormat::Nv12VideoRange, 64, 16)
        .expect_err("NV12 is not imported");
    assert!(nv12.contains("not nv12_video_range"), "{nv12}");
    let empty = ForeignD3D11Texture::described_by(PixelFormat::Rgba32, 64, 0)
        .expect_err("an empty texture is not imported");
    assert!(empty.contains("64x0"), "{empty}");
}
