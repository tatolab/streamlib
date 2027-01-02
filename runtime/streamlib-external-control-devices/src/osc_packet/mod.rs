// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The messages of an OSC 1.0 packet, read as control moves. A packet may come from any program
//! that reaches the port, so nothing it says sizes an allocation or a recursion.

use streamlib_runtime_client_contract::local_api_wire_contract::ExternalControl;

use crate::ExternalControlMove;

#[cfg(test)]
mod tests;

/// How deep a bundle may hold bundles; a packet that goes deeper is refused.
const DEEPEST_BUNDLE: usize = 8;

/// What every bundle begins with.
const BUNDLE_TAG: &[u8] = b"#bundle\0";

/// The bytes of the time a bundle names after its tag, which is not waited for.
const BUNDLE_TIME_TAG_BYTES: usize = 8;

/// Why a packet was not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OscPacketRefused {
    /// It ends inside something it began.
    #[error("the OSC packet is cut short")]
    CutShort,
    /// An address or a type tag string is not text, or an address does not begin with `/`.
    #[error("the OSC packet holds an address or a type tag string that is not one")]
    NotAnAddressOrTypeTags,
    /// An argument has a type OSC 1.0 does not name, so what follows it cannot be found.
    #[error("the OSC packet holds an argument of an unknown type")]
    UnknownArgumentType,
    /// Its bundles hold bundles too deep.
    #[error("the OSC packet holds bundles more than {DEEPEST_BUNDLE} deep")]
    BundlesTooDeep,
}

/// Every control `packet` moves, in order: for each message one for each argument that is a number
/// or says true or false, or one press for a message with no such argument.
pub fn the_moves_an_osc_packet_holds(
    packet: &[u8],
) -> Result<Vec<ExternalControlMove>, OscPacketRefused> {
    let mut moves = Vec::new();
    read_an_element(packet, DEEPEST_BUNDLE, &mut moves)?;
    Ok(moves)
}

fn read_an_element(
    element: &[u8],
    bundles_left: usize,
    moves: &mut Vec<ExternalControlMove>,
) -> Result<(), OscPacketRefused> {
    let Some(after_the_tag) = element.strip_prefix(BUNDLE_TAG) else {
        return read_a_message(element, moves);
    };
    let bundles_left = bundles_left
        .checked_sub(1)
        .ok_or(OscPacketRefused::BundlesTooDeep)?;
    let mut elements = BytesLeftToRead(after_the_tag);
    elements.take(BUNDLE_TIME_TAG_BYTES)?;
    while !elements.0.is_empty() {
        let size = usize::try_from(u32::from_be_bytes(elements.take_array()?))
            .map_err(|_| OscPacketRefused::CutShort)?;
        read_an_element(elements.take(size)?, bundles_left, moves)?;
    }
    Ok(())
}

fn read_a_message(
    message: &[u8],
    moves: &mut Vec<ExternalControlMove>,
) -> Result<(), OscPacketRefused> {
    let mut left = BytesLeftToRead(message);
    let address = left.take_text()?;
    if !address.starts_with('/') {
        return Err(OscPacketRefused::NotAnAddressOrTypeTags);
    }
    let type_tags = if left.0.is_empty() {
        ""
    } else {
        left.take_text()?
            .strip_prefix(',')
            .ok_or(OscPacketRefused::NotAnAddressOrTypeTags)?
    };
    let mut numbers = Vec::new();
    let mut holds_a_number = false;
    for (argument, type_tag) in type_tags
        .chars()
        .filter(|type_tag| !matches!(type_tag, '[' | ']'))
        .enumerate()
    {
        let number = match type_tag {
            'i' => Some(f64::from(i32::from_be_bytes(left.take_array()?))),
            'f' => Some(f64::from(f32::from_be_bytes(left.take_array()?))),
            'd' => Some(f64::from_be_bytes(left.take_array()?)),
            'h' => Some(the_nearest_double(i64::from_be_bytes(left.take_array()?))),
            'T' => Some(1.0),
            'F' => Some(0.0),
            'N' | 'I' => None,
            's' | 'S' => {
                left.take_text()?;
                None
            }
            'b' => {
                let size = usize::try_from(u32::from_be_bytes(left.take_array()?))
                    .map_err(|_| OscPacketRefused::CutShort)?;
                left.take_padded(size)?;
                None
            }
            't' => {
                left.take(8)?;
                None
            }
            'c' | 'r' | 'm' => {
                left.take(4)?;
                None
            }
            _ => return Err(OscPacketRefused::UnknownArgumentType),
        };
        holds_a_number |= number.is_some();
        if let Some(number) = number.filter(|number| number.is_finite()) {
            numbers.push((argument, number));
        }
    }
    let of_an_argument = |argument, position, is_a_press_with_no_release| ExternalControlMove {
        control: ExternalControl::Osc {
            address: address.to_owned(),
            argument,
        },
        position,
        is_a_press_with_no_release,
        source: None,
    };
    if holds_a_number {
        moves.extend(
            numbers
                .into_iter()
                .map(|(argument, number)| of_an_argument(argument, number, false)),
        );
    } else {
        moves.push(of_an_argument(0, 1.0, true));
    }
    Ok(())
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a control's position needs no more than a double holds"
)]
fn the_nearest_double(number: i64) -> f64 {
    number as f64
}

/// The bytes of a packet not read yet.
struct BytesLeftToRead<'packet>(&'packet [u8]);

impl<'packet> BytesLeftToRead<'packet> {
    fn take(&mut self, count: usize) -> Result<&'packet [u8], OscPacketRefused> {
        let (taken, left) = self
            .0
            .split_at_checked(count)
            .ok_or(OscPacketRefused::CutShort)?;
        self.0 = left;
        Ok(taken)
    }

    fn take_array<const COUNT: usize>(&mut self) -> Result<[u8; COUNT], OscPacketRefused> {
        self.take(COUNT)?
            .try_into()
            .map_err(|_| OscPacketRefused::CutShort)
    }

    /// Take `count` bytes and the zeros after them up to a multiple of four.
    fn take_padded(&mut self, count: usize) -> Result<&'packet [u8], OscPacketRefused> {
        let padded = count
            .checked_next_multiple_of(4)
            .ok_or(OscPacketRefused::CutShort)?;
        self.take(padded)?
            .get(..count)
            .ok_or(OscPacketRefused::CutShort)
    }

    /// Take a string, which ends at its first zero and is padded with more.
    fn take_text(&mut self) -> Result<&'packet str, OscPacketRefused> {
        let length = self
            .0
            .iter()
            .position(|byte| *byte == 0)
            .ok_or(OscPacketRefused::CutShort)?;
        let text = self
            .take_padded(length + 1)?
            .get(..length)
            .ok_or(OscPacketRefused::CutShort)?;
        std::str::from_utf8(text).map_err(|_| OscPacketRefused::NotAnAddressOrTypeTags)
    }
}
