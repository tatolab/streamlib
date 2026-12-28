// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Both ends of the wire the per-runtime surface-sharing service answers: a Unix socket on Linux, a
//! named pipe on Windows and a raw Mach channel on macOS, all carrying the same JSON verbs and
//! fields beside the handles that name GPU memory.
//!
//! It depends on neither the runtime nor Vulkan, so a helper process links it alone.

mod check_out_answer;
mod gpu_pool_claim_table_hand_over;
mod published_frame_id_grammar;
mod viewed_frame;

pub use viewed_frame::{
    SURFACE_SHARE_FRAME_IMAGE_LAYOUT_FIELD, SURFACE_SHARE_IMPORT_VIEWED_FRAME_OP,
    SURFACE_SHARE_VIEWED_FRAME_IMPORTS_HELD_FIELD, SURFACE_SHARE_VIEWED_FRAME_READ_BY_FIELD,
    ViewedFrameReadBy,
};

pub use gpu_pool_claim_table_hand_over::{
    GpuPoolClaimTableHandOver, GpuPoolClaimTableRowLeasedToASlot,
    SURFACE_SHARE_CLAIM_TABLE_OF_GPU_POOL_OP, SURFACE_SHARE_CLAIMANT_COLUMN_FIELD,
    SURFACE_SHARE_GPU_POOL_FIELD, SURFACE_SHARE_HOLDS_POOL_SLOT_IMPORT_FIELD,
    SURFACE_SHARE_IMPORT_POOL_SLOT_OP, SURFACE_SHARE_POOL_SLOT_ROW_FIELD,
    SURFACE_SHARE_POOL_SLOT_ROW_LEASE_NUMBER_FIELD, SURFACE_SHARE_POOL_SLOTS_FIELD,
    SURFACE_SHARE_RETIRED_POOL_SLOTS_FIELD, gpu_pool_uuid_of_its_wire_name,
    gpu_pool_uuid_wire_name, refusal_the_surface_share_service_answered,
};

pub use published_frame_id_grammar::{
    pool_slot_key_of_surface_id, published_frame_id_of_pool_slot,
    split_pool_slot_and_frame_generation,
};

/// The resource type a `check_out` answer names; a registration that names
/// none is a pixel buffer.
pub fn resource_type_of_a_check_out(response: &serde_json::Value) -> &str {
    response
        .get("resource_type")
        .and_then(|value| value.as_str())
        .unwrap_or("pixel_buffer")
}

pub use check_out_answer::{
    SURFACE_SHARE_TEXTURE_IMAGE_USAGE_DEFAULT,
    SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD,
};

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
pub use linux::{
    read_with_fds_attached, recv_message_with_fds, send_message_with_fds, send_request_with_fds,
    write_all_with_fds_attached,
};

#[cfg(windows)]
pub mod windows_handles_shared_with_a_client_process;

#[cfg(any(target_os = "linux", windows))]
mod surface_share_connection;

#[cfg(any(target_os = "linux", windows))]
pub use surface_share_connection::{
    AcceptedSurfaceShareConnection, BorrowedSurfaceShareHandle, MAX_DMA_BUF_PLANES,
    MAX_SURFACE_SHARE_HANDLES, OwnedSurfaceShareHandle, ReceivedSurfaceShareRequest,
    SurfaceShareConnection, SurfaceShareListener, connect_to_surface_share,
    lend_a_surface_share_handle, send_request_with_handles,
};

#[cfg(any(target_os = "linux", windows))]
mod surface_check_out;

#[cfg(any(target_os = "linux", windows))]
pub use surface_check_out::{
    CheckedOutPixelBuffer, CheckedOutPixelBufferMemory, CheckedOutSurface, CheckedOutTexture,
    CheckedOutTextureMemory, SURFACE_SHARE_PIXEL_PLANE_STRIDES_FIELD, SurfaceShareCheckOutHandles,
    check_out_surface_on_surface_share, check_out_texture_on_surface_share,
    device_uuid_of_its_hex_spelling, publish_image_layout_on_surface_share,
    release_check_out_on_surface_share,
};

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::{
    MAX_SURFACE_SHARE_MACH_MESSAGE_JSON_BYTES, MAX_SURFACE_SHARE_MACH_MESSAGE_PORTS,
    OwnedMachPortSet, OwnedMachReceiveRight, OwnedMachSendRight, ReceivedSurfaceShareMachMessage,
    ReceivedSurfaceShareMachTraffic, SURFACE_SHARE_HAS_CONSUME_DONE_PORT,
    SURFACE_SHARE_HAS_PRODUCE_DONE_PORT, SURFACE_SHARE_MACH_CONNECT_MESSAGE_ID,
    SURFACE_SHARE_MACH_REPLY_MESSAGE_ID, SURFACE_SHARE_MACH_REQUEST_MESSAGE_ID,
    SURFACE_SHARE_MACH_SERVICE_ENVIRONMENT_VARIABLE, SURFACE_SHARE_OP_SIGNAL_CONSUME_DONE,
    SURFACE_SHARE_OP_TIMELINE_IMPORT_REFUSED, SurfaceShareMachMessageReceiveBuffer,
    SurfaceShareMachSenderAuditIdentity, SurfaceShareMachServiceConnection,
    check_in_surface_share_mach_service, receive_surface_share_mach_traffic,
    request_dead_name_notification, send_surface_share_mach_message,
};

#[cfg(target_os = "macos")]
mod macos_surface_check_out;

#[cfg(target_os = "macos")]
pub use macos_surface_check_out::{
    CheckedOutTexture, check_out_texture_on_surface_share, publish_image_layout_on_surface_share,
    release_check_out_on_surface_share,
};

#[cfg(target_os = "macos")]
mod metal_shared_event_mach_port;

#[cfg(target_os = "macos")]
pub use metal_shared_event_mach_port::{
    mach_send_right_of_metal_shared_event_handle, metal_shared_event_handle_of_mach_send_right,
};
