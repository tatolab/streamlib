// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// The bytes of one protobuf message, a field appended at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ProtobufMessage {
    encoded: Vec<u8>,
}

/// A field's value is a varint.
const WIRE_TYPE_VARINT: u64 = 0;
/// A field's value is 8 bytes.
const WIRE_TYPE_64_BITS: u64 = 1;
/// A field's value is its length and then that many bytes.
const WIRE_TYPE_LENGTH_DELIMITED: u64 = 2;
/// A field's value is 4 bytes.
const WIRE_TYPE_32_BITS: u64 = 5;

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

    pub(super) fn with_double(self, field: u64, value: f64) -> Self {
        self.with_fixed_64(field, value.to_bits())
    }

    pub(super) fn with_fixed_64(mut self, field: u64, value: u64) -> Self {
        self.append_varint(field << 3 | WIRE_TYPE_64_BITS);
        self.encoded.extend_from_slice(&value.to_le_bytes());
        self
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

/// The value of one field of a protobuf message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProtobufFieldValue<'a> {
    Varint(u64),
    /// A text, a message, or packed numbers.
    Bytes(&'a [u8]),
    /// The bits of a fixed-size number.
    FixedSize,
}

/// The fields of the protobuf message `encoded`, each with its number, in order, or `None` when it
/// is not a whole message.
pub(super) fn protobuf_fields_of(mut encoded: &[u8]) -> Option<Vec<(u64, ProtobufFieldValue<'_>)>> {
    let mut fields = Vec::new();
    while !encoded.is_empty() {
        let tag = take_a_varint(&mut encoded)?;
        let value = match tag & 7 {
            WIRE_TYPE_VARINT => ProtobufFieldValue::Varint(take_a_varint(&mut encoded)?),
            WIRE_TYPE_LENGTH_DELIMITED => {
                let length = usize::try_from(take_a_varint(&mut encoded)?).ok()?;
                ProtobufFieldValue::Bytes(encoded.split_off(..length)?)
            }
            WIRE_TYPE_64_BITS => {
                encoded.split_off(..8)?;
                ProtobufFieldValue::FixedSize
            }
            WIRE_TYPE_32_BITS => {
                encoded.split_off(..4)?;
                ProtobufFieldValue::FixedSize
            }
            _ => return None,
        };
        fields.push((tag >> 3, value));
    }
    Some(fields)
}

/// The varints packed one after another in `encoded`, or `None` when the last is cut short.
pub(super) fn packed_varints_of(mut encoded: &[u8]) -> Option<Vec<u64>> {
    let mut varints = Vec::new();
    while !encoded.is_empty() {
        varints.push(take_a_varint(&mut encoded)?);
    }
    Some(varints)
}

fn take_a_varint(encoded: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..u64::BITS).step_by(7) {
        let byte = *encoded.split_off_first()?;
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests;
