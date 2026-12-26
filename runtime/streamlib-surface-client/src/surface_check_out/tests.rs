// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
#[cfg(target_os = "linux")]
use crate::SURFACE_SHARE_TEXTURE_IMAGE_USAGE_DEFAULT;

fn a_handle() -> OwnedSurfaceShareHandle {
    let (read_end, _write_end) = std::io::pipe().expect("a pipe opens");
    read_end.into()
}

fn texture_check_out_response(handle_type: &str) -> serde_json::Value {
    serde_json::json!({
        "resource_type": "texture", "width": 8, "height": 4, "format": "rgba8_unorm",
        "handle_type": handle_type, "vk_image_allocation_size": 4096,
        "current_image_layout": 1, "drm_format_modifier": 3,
        "plane_offsets": [0], "plane_strides": [64], "vk_memory_type_index": 2,
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
    })
}

#[cfg(target_os = "linux")]
#[test]
fn a_dma_buf_texture_reads_its_modifier_planes_and_published_layout() {
    let texture = CheckedOutTexture::from_check_out(
        "s",
        &texture_check_out_response("dma_buf"),
        vec![a_handle()],
    )
    .unwrap();
    assert_eq!((texture.width, texture.height), (8, 4));
    assert_eq!(texture.current_image_layout, 1);
    assert_eq!(
        texture.vk_image_usage_flags,
        SURFACE_SHARE_TEXTURE_IMAGE_USAGE_DEFAULT
    );
    assert!(matches!(
        texture.memory,
        CheckedOutTextureMemory::DmaBuf { drm_format_modifier: 3, ref plane_strides, .. }
            if plane_strides == &[64]
    ));
}

/// Fail-without-fix: read an answer that states nothing as `false`, and a
/// texture an older service hands out is refused as a render target.
#[test]
fn a_texture_states_whether_the_process_asking_acquired_it_to_write_or_nothing() {
    let stated_by = |stated: Option<serde_json::Value>| {
        let mut response = texture_check_out_response("opaque_fd");
        if let Some(stated) = stated {
            response[crate::SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD] = stated;
        }
        CheckedOutTexture::from_check_out("s", &response, vec![a_handle()])
            .unwrap()
            .the_process_asking_acquired_it_to_write
    };
    assert_eq!(stated_by(Some(true.into())), Some(true));
    assert_eq!(stated_by(Some(false.into())), Some(false));
    assert_eq!(stated_by(None), None);
}

