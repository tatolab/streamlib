// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The macOS peer of the Linux texture checkout: a surface-share `check_out`
//! over the Mach service, read into a texture's typed fields and the port
//! rights its IOSurface and timeline edges crossed as.

use crate::check_out_answer::{
    current_image_layout_of_a_texture_check_out, format_wire_name_of_a_check_out,
    layout_publish_answered, registration_states, release_check_out_answered,
    required_positive_u32_check_out_metadata_field, vk_image_usage_of_a_texture_check_out,
    whether_the_process_asking_acquired_it_to_write,
};
use crate::macos::{
    OwnedMachSendRight, SURFACE_SHARE_HAS_CONSUME_DONE_PORT, SURFACE_SHARE_HAS_PRODUCE_DONE_PORT,
    SurfaceShareMachServiceConnection,
};
use crate::{refusal_the_surface_share_service_answered, resource_type_of_a_check_out};

/// A checked-out texture: the image its registration describes, the
/// IOSurface it is created over and its timeline edges, as port rights.
pub struct CheckedOutTexture {
    pub width: u32,
    pub height: u32,
    /// The wire name of the texture format (`"rgba8_unorm"`, …).
    pub format_wire_name: String,
    /// The `VkImageLayout` its last user published, `UNDEFINED` (0) when
    /// none has.
    pub current_image_layout: i32,
    pub vk_image_usage_flags: u32,
    /// Whether the process that checked it out acquired the texture to write
    /// it, so that it may be drawn into here; `None` where the answer does not
    /// state it.
    pub the_process_asking_acquired_it_to_write: Option<bool>,
    /// A send right naming the texture's IOSurface.
    pub iosurface_port: OwnedMachSendRight,
    /// The producer's produce-done shared event, when the registration
    /// carries one.
    pub produce_done_timeline_port: Option<OwnedMachSendRight>,
    /// The consumers' consume-done shared event, when the registration
    /// carries one.
    pub consume_done_timeline_port: Option<OwnedMachSendRight>,
}

impl CheckedOutTexture {
    /// Read a texture's `check_out` answer and the ports it carried: the
    /// IOSurface first, then each timeline edge the answer flags.
    pub fn from_check_out(
        surface_id: &str,
        response: &serde_json::Value,
        received_ports: Vec<OwnedMachSendRight>,
    ) -> Result<Self, String> {
        let handle_type = response
            .get("handle_type")
            .and_then(|value| value.as_str())
            .unwrap_or("iosurface");
        if handle_type != "iosurface" {
            return Err(format!(
                "texture {surface_id:?} is registered with handle type {handle_type:?}; a macOS \
                 texture crosses as an IOSurface"
            ));
        }
        let width = required_positive_u32_check_out_metadata_field(response, surface_id, "width")?;
        let height =
            required_positive_u32_check_out_metadata_field(response, surface_id, "height")?;
        let has_produce_done_port =
            registration_states(response, SURFACE_SHARE_HAS_PRODUCE_DONE_PORT);
        let has_consume_done_port =
            registration_states(response, SURFACE_SHARE_HAS_CONSUME_DONE_PORT);
        let ports_expected =
            1 + usize::from(has_produce_done_port) + usize::from(has_consume_done_port);
        let ports_received = received_ports.len();
        let mut received_ports = received_ports.into_iter();
        let (Some(iosurface_port), true) =
            (received_ports.next(), ports_received == ports_expected)
        else {
            return Err(format!(
                "texture {surface_id:?} arrived with {ports_received} port(s); its answer states \
                 {ports_expected}: the IOSurface and each timeline edge it flags"
            ));
        };
        let produce_done_timeline_port = has_produce_done_port
            .then(|| received_ports.next())
            .flatten();
        let consume_done_timeline_port = has_consume_done_port
            .then(|| received_ports.next())
            .flatten();
        Ok(Self {
            width,
            height,
            format_wire_name: format_wire_name_of_a_check_out(response),
            current_image_layout: current_image_layout_of_a_texture_check_out(
                surface_id, response,
            )?,
            vk_image_usage_flags: vk_image_usage_of_a_texture_check_out(response),
            the_process_asking_acquired_it_to_write:
                whether_the_process_asking_acquired_it_to_write(response),
            iosurface_port,
            produce_done_timeline_port,
            consume_done_timeline_port,
        })
    }
}

/// Claim the texture `surface_id` against producer reuse and read it. The
/// claim holds until [`release_check_out_on_surface_share`] on the same
/// connection, or until the connection closes.
pub fn check_out_texture_on_surface_share(
    surface_share_connection: &SurfaceShareMachServiceConnection,
    surface_id: &str,
) -> Result<CheckedOutTexture, String> {
    let (response, received_ports) =
        request_on_surface_share(surface_share_connection, surface_id, "check_out", None)?;
    if let Some(refusal) = refusal_the_surface_share_service_answered(&response) {
        return Err(format!(
            "the surface-share service refused check_out of {surface_id:?}: {refusal}"
        ));
    }
    match resource_type_of_a_check_out(&response) {
        "texture" => CheckedOutTexture::from_check_out(surface_id, &response, received_ports),
        other => Err(format!(
            "surface {surface_id:?} is registered as resource type {other:?}, not a texture"
        )),
    }
}

/// Publish the `VkImageLayout` a checked-out texture was left in, so its next
/// reader's acquire barrier names the right source layout.
pub fn publish_image_layout_on_surface_share(
    surface_share_connection: &SurfaceShareMachServiceConnection,
    surface_id: &str,
    current_image_layout: i32,
) -> Result<(), String> {
    let (response, _no_ports) = request_on_surface_share(
        surface_share_connection,
        surface_id,
        "update_layout",
        Some(current_image_layout),
    )?;
    layout_publish_answered(surface_id, &response)
}

/// Let go of one claim on `surface_id`, freeing its slot for its producer.
pub fn release_check_out_on_surface_share(
    surface_share_connection: &SurfaceShareMachServiceConnection,
    surface_id: &str,
) -> Result<(), String> {
    let (response, _no_ports) = request_on_surface_share(
        surface_share_connection,
        surface_id,
        "release_check_out",
        None,
    )?;
    release_check_out_answered(surface_id, &response)
}

/// One `op` on `surface_id`, carrying `current_image_layout` when given.
fn request_on_surface_share(
    surface_share_connection: &SurfaceShareMachServiceConnection,
    surface_id: &str,
    op: &str,
    current_image_layout: Option<i32>,
) -> Result<(serde_json::Value, Vec<OwnedMachSendRight>), String> {
    let mut request = serde_json::json!({"op": op, "surface_id": surface_id});
    if let Some(current_image_layout) = current_image_layout {
        request["current_image_layout"] = current_image_layout.into();
    }
    surface_share_connection
        .send_request_with_ports_answered_within(
            &request,
            Vec::new(),
            Some(SURFACE_SHARE_REQUEST_ANSWER_BUDGET),
        )
        .map_err(|request_failure| format!("{op} of {surface_id:?}: {request_failure}"))
}

/// How long one request may wait for the service's answer. It answers from
/// in-memory state, so this bounds only a service that has stopped answering.
const SURFACE_SHARE_REQUEST_ANSWER_BUDGET: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(test)]
mod tests;
