// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The frames a node named for one imported slot of a program, by which the
//! frame a tick says the slot read is known.

use streamlib::sdk::iceoryx2::FrameProgramDeltaImportedSlot;

use super::frame::FrameNamedForAnImport;

/// The frames named for one imported slot since the one it read last, that one
/// among them, the latest named last: a tick reads one of these. A frame named
/// again in a tick never answered is in it at both places.
///
/// Reading a frame forgets those named before it, so this grows by one entry
/// for each new frame named while the GPU has yet to finish one awaited write,
/// and is as long as that write is late.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FramesNamedForOneImport {
    oldest_first: Vec<FrameNamedForAnImport>,
}

impl FramesNamedForOneImport {
    /// Note `frame`, named in a tick that ran: the latest named, though it was
    /// named before.
    pub(crate) fn note_named(&mut self, frame: FrameNamedForAnImport) {
        self.oldest_first
            .retain(|earlier| !are_one_frame(earlier, &frame));
        self.oldest_first.push(frame);
    }

    /// Note `frame`, named in a tick whose answer never came: as the latest
    /// named, which it is if the engine ran the tick, and still at the place it
    /// had, which stands if the engine did not. Reading it goes by the earlier
    /// place, so it forgets no frame the engine may still await.
    pub(crate) fn note_named_in_a_tick_never_answered(&mut self, frame: FrameNamedForAnImport) {
        self.oldest_first.push(frame);
    }

    /// The surface id `read`, the frame an answer says the slot read, was named
    /// by, each frame named before it forgotten; `None`, and nothing forgotten,
    /// for a frame nobody named.
    pub(crate) fn surface_id_of_the_frame_read(
        &mut self,
        read: &FrameProgramDeltaImportedSlot,
    ) -> Option<String> {
        let place = self
            .oldest_first
            .iter()
            .position(|named| named.in_the_delta.names_the_same_frame_as(read))?;
        self.oldest_first.drain(..place);
        self.oldest_first
            .first()
            .map(|named| named.surface_id.clone())
    }

    /// The surface id of each frame kept, any of which a tick may read, the
    /// oldest first.
    pub(crate) fn surface_ids(&self) -> impl Iterator<Item = &str> {
        self.oldest_first
            .iter()
            .map(|named| named.surface_id.as_str())
    }
}

/// Whether `one` and `other` are one frame, however each may be read.
fn are_one_frame(one: &FrameNamedForAnImport, other: &FrameNamedForAnImport) -> bool {
    one.in_the_delta
        .names_the_same_frame_as(&other.in_the_delta)
}

#[cfg(test)]
mod tests;