#[test]
fn an_opaque_handle_texture_reads_its_export_contract() {
    let texture = CheckedOutTexture::from_check_out(
        "s",
        &texture_check_out_response("opaque_fd"),
        vec![a_handle()],
    )
    .unwrap();
    assert!(matches!(
        texture.memory,
        CheckedOutTextureMemory::OpaqueHandle {
            vk_memory_type_index: 2,
            ..
        }
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn a_dma_buf_texture_without_an_explicit_modifier_is_refused_by_name() {
    let mut response = texture_check_out_response("dma_buf");
    response["drm_format_modifier"] = 0.into();
    let refusal = CheckedOutTexture::from_check_out("s", &response, vec![a_handle()])
        .err()
        .expect("refused");
    assert!(refusal.contains("explicit DRM modifier"), "{refusal}");
}

#[test]
fn a_texture_delivered_as_more_than_one_handle_is_refused() {
    let refusal = CheckedOutTexture::from_check_out(
        "s",
        &texture_check_out_response("opaque_fd"),
        vec![a_handle(), a_handle()],
    )
    .err()
    .expect("refused");
    assert!(refusal.contains("arrived with 2 handles"), "{refusal}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_stated_plane_stride_is_the_row_pitch_even_past_whole_rows() {
    let response = serde_json::json!({
        "width": 4, "height": 2, "format": "nv12", "plane_sizes": [4100],
        "handle_type": "dma_buf", "pixel_plane_offsets": [0, 128],
        "pixel_plane_strides": [64, 64],
    });
    let pixel_buffer =
        CheckedOutPixelBuffer::from_check_out("s", &response, vec![a_handle()]).unwrap();
    assert_eq!(pixel_buffer.bytes_per_row, 64);
}

#[cfg(target_os = "linux")]
#[test]
fn a_dma_buf_pixel_buffer_reads_its_extent_pitch_and_planes() {
    let response = serde_json::json!({
        "width": 4, "height": 2, "format": "rgba8", "plane_sizes": [64],
        "handle_type": "dma_buf",
    });
    let pixel_buffer =
        CheckedOutPixelBuffer::from_check_out("s", &response, vec![a_handle()]).unwrap();
    assert_eq!((pixel_buffer.width, pixel_buffer.height), (4, 2));
    assert_eq!(pixel_buffer.bytes_per_row, 32);
    assert_eq!(pixel_buffer.format_wire_name, "rgba8");
    assert!(matches!(
        pixel_buffer.memory,
        CheckedOutPixelBufferMemory::DmaBuf { ref plane_fds } if plane_fds.len() == 1
    ));
}

#[test]
fn an_opaque_handle_pixel_buffer_without_its_memory_type_index_is_refused_by_name() {
    let response = serde_json::json!({
        "width": 4, "height": 2, "plane_sizes": [64], "handle_type": "opaque_fd",
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
    });
    let refusal = CheckedOutPixelBuffer::from_check_out("s", &response, vec![a_handle()])
        .err()
        .expect("refused");
    assert!(refusal.contains("vk_memory_type_index"), "{refusal}");
}

#[test]
fn an_opaque_handle_pixel_buffer_reads_its_export_contract() {
    let response = serde_json::json!({
        "width": 4, "height": 2, "plane_sizes": [64], "handle_type": "opaque_fd",
        "vk_memory_type_index": 7,
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
    });
    let pixel_buffer =
        CheckedOutPixelBuffer::from_check_out("s", &response, vec![a_handle()]).unwrap();
    assert!(matches!(
        pixel_buffer.memory,
        CheckedOutPixelBufferMemory::OpaqueHandle { vk_memory_type_index: 7, exporting_device_uuid, .. }
            if exporting_device_uuid[15] == 0xff
    ));
}

#[test]
fn plane_sizes_that_do_not_match_the_delivered_handles_are_refused() {
    let response = serde_json::json!({
        "width": 4, "height": 2, "plane_sizes": [64, 32], "handle_type": "opaque_fd",
        "vk_memory_type_index": 7,
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
    });
    let refusal = CheckedOutPixelBuffer::from_check_out("s", &response, vec![a_handle()])
        .err()
        .expect("refused");
    assert!(
        refusal.contains("1 plane handles but 2 plane sizes"),
        "{refusal}"
    );
}

#[test]
fn a_plane_that_is_not_a_whole_number_of_rows_is_refused() {
    let response = serde_json::json!({
        "width": 4, "height": 3, "plane_sizes": [64], "handle_type": "opaque_fd",
        "vk_memory_type_index": 7,
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
    });
    let refusal = CheckedOutPixelBuffer::from_check_out("s", &response, vec![a_handle()])
        .err()
        .expect("refused");
    assert!(
        refusal.contains("not a whole number of 3 rows"),
        "{refusal}"
    );
}

#[test]
fn trailing_timeline_handles_are_split_off_the_plane_handles() {
    let response = serde_json::json!({"has_produce_done_fd": true, "has_consume_done_fd": true});
    let handles = SurfaceShareCheckOutHandles::split_off_the_timeline_handles(
        &response,
        vec![a_handle(), a_handle(), a_handle()],
    )
    .unwrap();
    assert_eq!(handles.plane_handles.len(), 1);
    assert!(handles.produce_done_handle.is_some() && handles.consume_done_handle.is_some());
}

#[test]
fn fewer_handles_than_the_registration_promises_are_refused() {
    let response = serde_json::json!({"has_produce_done_fd": true});
    let refusal =
        SurfaceShareCheckOutHandles::split_off_the_timeline_handles(&response, vec![a_handle()])
            .err()
            .expect("refused");
    assert!(refusal.contains("fewer than the 2"), "{refusal}");
}

#[test]
fn a_device_uuid_reads_from_its_hex_spelling() {
    assert_eq!(
        device_uuid_of_its_hex_spelling("000102030405060708090a0b0c0d0e0f"),
        Some([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15])
    );
    assert_eq!(device_uuid_of_its_hex_spelling("00"), None);
    assert_eq!(
        device_uuid_of_its_hex_spelling("zz0102030405060708090a0b0c0d0e0f"),
        None
    );
}

#[cfg(windows)]
#[test]
fn memory_that_crossed_as_a_dma_buf_is_refused_by_name() {
    let refusal = CheckedOutTexture::from_check_out(
        "s",
        &texture_check_out_response("dma_buf"),
        vec![a_handle()],
    )
    .err()
    .expect("refused");
    assert!(refusal.contains(r#"handle type "dma_buf""#), "{refusal}");
}
