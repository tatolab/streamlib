// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a video codec node shows of its pictures, live and in a recording: how long each took, how
//! many bytes a second they came to, and how many were lost. One of these outlives every session
//! opened on the node's thread, so a new setting starts no count again.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tatolab_module_sdk::{ModuleHost, ModuleHostTimedBlock};

#[cfg(test)]
pub(crate) mod tests;

const ENCODE_A_PICTURE: &str = "encode a picture";
const DECODE_A_PICTURE: &str = "decode a picture";
const CONVERT_AND_SEND: &str = "convert and send";

const PICTURES_RECEIVED: &str = "pictures received";
const PICTURES_SENT: &str = "pictures sent";
const PICTURES_BEING_ENCODED: &str = "pictures being encoded";
const PICTURES_LOST: &str = "pictures lost";
const PICTURES_THROWN_AWAY: &str = "pictures thrown away, waiting for a full picture";
const BYTES_SENT_A_SECOND: &str = "bytes sent a second";
const BYTES_RECEIVED_A_SECOND: &str = "bytes received a second";

const TIME_ON_THE_ENCODER: &str = "time on the video encoder, ms";
const TIME_ON_THE_DECODER: &str = "time on the video decoder, ms";

/// Where a node's blocks and values are shown.
pub trait ShowsBlocksAndValues {
    /// A block being timed, over as it is dropped.
    type TimedBlock;
    /// Time what this thread does until the answer is dropped, as the block `name`.
    fn timed_block(&self, name: &str) -> Self::TimedBlock;
    /// Show that what `name` names is `value` now.
    fn report_value(&self, name: &str, value: f64);
}

impl<'host> ShowsBlocksAndValues for &'host ModuleHost {
    type TimedBlock = ModuleHostTimedBlock<'host>;

    fn timed_block(&self, name: &str) -> Self::TimedBlock {
        ModuleHost::timed_block(self, name)
    }

    fn report_value(&self, name: &str, value: f64) {
        ModuleHost::report_value(self, name, value);
    }
}

/// The figures of a video encoder node.
pub struct FiguresOfAVideoEncoder<Shown: ShowsBlocksAndValues> {
    shown_on: Shown,
    received: u64,
    lost_on_the_link: u64,
    sent: u64,
    /// The block of each picture handed over and not back yet, oldest first.
    being_encoded: VecDeque<Shown::TimedBlock>,
    bytes: BytesEachSecond,
    values_shown: [ValueShownAsItChanges; 5],
}

impl<Shown: ShowsBlocksAndValues> FiguresOfAVideoEncoder<Shown> {
    /// Every figure at zero, so an encoder that loses nothing reads zero, not nothing.
    pub fn from_zero(shown_on: Shown) -> Self {
        let mut figures = Self {
            shown_on,
            received: 0,
            lost_on_the_link: 0,
            sent: 0,
            being_encoded: VecDeque::new(),
            bytes: BytesEachSecond::since(Instant::now()),
            values_shown: Default::default(),
        };
        figures.show(Instant::now());
        figures
    }

    /// A picture was read, `lost_on_the_link` having gone missing before it.
    pub fn received_a_picture(&mut self, lost_on_the_link: u64) {
        self.received += 1;
        self.lost_on_the_link += lost_on_the_link;
    }

    /// A picture goes to the encoder now.
    pub fn handed_over_a_picture(&mut self) {
        self.being_encoded
            .push_back(self.shown_on.timed_block(ENCODE_A_PICTURE));
    }

    /// The encoder did not take the picture handed over last.
    pub fn the_encoder_did_not_take_it(&mut self) {
        self.being_encoded.pop_back();
    }

    /// The encoder has `still_encoding` pictures left, so every older one is back.
    pub fn the_encoder_still_has(&mut self, still_encoding: usize) {
        let back = self.being_encoded.len().saturating_sub(still_encoding);
        self.being_encoded.drain(..back);
    }

    /// The GPU's own encoder took `nanoseconds` over a picture.
    pub fn the_encoder_itself_took(&self, nanoseconds: u64) {
        self.shown_on
            .report_value(TIME_ON_THE_ENCODER, nanoseconds as f64 / 1e6);
    }

    /// A picture left the node, `byte_count` bytes long.
    pub fn sent_a_picture(&mut self, byte_count: u64) {
        self.sent += 1;
        self.bytes.add(byte_count);
    }

    /// Show each figure that changed by `now`. A picture meant for the node is lost once it is
    /// neither sent nor being encoded, whatever became of it.
    pub fn show(&mut self, now: Instant) {
        let being_encoded = self.being_encoded.len() as u64;
        let meant_for_it = self.received + self.lost_on_the_link;
        let lost = meant_for_it.saturating_sub(self.sent + being_encoded);
        let [received, sent, encoding, lost_shown, bytes] = &mut self.values_shown;
        received.show(&self.shown_on, PICTURES_RECEIVED, self.received);
        sent.show(&self.shown_on, PICTURES_SENT, self.sent);
        encoding.show(&self.shown_on, PICTURES_BEING_ENCODED, being_encoded);
        lost_shown.show(&self.shown_on, PICTURES_LOST, lost);
        bytes.show(
            &self.shown_on,
            BYTES_SENT_A_SECOND,
            self.bytes.in_the_last_whole_second(now),
        );
    }
}

