// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::ProtobufMessage;

/// The worked examples of protobuf's encoding guide: 150 in field 1, "testing" in field 2,
/// and -2 in an `int64` field 1.
#[test]
fn a_message_is_encoded_as_protobufs_encoding_guide_states() {
    let encoded = |message: ProtobufMessage| {
        let mut bytes = Vec::new();
        message.append_to(&mut bytes);
        bytes
    };
    assert_eq!(
        encoded(ProtobufMessage::new().with_unsigned(1, 150)),
        [0x08, 0x96, 0x01]
    );
    assert_eq!(
        encoded(ProtobufMessage::new().with_text(2, "testing")),
        [0x12, 0x07, 0x74, 0x65, 0x73, 0x74, 0x69, 0x6e, 0x67]
    );
    assert_eq!(
        encoded(ProtobufMessage::new().with_signed(1, -2)),
        [
            0x08, 0xfe, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01
        ]
    );
    assert_eq!(
        encoded(
            ProtobufMessage::new().with_message(3, &ProtobufMessage::new().with_unsigned(1, 150))
        ),
        [0x1a, 0x03, 0x08, 0x96, 0x01]
    );
}
