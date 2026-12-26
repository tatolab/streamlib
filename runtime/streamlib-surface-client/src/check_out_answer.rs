// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The fields of a surface-share answer both wires carry alike: a
//! `check_out`'s extent, format, layout and usage, and whether an
//! `update_layout` or a `release_check_out` was taken. Only the handles that
//! ride beside them differ by platform.

use crate::refusal_the_surface_share_service_answered;

/// The `vk_image_usage` a texture registration that states none carries:
/// `TRANSFER_SRC | TRANSFER_DST | SAMPLED | STORAGE`.
pub const SURFACE_SHARE_TEXTURE_IMAGE_USAGE_DEFAULT: u32 = 0x0F;

/// The `check_out` answer field stating whether the process asking acquired the
/// surface to write it, and so may signal its `produce_done` timeline itself;
/// no other process may. On Windows none can: the handle every checkout
/// carries only waits. Left out where the surface has no such timeline in
/// the engine, and by a service that does not state it.
pub const SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD: &str =
    "the_process_asking_acquired_it_to_write";

/// What a `check_out` answer states of
/// [`SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD`]; `None` where it
/// states nothing.
pub(crate) fn whether_the_process_asking_acquired_it_to_write(
    response: &serde_json::Value,
) -> Option<bool> {
    response
        .get(SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD)?
        .as_bool()
}

/// A positive `u32` metadata field of `surface_id`'s `check_out` answer.
pub(crate) fn required_positive_u32_check_out_metadata_field(
    response: &serde_json::Value,
    surface_id: &str,
    field: &str,
) -> Result<u32, String> {
    response
        .get(field)
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0)
        .ok_or_else(|| format!("check_out of {surface_id:?} carried no usable {field}"))
}

/// Whether a registration or answer sets the boolean `flag`.
pub(crate) fn registration_states(registration: &serde_json::Value, flag: &str) -> bool {
    registration
        .get(flag)
        .and_then(|value| value.as_bool())
        .unwrap_or(false)
}

/// The wire name of the format a `check_out` answer states.
pub(crate) fn format_wire_name_of_a_check_out(response: &serde_json::Value) -> String {
    response
        .get("format")
        .and_then(|value| value.as_str())
        .unwrap_or("unknown")
        .to_string()
}

/// The `VkImageLayout` a texture's last user published, `UNDEFINED` (0) when
/// none has.
pub(crate) fn current_image_layout_of_a_texture_check_out(
    surface_id: &str,
    response: &serde_json::Value,
) -> Result<i32, String> {
    let current_image_layout_raw = response
        .get("current_image_layout")
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    i32::try_from(current_image_layout_raw).map_err(|_| {
        format!(
            "texture {surface_id:?} reports image layout {current_image_layout_raw}, which is \
             not a VkImageLayout"
        )
    })
}

/// The `VkImageUsageFlags` a texture registration states, or
/// [`SURFACE_SHARE_TEXTURE_IMAGE_USAGE_DEFAULT`] when it states none.
pub(crate) fn vk_image_usage_of_a_texture_check_out(response: &serde_json::Value) -> u32 {
    response
        .get("vk_image_usage")
        .and_then(|value| value.as_u64())
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(SURFACE_SHARE_TEXTURE_IMAGE_USAGE_DEFAULT)
}

/// Whether the service recorded the layout published for `surface_id`.
pub(crate) fn layout_publish_answered(
    surface_id: &str,
    response: &serde_json::Value,
) -> Result<(), String> {
    if let Some(refusal) = refusal_the_surface_share_service_answered(response) {
        return Err(format!(
            "the surface-share service refused the layout publish for {surface_id:?}: {refusal}"
        ));
    }
    match response.get("success").and_then(|value| value.as_bool()) {
        Some(true) => Ok(()),
        _ => Err(format!(
            "the surface-share service did not record the layout publish for {surface_id:?}"
        )),
    }
}

/// Whether the service let go of the claim on `surface_id`.
pub(crate) fn release_check_out_answered(
    surface_id: &str,
    response: &serde_json::Value,
) -> Result<(), String> {
    match refusal_the_surface_share_service_answered(response) {
        Some(refusal) => Err(format!(
            "the surface-share service refused release_check_out of {surface_id:?}: {refusal}"
        )),
        None => Ok(()),
    }
}
