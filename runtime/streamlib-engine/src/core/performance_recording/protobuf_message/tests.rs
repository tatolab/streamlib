// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{ProtobufFieldValue, ProtobufMessage, packed_varints_of, protobuf_fields_of};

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

fn fields_of(encoded: &[u8]) -> Option<Vec<(u64, ProtobufFieldValue<'_>)>> {
    protobuf_fields_of(encoded).collect()
}

#[test]
fn each_field_of_a_message_is_read_back_and_a_message_cut_short_is_none() {
    let mut encoded = Vec::new();
    ProtobufMessage::new()
        .with_unsigned(1, u64::MAX)
        .with_text(200, "testing")
        .append_to(&mut encoded);
    encoded.extend([0x09, 1, 2, 3, 4, 5, 6, 7, 8]);
    encoded.extend([0x0d, 1, 2, 3, 4]);

    assert_eq!(
        fields_of(&encoded),
        Some(vec![
            (1, ProtobufFieldValue::Varint(u64::MAX)),
            (200, ProtobufFieldValue::Bytes(b"testing")),
            (1, ProtobufFieldValue::Fixed64(0x0807_0605_0403_0201)),
            (1, ProtobufFieldValue::Fixed32(0x0403_0201)),
        ])
    );
    assert_eq!(fields_of(&encoded[..encoded.len() - 1]), None);
    assert_eq!(fields_of(&encoded[..15]), None);
    assert_eq!(fields_of(&[0x0b]), None, "a group is no field read");
}

#[test]
fn packed_varints_are_read_until_one_is_cut_short() {
    assert_eq!(packed_varints_of(&[0x96, 0x01, 0x02]), Some(vec![150, 2]));
    assert_eq!(packed_varints_of(&[0x02, 0x96]), None);
    assert_eq!(packed_varints_of(&[0xff; 11]), None);
}
