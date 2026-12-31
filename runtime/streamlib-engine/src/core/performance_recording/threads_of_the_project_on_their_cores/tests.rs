// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

const THE_NODE: RowOfANodeInRecordings = RowOfANodeInRecordings(3);

#[derive(Debug)]
struct SeenInTurn(Vec<SeenOfAThread>);

impl SeesAThreadOnItsCore for SeenInTurn {
    fn take_what_was_seen(&mut self, take: &mut dyn FnMut(SeenOfAThread)) {
        self.0.drain(..).for_each(take);
    }
}

fn changed(at_ns: u64, core: u32, did: WhatAThreadDid) -> SeenOfAThread {
    SeenOfAThread::Changed(ChangeOfAThreadOnItsCore { at_ns, core, did })
}

fn thread(number: u32) -> ThreadOfANode {
    ThreadOfANode {
        row: THE_NODE,
        number,
    }
}

fn times_of(
    threads: &mut ThreadsOfTheProjectOnTheirCores,
) -> (Vec<(WhereAThreadWas, u64, u64)>, u64) {
    let mut times = Vec::new();
    let lost =
        threads.take_the_times_that_ended(|time| times.push((time.was, time.from_ns, time.to_ns)));
    (times, lost)
}

#[test]
fn a_thread_is_on_its_core_waiting_for_one_or_neither_and_unknown_past_what_was_lost() {
    use WhatAThreadDid::{LeftItToWait, WasTakenOffIt, WentOnIt};
    use WhereAThreadWas::{OnTheCore, WaitingForACore};
    let mut threads = ThreadsOfTheProjectOnTheirCores::seen_by(Some(|_| {
        Ok(Box::new(SeenInTurn(vec![
            changed(110, 2, LeftItToWait),
            changed(150, 5, WentOnIt),
            changed(170, 5, WasTakenOffIt),
            changed(175, 1, WentOnIt),
            SeenOfAThread::Lost(4),
            changed(300, 7, LeftItToWait),
            changed(310, 7, WentOnIt),
        ])))
    }));
    threads.see([thread(9)], 100);
    assert_eq!(
        times_of(&mut threads),
        (
            vec![
                (OnTheCore(2), 100, 110),
                (OnTheCore(5), 150, 170),
                (WaitingForACore, 170, 175),
            ],
            4
        )
    );
    let mut under_way = Vec::new();
    threads.end_each_time_under_way(400, |time| under_way.push(time));
    assert_eq!(
        under_way,
        [TimeOfAThread {
            thread: thread(9),
            was: OnTheCore(7),
            from_ns: 310,
            to_ns: 400
        }]
    );
}

#[test]
fn a_recording_says_how_much_the_system_let_it_see() {
    let seen_by = |begins_to_see: Option<BeginsToSeeAThread>| {
        let mut threads = ThreadsOfTheProjectOnTheirCores::seen_by(begins_to_see);
        threads.see([thread(1), thread(2)], 0);
        threads.how_they_were_seen()
    };
    const REFUSED: std::io::ErrorKind = std::io::ErrorKind::PermissionDenied;
    assert_eq!(
        seen_by(Some(|_| Ok(Box::new(SeenInTurn(Vec::new()))))),
        HowThreadsWereSeenOnTheirCores::AtEachSwitch
    );
    assert_eq!(
        seen_by(Some(|number| match number {
            1 => Ok(Box::new(SeenInTurn(Vec::new()))),
            _ => Err(REFUSED.into()),
        })),
        HowThreadsWereSeenOnTheirCores::AtEachSwitchOfSome
    );
    assert_eq!(
        seen_by(Some(|_| Err(REFUSED.into()))),
        HowThreadsWereSeenOnTheirCores::AsEachRunBeganAndEnded
    );
    assert_eq!(
        seen_by(None),
        HowThreadsWereSeenOnTheirCores::AsEachRunBeganAndEnded
    );
}
