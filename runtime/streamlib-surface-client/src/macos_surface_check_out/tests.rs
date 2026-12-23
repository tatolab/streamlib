// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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

#[test]
fn a_texture_states_whether_the_process_asking_acquired_it_to_write_or_nothing() {
    let stated_by = |stated: Option<serde_json::Value>| {
        let mut answer = texture_answer(false, false);
        if let Some(stated) = stated {
            answer[crate::SURFACE_SHARE_THE_PROCESS_ASKING_ACQUIRED_IT_TO_WRITE_FIELD] = stated;
        }
        CheckedOutTexture::from_check_out("slot-1#4", &answer, fresh_send_rights(1))
            .expect("a texture reads")
            .the_process_asking_acquired_it_to_write
    };
    assert_eq!(stated_by(Some(true.into())), Some(true));
    assert_eq!(stated_by(Some(false.into())), Some(false));
    assert_eq!(stated_by(None), None);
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
    assert!(CheckedOutTexture::from_check_out("slot-1#4", &answer, fresh_send_rights(1)).is_err());
}