/// The figures of a video decoder node.
pub struct FiguresOfAVideoDecoder<Shown: ShowsBlocksAndValues> {
    shown_on: Shown,
    received: u64,
    lost_on_the_link: u64,
    sent: u64,
    thrown_away: u64,
    bytes: BytesEachSecond,
    values_shown: [ValueShownAsItChanges; 5],
}

impl<Shown: ShowsBlocksAndValues> FiguresOfAVideoDecoder<Shown> {
    /// Every figure at zero, so a decoder that loses nothing reads zero, not nothing.
    pub fn from_zero(shown_on: Shown) -> Self {
        let mut figures = Self {
            shown_on,
            received: 0,
            lost_on_the_link: 0,
            sent: 0,
            thrown_away: 0,
            bytes: BytesEachSecond::since(Instant::now()),
            values_shown: Default::default(),
        };
        figures.show(Instant::now());
        figures
    }

    /// An access unit of `byte_count` bytes was read, `lost_on_the_link` having gone missing before
    /// it.
    pub fn received_a_picture(&mut self, byte_count: usize, lost_on_the_link: u64) {
        self.received += 1;
        self.lost_on_the_link += lost_on_the_link;
        self.bytes.add(byte_count as u64);
    }

    /// The picture received last builds on one the decoder does not have, so it waits for the next
    /// that stands alone.
    pub fn threw_a_picture_away(&mut self) {
        self.thrown_away += 1;
    }

    /// The GPU's own decoder took `nanoseconds` over a picture.
    pub fn the_decoder_itself_took(&self, nanoseconds: u64) {
        self.shown_on
            .report_value(TIME_ON_THE_DECODER, nanoseconds as f64 / 1e6);
    }

    /// A decoded picture left the node.
    pub fn sent_a_picture(&mut self) {
        self.sent += 1;
    }

    /// Time the decode of a picture until the answer is dropped.
    pub fn decoding_a_picture(&self) -> Shown::TimedBlock {
        self.shown_on.timed_block(DECODE_A_PICTURE)
    }

    /// Time the conversion and sending of a decoded picture until the answer is dropped.
    pub fn converting_and_sending_a_picture(&self) -> Shown::TimedBlock {
        self.shown_on.timed_block(CONVERT_AND_SEND)
    }

    /// Show each figure that changed by `now`. A picture meant for the node is lost once it is
    /// neither sent nor thrown away, whatever became of it: each access unit read holds one.
    pub fn show(&mut self, now: Instant) {
        let meant_for_it = self.received + self.lost_on_the_link;
        let lost = meant_for_it.saturating_sub(self.sent + self.thrown_away);
        let [received, sent, lost_shown, thrown_away, bytes] = &mut self.values_shown;
        received.show(&self.shown_on, PICTURES_RECEIVED, self.received);
        sent.show(&self.shown_on, PICTURES_SENT, self.sent);
        lost_shown.show(&self.shown_on, PICTURES_LOST, lost);
        thrown_away.show(&self.shown_on, PICTURES_THROWN_AWAY, self.thrown_away);
        bytes.show(
            &self.shown_on,
            BYTES_RECEIVED_A_SECOND,
            self.bytes.in_the_last_whole_second(now),
        );
    }
}

/// A value shown again only once it is another.
#[derive(Debug, Default)]
struct ValueShownAsItChanges {
    last: Option<u64>,
}

impl ValueShownAsItChanges {
    fn show(&mut self, shown_on: &impl ShowsBlocksAndValues, name: &str, value: u64) {
        if self.last.replace(value) != Some(value) {
            shown_on.report_value(name, value as f64);
        }
    }
}

/// How many bytes went by in each second.
#[derive(Debug)]
struct BytesEachSecond {
    second_began: Instant,
    bytes_this_second: u64,
    in_the_last_whole_second: u64,
}

impl BytesEachSecond {
    fn since(now: Instant) -> Self {
        Self {
            second_began: now,
            bytes_this_second: 0,
            in_the_last_whole_second: 0,
        }
    }

    fn add(&mut self, byte_count: u64) {
        self.bytes_this_second += byte_count;
    }

    fn in_the_last_whole_second(&mut self, now: Instant) -> u64 {
        let elapsed = now.saturating_duration_since(self.second_began);
        if elapsed >= Duration::from_secs(1) {
            let bytes = std::mem::take(&mut self.bytes_this_second);
            self.in_the_last_whole_second = (bytes as f64 / elapsed.as_secs_f64()).round() as u64;
            self.second_began = now;
        }
        self.in_the_last_whole_second
    }
}
