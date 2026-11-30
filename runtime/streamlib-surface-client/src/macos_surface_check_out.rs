// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The macOS peer of the Linux texture checkout: a surface-share `check_out`
//! over the Mach service, read into a texture's typed fields and the port
//! rights its IOSurface and timeline edges crossed as.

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
        let required_positive_u32 = |field: &str| {
            response
                .get(field)
                .and_then(|value| value.as_u64())
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
                .ok_or_else(|| format!("check_out of {surface_id:?} carried no usable {field}"))
        };
        let width = required_positive_u32("width")?;
        let height = required_positive_u32("height")?;
        let vk_image_usage_flags = required_positive_u32("vk_image_usage")?;
        let format_wire_name = response
            .get("format")
            .and_then(|value| value.as_str())
            .unwrap_or("unknown")
            .to_string();
        let current_image_layout_raw = response
            .get("current_image_layout")
            .and_then(|value| value.as_i64())
            .unwrap_or(0);
        let current_image_layout = i32::try_from(current_image_layout_raw).map_err(|_| {
            format!(
                "texture {surface_id:?} reports image layout {current_image_layout_raw}, which \
                 is not a VkImageLayout"
            )
        })?;
        let flags = |flag: &str| {
            response
                .get(flag)
                .and_then(|value| value.as_bool())
                .unwrap_or(false)
        };
        let has_produce_done_port = flags(SURFACE_SHARE_HAS_PRODUCE_DONE_PORT);
        let has_consume_done_port = flags(SURFACE_SHARE_HAS_CONSUME_DONE_PORT);
        let ports_expected =
            1 + usize::from(has_produce_done_port) + usize::from(has_consume_done_port);
        if received_ports.len() != ports_expected {
            return Err(format!(
                "texture {surface_id:?} arrived with {} port(s); its answer states {ports_expected}: \
                 the IOSurface and each timeline edge it flags",
                received_ports.len()
            ));
        }
        let mut received_ports = received_ports.into_iter();
        let iosurface_port = received_ports
            .next()
            .expect("the count was checked to include the IOSurface port");
        let produce_done_timeline_port = has_produce_done_port
            .then(|| received_ports.next())
            .flatten();
        let consume_done_timeline_port = has_consume_done_port
            .then(|| received_ports.next())
            .flatten();
        Ok(Self {
            width,
            height,
            format_wire_name,
            current_image_layout,
            vk_image_usage_flags,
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
    if let Some(refusal) = refusal_the_surface_share_service_answered(&response) {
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
    match refusal_the_surface_share_service_answered(&response) {
        Some(refusal) => Err(format!(
            "the surface-share service refused release_check_out of {surface_id:?}: {refusal}"
        )),
        None => Ok(()),
    }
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
mod tests {
    use super::*;

    fn texture_answer(has_produce_done: bool, has_consume_done: bool) -> serde_json::Value {
        serde_json::json!({
            "resource_type": "texture",
            "handle_type": "iosurface",
            "width": 64,
            "height": 32,
            "format": "rgba8_unorm",
            "vk_image_usage": 0x17,
            "current_image_layout": 5,
            SURFACE_SHARE_HAS_PRODUCE_DONE_PORT: has_produce_done,
            SURFACE_SHARE_HAS_CONSUME_DONE_PORT: has_consume_done,
        })
    }

    fn fresh_send_rights(count: usize) -> Vec<OwnedMachSendRight> {
        (0..count)
            .map(|_| {
                crate::OwnedMachReceiveRight::allocate()
                    .and_then(|receive_right| receive_right.make_send_right())
                    .expect("a send right is minted")
            })
            .collect()
    }

    #[test]
    fn a_texture_with_its_pair_reads_the_iosurface_then_each_edge() {
        let texture = CheckedOutTexture::from_check_out(
            "slot-1#4",
            &texture_answer(true, true),
            fresh_send_rights(3),
        )
        .expect("a texture with its pair reads");
        assert_eq!((texture.width, texture.height), (64, 32));
        assert_eq!(texture.format_wire_name, "rgba8_unorm");
        assert_eq!(texture.vk_image_usage_flags, 0x17);
        assert_eq!(texture.current_image_layout, 5);
        assert!(texture.produce_done_timeline_port.is_some());
        assert!(texture.consume_done_timeline_port.is_some());
    }

    #[test]
    fn a_texture_without_a_pair_carries_only_its_iosurface() {
        let texture = CheckedOutTexture::from_check_out(
            "one-off",
            &texture_answer(false, false),
            fresh_send_rights(1),
        )
        .expect("a texture without a pair reads");
        assert!(texture.produce_done_timeline_port.is_none());
        assert!(texture.consume_done_timeline_port.is_none());
    }

    /// Mental-revert: take the ports positionally without the flags, and a
    /// missing edge silently reads the next port as the wrong event.
    #[test]
    fn a_port_count_the_answer_does_not_state_is_refused() {
        let refusal = CheckedOutTexture::from_check_out(
            "slot-1#4",
            &texture_answer(true, true),
            fresh_send_rights(2),
        )
        .err()
        .expect("two ports for a flagged pair are refused");
        assert!(refusal.contains("arrived with 2 port(s)"), "{refusal}");
    }

    #[test]
    fn a_texture_that_did_not_cross_as_an_iosurface_is_refused() {
        let mut answer = texture_answer(false, false);
        answer["handle_type"] = "dma_buf".into();
        assert!(
            CheckedOutTexture::from_check_out("slot-1#4", &answer, fresh_send_rights(1)).is_err()
        );
    }
}
