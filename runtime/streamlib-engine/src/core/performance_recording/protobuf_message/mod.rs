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

/// What stands before the length of a field of number `field` whose value is that many bytes.
pub(super) const fn tag_of_a_length_delimited_field(field: u64) -> u64 {
    field << 3 | WIRE_TYPE_LENGTH_DELIMITED
}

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
        self.append_varint(tag_of_a_length_delimited_field(field));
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
    /// The bits of a number of 8 bytes.
    Fixed64(u64),
    /// The bits of a number of 4 bytes.
    Fixed32(u32),
}

/// The fields of the protobuf message `encoded`, each with its number, in order, ending in a
/// `None` where it is not a whole message.
pub(super) fn protobuf_fields_of(
    mut encoded: &[u8],
) -> impl Iterator<Item = Option<(u64, ProtobufFieldValue<'_>)>> {
    std::iter::from_fn(move || {
        if encoded.is_empty() {
            return None;
        }
        let field = take_a_field(&mut encoded);
        if field.is_none() {
            encoded = &[];
        }
        Some(field)
    })
}

fn take_a_field<'a>(encoded: &mut &'a [u8]) -> Option<(u64, ProtobufFieldValue<'a>)> {
    let tag = take_a_varint(encoded)?;
    let value = match tag & 7 {
        WIRE_TYPE_VARINT => ProtobufFieldValue::Varint(take_a_varint(encoded)?),
        WIRE_TYPE_LENGTH_DELIMITED => {
            let length = usize::try_from(take_a_varint(encoded)?).ok()?;
            ProtobufFieldValue::Bytes(encoded.split_off(..length)?)
        }
        WIRE_TYPE_64_BITS => {
            let (bits, rest) = encoded.split_first_chunk()?;
            *encoded = rest;
            ProtobufFieldValue::Fixed64(u64::from_le_bytes(*bits))
        }
        WIRE_TYPE_32_BITS => {
            let (bits, rest) = encoded.split_first_chunk()?;
            *encoded = rest;
            ProtobufFieldValue::Fixed32(u32::from_le_bytes(*bits))
        }
        _ => return None,
    };
    Some((tag >> 3, value))
}

/// The text `encoded` with no control character: whoever wrote a project named what is in it, and
/// a window, an agent or a terminal reads it.
pub(super) fn text_without_control_characters_of(encoded: &[u8]) -> String {
    String::from_utf8_lossy(encoded)
        .chars()
        .map(|character| if character == '\n' { ' ' } else { character })
        .filter(|character| !character.is_control())
        .collect()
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
    let Ok(read) =
        read_a_varint(|| Ok::<_, std::convert::Infallible>(encoded.split_off_first().copied()));
    match read {
        VarintRead::Whole(value) => Some(value),
        VarintRead::CutShort | VarintRead::TooLong => None,
    }
}

/// What the bytes a varint is read from hold.
pub(super) enum VarintRead {
    Whole(u64),
    CutShort,
    /// It goes on past the bytes any number takes.
    TooLong,
}

/// The varint `next_byte` hands over a byte at a time, `None` after the last.
pub(super) fn read_a_varint<Failure>(
    mut next_byte: impl FnMut() -> Result<Option<u8>, Failure>,
) -> Result<VarintRead, Failure> {
    let mut value = 0;
    for shift in (0..u64::BITS).step_by(7) {
        let Some(byte) = next_byte()? else {
            return Ok(VarintRead::CutShort);
        };
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(VarintRead::Whole(value));
        }
    }
    Ok(VarintRead::TooLong)
}

#[cfg(test)]
mod tests;
