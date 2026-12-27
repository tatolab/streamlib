// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The copies, over textures a second Direct3D 11 device paints as CEF's does and read back through
//! the handle a node is handed. Windows' own software renderer serves where there is no graphics
//! card.

use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING, ID3D11Device1,
};

use super::*;

const WIDTH: u32 = 5;
const HEIGHT: u32 = 3;
/// CEF's textures are larger than the page where it rounds a size up.
const PAINTED_WIDTH: u32 = 8;
const PAINTED_HEIGHT: u32 = 4;

/// A device as CEF's graphics process has one, sharing nothing with the host's.
fn another_device() -> GraphicsCardCefPaintsOn {
    // SAFETY: plain COM calls.
    let graphics_card = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().unwrap();
        factory.EnumAdapters1(0).unwrap()
    };
    GraphicsCardCefPaintsOn::on(&graphics_card).unwrap()
}

/// A texture whose texel at `(column, row)` is `[column, row, paint, 255]`.
fn painted_by(device: &GraphicsCardCefPaintsOn, paint: u8) -> (ID3D11Texture2D, OwnedHandle) {
    let (texture, handle) = a_texture_the_node_opens(
        &device.device,
        (PAINTED_WIDTH, PAINTED_HEIGHT),
        DXGI_FORMAT_B8G8R8A8_UNORM,
    )
    .unwrap();
    let rows: Vec<u8> = (0..PAINTED_HEIGHT as u8)
        .flat_map(|row| (0..PAINTED_WIDTH as u8).flat_map(move |column| [column, row, paint, 255]))
        .collect();
    // SAFETY: the rows hold the whole texture and outlive the call that copies them.
    unsafe {
        device.context.UpdateSubresource(
            &texture,
            0,
            None,
            rows.as_ptr().cast(),
            PAINTED_WIDTH * 4,
            0,
        );
        device.context.Flush();
    }
    (texture, handle)
}

/// The rows of the texture `handle` names, opened on a device that shares nothing with the host's.
fn rows_the_node_reads(handle: BorrowedHandle<'_>) -> Vec<u8> {
    let node = another_device();
    // SAFETY: the handle names a live shared texture, and the staging copy is mapped for as long as
    // its rows are read.
    unsafe {
        let shared: ID3D11Texture2D = node
            .device
            .cast::<ID3D11Device1>()
            .unwrap()
            .OpenSharedResource1(HANDLE(handle.as_raw_handle()))
            .unwrap();
        let mut description = D3D11_TEXTURE2D_DESC::default();
        shared.GetDesc(&mut description);
        assert_eq!((description.Width, description.Height), (WIDTH, HEIGHT));
        description.Usage = D3D11_USAGE_STAGING;
        description.BindFlags = 0;
        description.MiscFlags = 0;
        description.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0.cast_unsigned();
        let mut readback = None;
        node.device
            .CreateTexture2D(&description, None, Some(&mut readback))
            .unwrap();
        let readback = readback.unwrap();
        node.context.CopyResource(&readback, &shared);
        let mut mapped = Default::default();
        node.context
            .Map(&readback, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .unwrap();
        (0..HEIGHT)
            .flat_map(|row| {
                std::slice::from_raw_parts(
                    mapped
                        .pData
                        .cast::<u8>()
                        .add((row * mapped.RowPitch) as usize),
                    WIDTH as usize * 4,
                )
                .to_vec()
            })
            .collect()
    }
}

fn the_page_of_paint(paint: u8) -> Vec<u8> {
    (0..HEIGHT as u8)
        .flat_map(|row| (0..WIDTH as u8).flat_map(move |column| [column, row, paint, 255]))
        .collect()
}

#[test]
fn each_paint_reaches_the_node_cut_to_the_page_in_textures_used_in_turn() {
    let cef = another_device();
    let mut copies = CopiesOfPaintedTextures::of_a_tab(WIDTH, HEIGHT, 2);
    let mut shared_texture_numbers = Vec::new();
    for paint in 1..=6u8 {
        let (_painted, painted_handle) = painted_by(&cef, paint);
        let copied = copies
            .copy(HANDLE(painted_handle.as_raw_handle()), paint.into())
            .unwrap()
            .expect("the node let go of every earlier paint");
        assert_eq!(copied.pixel_format, "bgra32");
        assert_eq!(rows_the_node_reads(copied.handle), the_page_of_paint(paint));
        shared_texture_numbers.push(copied.shared_texture_number);
        copies.let_go_of(paint.into());
    }
    assert_eq!(shared_texture_numbers, [1; 6]);
}

#[test]
fn a_paint_is_never_copied_over_one_the_node_still_reads() {
    let cef = another_device();
    let mut copies = CopiesOfPaintedTextures::of_a_tab(WIDTH, HEIGHT, 2);
    let copy = |copies: &mut CopiesOfPaintedTextures, paint: u8| {
        let (_painted, painted_handle) = painted_by(&cef, paint);
        copies
            .copy(HANDLE(painted_handle.as_raw_handle()), paint.into())
            .unwrap()
            .map(|copied| copied.shared_texture_number)
    };
    assert_eq!(copy(&mut copies, 1), Some(1));
    assert_eq!(copy(&mut copies, 2), Some(2));
    assert_eq!(copy(&mut copies, 3), None);
    copies.let_go_of(1);
    assert_eq!(copy(&mut copies, 4), Some(1));
    copies.let_go_of(1);
    assert_eq!(copy(&mut copies, 5), None, "paint 1 was let go of already");
}

#[test]
fn a_handle_to_no_texture_is_refused_and_the_next_paint_is_copied() {
    let cef = another_device();
    let mut copies = CopiesOfPaintedTextures::of_a_tab(WIDTH, HEIGHT, 1);
    // SAFETY: a plain event call, whose handle this test closes.
    let an_event = unsafe {
        OwnedHandle::from_raw_handle(CreateEventW(None, false, false, PCWSTR::null()).unwrap().0)
    };
    let refusal = copies
        .copy(HANDLE(an_event.as_raw_handle()), 1)
        .err()
        .unwrap();
    assert!(
        refusal.to_string().contains("opens on none of"),
        "{refusal}"
    );
    let (_painted, painted_handle) = painted_by(&cef, 2);
    assert!(
        copies
            .copy(HANDLE(painted_handle.as_raw_handle()), 2)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_paint_one_tab_cannot_copy_leaves_another_tabs_textures_as_they_were() {
    let cef = another_device();
    let mut playing = CopiesOfPaintedTextures::of_a_tab(WIDTH, HEIGHT, 1);
    let mut larger_than_its_paint = CopiesOfPaintedTextures::of_a_tab(PAINTED_WIDTH + 1, 1, 1);
    for paint in 1..=3u8 {
        let (_painted, painted_handle) = painted_by(&cef, paint);
        let painted_texture = HANDLE(painted_handle.as_raw_handle());
        let copied = playing.copy(painted_texture, paint.into()).unwrap();
        assert_eq!(copied.map(|copied| copied.shared_texture_number), Some(1));
        playing.let_go_of(paint.into());
        assert!(matches!(
            larger_than_its_paint.copy(painted_texture, paint.into()),
            Err(PaintNotCopied::ThePaintIsUnusable(_))
        ));
    }
}
