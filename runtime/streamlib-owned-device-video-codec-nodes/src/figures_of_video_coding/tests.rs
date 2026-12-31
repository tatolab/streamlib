// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::{FiguresOfAVideoDecoder, FiguresOfAVideoEncoder, ShowsBlocksAndValues};

/// Everything a node showed, in order.
#[derive(Clone, Default)]
pub(crate) struct WhatANodeShowed(Rc<RefCell<BlocksAndValuesShown>>);

#[derive(Default)]
struct BlocksAndValuesShown {
    values: Vec<(String, f64)>,
    blocks_begun: usize,
    /// The number each block began as, in the order they ended.
    blocks_ended: Vec<(String, usize)>,
}

pub(crate) struct BlockShown {
    name: String,
    number: usize,
    shown_on: WhatANodeShowed,
}

impl Drop for BlockShown {
    fn drop(&mut self) {
        let ended = (std::mem::take(&mut self.name), self.number);
        self.shown_on.0.borrow_mut().blocks_ended.push(ended);
    }
}

impl ShowsBlocksAndValues for WhatANodeShowed {
    type TimedBlock = BlockShown;

    fn timed_block(&self, name: &str) -> BlockShown {
        let number = self.0.borrow().blocks_begun;
        self.0.borrow_mut().blocks_begun += 1;
        BlockShown {
            name: name.to_owned(),
            number,
            shown_on: self.clone(),
        }
    }

    fn report_value(&self, name: &str, value: f64) {
        self.0.borrow_mut().values.push((name.to_owned(), value));
    }
}

impl WhatANodeShowed {
    /// Every value shown under `name`.
    fn each(&self, name: &str) -> Vec<f64> {
        let shown = self.0.borrow();
        let of_the_name = shown.values.iter().filter(|(shown, _)| shown == name);
        of_the_name.map(|(_, value)| *value).collect()
    }

    /// The last value shown under `name`.
    pub(crate) fn last(&self, name: &str) -> f64 {
        *self.each(name).last().expect("the value was shown")
    }

    /// The number each block of `name` began as, in the order they ended.
    pub(crate) fn blocks_ended(&self, name: &str) -> Vec<usize> {
        let shown = self.0.borrow();
        let of_the_name = shown.blocks_ended.iter().filter(|(ended, _)| ended == name);
        of_the_name.map(|(_, number)| *number).collect()
    }
}

#[test]
fn bytes_a_second_are_those_of_the_last_whole_second_and_fall_to_none() {
    let shown = WhatANodeShowed::default();
    let mut figures = FiguresOfAVideoEncoder::from_zero(shown.clone());
    let begun = Instant::now();
    let after = |milliseconds| begun + Duration::from_millis(milliseconds);
    figures.show(after(1_000));
    figures.sent_a_picture(3_000);
    figures.show(after(1_500));
    figures.sent_a_picture(1_000);
    figures.show(after(3_000));
    figures.show(after(3_500));
    figures.show(after(4_000));
    assert_eq!(shown.each("bytes sent a second"), [0.0, 2_000.0, 0.0]);
}

/// Fail-without-fix: a decoder waiting for a full picture looks like one that is broken.
#[test]
fn a_decoder_tells_what_it_threw_away_from_what_it_lost() {
    let shown = WhatANodeShowed::default();
    let mut figures = FiguresOfAVideoDecoder::from_zero(shown.clone());
    figures.received_a_picture(10, 0);
    drop(figures.decoding_a_picture());
    figures.sent_a_picture();
    figures.received_a_picture(10, 3);
    figures.threw_a_picture_away();
    figures.received_a_picture(10, 0);
    figures.show(Instant::now());
    let last = [
        "pictures received",
        "pictures sent",
        "pictures lost",
        "pictures thrown away, waiting for a full picture",
    ]
    .map(|name| shown.last(name));
    assert_eq!(
        last,
        [3.0, 1.0, 4.0, 1.0],
        "the last one read came to no picture, and three never arrived"
    );
    assert_eq!(shown.blocks_ended("decode a picture"), [0]);
}
