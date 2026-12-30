// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// The bytes of one protobuf message, a field appended at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ProtobufMessage {
    encoded: Vec<u8>,
}

/// A field's value is a varint.
const WIRE_TYPE_VARINT: u64 = 0;
/// A field's value is its length and then that many bytes.
const WIRE_TYPE_LENGTH_DELIMITED: u64 = 2;

impl ProtobufMessage {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn with_unsigned(mut self, field: u64, value: u64) -> Self {
        self.append_varint(field << 3 | WIRE_TYPE_VARINT);
        self.append_varint(value);
        self
    }

    /// An `int64` field, whose negative values take ten bytes.
    pub(super) fn with_signed(self, field: u64, value: i64) -> Self {
        self.with_unsigned(field, value as u64)
    }

    pub(super) fn with_text(self, field: u64, text: &str) -> Self {
        self.with_bytes(field, text.as_bytes())
    }

    pub(super) fn with_message(self, field: u64, message: &ProtobufMessage) -> Self {
        self.with_bytes(field, &message.encoded)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.encoded.is_empty()
    }

    pub(super) fn append_to(&self, bytes: &mut Vec<u8>) {
        bytes.extend_from_slice(&self.encoded);
    }

    fn with_bytes(mut self, field: u64, bytes: &[u8]) -> Self {
        self.append_varint(field << 3 | WIRE_TYPE_LENGTH_DELIMITED);
        self.append_varint(bytes.len() as u64);
        self.encoded.extend_from_slice(bytes);
        self
    }

    fn append_varint(&mut self, mut value: u64) {
        while value > 0x7f {
            self.encoded.push(value as u8 | 0x80);
            value >>= 7;
        }
        self.encoded.push(value as u8);
    }
}

#[cfg(test)]
mod tests {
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
                ProtobufMessage::new()
                    .with_message(3, &ProtobufMessage::new().with_unsigned(1, 150))
            ),
            [0x1a, 0x03, 0x08, 0x96, 0x01]
        );
    }
}
