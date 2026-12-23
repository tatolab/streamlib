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
}

/// Whether `one` and `other` are one frame, however each may be read.
fn are_one_frame(one: &FrameNamedForAnImport, other: &FrameNamedForAnImport) -> bool {
    one.in_the_delta
        .names_the_same_frame_as(&other.in_the_delta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(generation: u64) -> FrameNamedForAnImport {
        FrameNamedForAnImport {
            in_the_delta: FrameProgramDeltaImportedSlot {
                pool: [7; 16],
                slot: 2,
                ready_or_previous: 1,
                generation,
            },
            surface_id: format!("camera#{generation}"),
        }
    }

    /// The surface id `named` answers for a tick that read `generation`, as an
    /// answer names it.
    fn read(named: &mut FramesNamedForOneImport, generation: u64) -> Option<String> {
        named.surface_id_of_the_frame_read(&FrameProgramDeltaImportedSlot {
            ready_or_previous: 0,
            ..frame(generation).in_the_delta
        })
    }

    /// Red with a tick never answered noting nothing: the frame it had the
    /// engine await is one nobody named.
    #[test]
    fn a_frame_named_in_a_tick_never_answered_is_known_once_a_later_one_reads_it() {
        let mut named = FramesNamedForOneImport::default();
        named.note_named(frame(1));
        named.note_named_in_a_tick_never_answered(frame(2));
        named.note_named(frame(3));

        assert_eq!(read(&mut named, 2).as_deref(), Some("camera#2"));
        assert_eq!(read(&mut named, 3).as_deref(), Some("camera#3"));
    }

    /// The engine reads frame 1 and awaits frame 2 as a tick names frame 1
    /// again and is never handled, so it still awaits frame 2.
    ///
    /// Red with that tick noting its frame as one that ran does: frame 1 is
    /// then the latest named, and reading it forgets frame 2.
    #[test]
    fn a_known_frame_named_again_in_a_tick_never_answered_keeps_the_awaited_one() {
        let mut named = FramesNamedForOneImport::default();
        named.note_named(frame(1));
        named.note_named(frame(2));
        named.note_named_in_a_tick_never_answered(frame(1));

        assert_eq!(read(&mut named, 1).as_deref(), Some("camera#1"));
        assert_eq!(read(&mut named, 2).as_deref(), Some("camera#2"));
    }

    /// Frame 3 is named again in a tick that is run and never answered, which
    /// reads frame 2 and awaits frame 3.
    ///
    /// Red with a frame already known left only at the place it had: frame 2
    /// was named after it, so reading frame 2 forgets frame 3.
    #[test]
    fn a_known_frame_a_tick_never_answered_has_awaited_outlives_the_one_it_read() {
        let mut named = FramesNamedForOneImport::default();
        for generation in [1, 2, 3, 2] {
            named.note_named(frame(generation));
            assert_eq!(read(&mut named, 1).as_deref(), Some("camera#1"));
        }
        named.note_named_in_a_tick_never_answered(frame(3));
        named.note_named(frame(4));

        assert_eq!(read(&mut named, 2).as_deref(), Some("camera#2"));
        assert_eq!(read(&mut named, 3).as_deref(), Some("camera#3"));
        assert_eq!(read(&mut named, 4).as_deref(), Some("camera#4"));
    }

    /// Red with nothing forgotten: a frame named before the one read is still
    /// known, and the frames named grow for as long as the program runs. Red
    /// with a frame nobody named forgetting every frame: frame 2 is not known
    /// after it.
    #[test]
    fn reading_a_frame_forgets_those_named_before_it_and_no_other() {
        let mut named = FramesNamedForOneImport::default();
        for generation in 1..=3 {
            named.note_named(frame(generation));
        }

        assert_eq!(read(&mut named, 2).as_deref(), Some("camera#2"));
        assert_eq!(read(&mut named, 1), None);
        assert_eq!(read(&mut named, 9), None, "nobody named it");
        assert_eq!(read(&mut named, 2).as_deref(), Some("camera#2"));
        assert_eq!(read(&mut named, 3).as_deref(), Some("camera#3"));
    }
}
