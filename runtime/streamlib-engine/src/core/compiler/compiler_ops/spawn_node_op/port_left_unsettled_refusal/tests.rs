// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::nodes::NodeInstance;

#[test]
fn a_node_whose_first_builds_settled_no_match_device_contract_is_refused_naming_the_port() {
    let node = a_device_matched_audio_consumer_whose_port_is(|mailboxes| {
        mailboxes.add_port_awaiting_its_device_stream_format(
            "audio",
            crate::iceoryx2::DeliveryProfile::ORDERED_DEPTH,
            crate::iceoryx2::ReadMode::ReadNextInOrder,
        )
    });

    let refusal = the_refusal_once_its_first_builds_landed_of(&node)
        .expect_err("nothing settled the sentinel");

    assert!(
        refusal.contains("match_device")
            && refusal.contains("first build of a")
            && refusal.contains("audio"),
        "the refusal must name the sentinel, where it resolves, and the port; got {refusal}"
    );
}

#[test]
fn a_node_whose_first_builds_settled_its_contract_is_not_refused() {
    let node = a_device_matched_audio_consumer_whose_port_is(|mailboxes| {
        mailboxes.add_port_awaiting_its_device_stream_format(
            "audio",
            crate::iceoryx2::DeliveryProfile::ORDERED_DEPTH,
            crate::iceoryx2::ReadMode::ReadNextInOrder,
        );
        mailboxes
            .settle_a_ports_device_matched_audio_window_contract(
                "audio",
                &crate::iceoryx2::AudioWindowContractMatchingADeviceStream {
                    device_stream_format: crate::core::context::AudioStreamFormat {
                        sample_rate: 48_000,
                        channels: 2,
                        sample_format: crate::core::context::AudioSampleFormat::F32,
                    },
                    window_size_in_per_channel_samples: 480,
                    hop_in_per_channel_samples: 480,
                },
            )
            .expect("a device format settles the contract");
    });

    the_refusal_once_its_first_builds_landed_of(&node)
        .expect("a settled port is not a wiring error");
}

#[test]
fn a_node_holding_no_input_mailboxes_is_not_refused() {
    use crate::core::nodes::GeneratedNode;

    crate::core::test_support::ensure_test_mocks_registered();
    let node = NodeInstance::new(Box::new(
        crate::core::test_support::MockOutputOnlyNode::Node::from_config(Default::default())
            .expect("the mock constructs from its default config"),
    ));

    the_refusal_once_its_first_builds_landed_of(&node)
        .expect("a node with no input mailboxes has no sentinel to settle");
}

/// What `node`, whose body declared no computed value, is refused for once its first builds
/// landed, which they did as its body ran.
fn the_refusal_once_its_first_builds_landed_of(
    node: &NodeInstance,
) -> std::result::Result<(), String> {
    let (_shutdown_tx, shutdown_rx) = crossbeam_channel::bounded(1);
    refuse_a_port_its_first_builds_left_awaiting_its_device_stream_format(
        node.iceoryx2_input_mailboxes_inner(),
        &Arc::new(ObservableNodeState::new(NodeState::Idle)),
        &shutdown_rx,
        &a_device_matched_node_type(),
        &NodeRunId::from("test.device-matched"),
    )
    .map(|watch| {
        assert!(
            watch.is_none(),
            "a node whose first builds landed is not watched"
        );
    })
}

fn a_device_matched_node_type() -> streamlib_node_schema::NodeClassImportPath {
    crate::core::test_support::MockDeviceMatchedAudioConsumerNode::Node::node_class_import_path()
}

/// The `match_device` mock, with its input mailboxes put into whatever state
/// `arrange` leaves them in.
fn a_device_matched_audio_consumer_whose_port_is(
    arrange: impl FnOnce(&crate::iceoryx2::InputMailboxesInner),
) -> NodeInstance {
    use crate::core::nodes::GeneratedNode;

    crate::core::test_support::ensure_test_mocks_registered();
    let mut node = NodeInstance::new(Box::new(
        crate::core::test_support::MockDeviceMatchedAudioConsumerNode::Node::from_config(
            Default::default(),
        )
        .expect("the mock constructs from its default config"),
    ));
    node.install_iceoryx2_resources()
        .expect("the mock accepts its iceoryx2 resources");
    arrange(
        &node
            .iceoryx2_input_mailboxes_inner()
            .expect("a windowed consumer holds input mailboxes"),
    );
    node
}
