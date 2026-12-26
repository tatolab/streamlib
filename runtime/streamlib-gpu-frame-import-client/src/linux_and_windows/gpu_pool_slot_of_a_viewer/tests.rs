// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd as _;

use super::*;

fn a_handle() -> SurfaceShareTransferredHandle {
    let (read_end, _write_end) = std::io::pipe().expect("a pipe opens");
    SurfaceShareTransferredHandle::from(read_end)
}

fn texture_import_reply(handle_type: &str, timeline_fds_named: bool) -> serde_json::Value {
    serde_json::json!({
        "resource_type": "texture", "width": 8, "height": 4, "format": "rgba8_unorm",
        "handle_type": handle_type, "vk_image_allocation_size": 4096,
        "drm_format_modifier": 0x0300_0000_0000_0010u64,
        "plane_offsets": [256], "plane_strides": [64],
        "vk_memory_type_index": 2,
        "exporting_device_uuid": "00112233445566778899aabbccddeeff",
        "has_produce_done_fd": timeline_fds_named,
        "has_consume_done_fd": timeline_fds_named,
    })
}

fn import_of(reply: &serde_json::Value, fd_count: usize) -> Result<GpuPoolSlotOfAViewer, String> {
    GpuPoolSlotOfAViewer::from_the_import_reply(
        "slot",
        reply,
        (0..fd_count).map(|_| a_handle()).collect(),
    )
}

#[cfg(target_os = "linux")]
#[test]
fn a_dma_buf_texture_slot_hands_a_display_its_modifier_and_plane_layout() {
    for (timeline_fds_named, fd_count) in [(false, 1), (true, 3)] {
        let pool_slot = import_of(
            &texture_import_reply("dma_buf", timeline_fds_named),
            fd_count,
        )
        .expect("a DMA-BUF texture slot imports");
        assert_eq!((pool_slot.width(), pool_slot.height()), (8, 4));
        assert_eq!(pool_slot.format_wire_name(), "rgba8_unorm");
        assert_eq!(pool_slot.bytes_per_row(), 64);
        assert_eq!(
            pool_slot.dma_buf_drm_format_modifier(),
            Some(0x0300_0000_0000_0010)
        );
        assert_eq!(pool_slot.opaque_handle_exporting_device_uuid(), None);
        let planes = pool_slot.dma_buf_planes().expect("DMA-BUF planes");
        let [plane] = planes.as_slice() else {
            panic!("one plane, got {}", planes.len());
        };
        assert!(plane.fd.as_raw_fd() >= 0);
        assert_eq!((plane.offset, plane.stride, plane.size), (256, 64, 3840));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_dma_buf_texture_slot_stating_no_row_pitch_for_a_plane_is_refused_by_count() {
    let mut reply = texture_import_reply("dma_buf", false);
    reply["plane_strides"] = serde_json::json!([]);
    let refusal = import_of(&reply, 1).err().expect("refused");
    assert!(
        refusal.contains("1 plane offset(s) and 0 row pitch(es)"),
        "{refusal}"
    );
}

#[test]
fn an_opaque_handle_texture_slot_names_its_device_and_refuses_a_cpu_read_by_its_tiling() {
    let pool_slot = import_of(&texture_import_reply("opaque_fd", false), 1)
        .expect("an opaque-handle texture slot imports");
    #[cfg(target_os = "linux")]
    {
        assert!(pool_slot.dma_buf_planes().is_none());
        assert_eq!(pool_slot.dma_buf_drm_format_modifier(), None);
    }
    assert_eq!(pool_slot.bytes_per_row(), 32);
    assert_eq!(
        pool_slot.opaque_handle_exporting_device_uuid(),
        Some([
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
            0xee, 0xff
        ])
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_dma_buf_pixel_buffer_slot_hands_a_display_linear_planes() {
    let reply = serde_json::json!({
        "resource_type": "pixel_buffer", "width": 4, "height": 2, "format": "bgra32",
        "handle_type": "dma_buf", "plane_sizes": [32],
    });
    let pool_slot = import_of(&reply, 1).expect("a pixel buffer slot imports");
    assert_eq!(
        pool_slot.dma_buf_drm_format_modifier(),
        Some(DRM_FORMAT_MOD_LINEAR)
    );
    let planes = pool_slot.dma_buf_planes().expect("DMA-BUF planes");
    let [plane] = planes.as_slice() else {
        panic!("one plane, got {}", planes.len());
    };
    assert_eq!((plane.offset, plane.stride, plane.size), (0, 16, 32));
}

#[test]
fn a_slot_of_another_resource_is_refused_by_its_registration() {
    let reply = serde_json::json!({
        "resource_type": "buffer", "width": 4, "height": 2, "plane_sizes": [32],
    });
    let refusal = import_of(&reply, 1).err().expect("refused");
    assert!(refusal.contains("registered as a \"buffer\""), "{refusal}");
}
