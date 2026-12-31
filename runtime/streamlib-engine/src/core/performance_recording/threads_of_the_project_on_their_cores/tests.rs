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
        number: NonZeroU32::new(number).unwrap(),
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
    use WhereAThreadWas::{NotSeen, OnTheCore, WaitingForACore};
    let began_at_ns = 90;
    let begins_to_see: BeginsToSeeAThread = |_| {
        Ok(Some(Box::new(SeenInTurn(vec![
            changed(110, 2, LeftItToWait),
            changed(150, 5, WentOnIt),
            changed(170, 5, WasTakenOffIt),
            changed(175, 1, WentOnIt),
            SeenOfAThread::Lost(4),
            changed(300, 7, LeftItToWait),
            changed(310, 7, WentOnIt),
        ]))))
    };
    let mut threads = ThreadsOfTheProjectOnTheirCores::seen_by(Some(begins_to_see), began_at_ns);
    let mut before = Vec::new();
    threads.see([thread(9)], || 100, |time| before.push(time));
    assert_eq!(before, [TimeOfAThread::of(thread(9), (NotSeen, 90, 100))]);
    assert_eq!(
        times_of(&mut threads),
        (
            vec![
                (OnTheCore(2), 100, 110),
                (OnTheCore(5), 150, 170),
                (WaitingForACore, 170, 175),
                (NotSeen, 175, 300),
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
        let mut threads = ThreadsOfTheProjectOnTheirCores::seen_by(begins_to_see, 0);
        threads.see([thread(1), thread(2)], || 0, |_| ());
        threads.how_they_were_seen()
    };
    const REFUSED: std::io::ErrorKind = std::io::ErrorKind::PermissionDenied;
    assert_eq!(
        seen_by(Some(|number| Ok((number.get() == 1).then(
            || Box::new(SeenInTurn(Vec::new())) as Box<dyn SeesAThreadOnItsCore>
        )))),
        HowThreadsWereSeenOnTheirCores::AtEachSwitch,
        "one that is gone was not refused"
    );
    assert_eq!(
        seen_by(Some(|number| match number.get() {
            1 => Ok(Some(Box::new(SeenInTurn(Vec::new())))),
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

#[test]
fn a_thread_that_ends_is_on_no_core_after_it_and_one_that_never_changed_was_not_seen() {
    use WhereAThreadWas::{NotSeen, OnTheCore};
    let begins_to_see: BeginsToSeeAThread = |number| {
        Ok(Some(Box::new(SeenInTurn(match number.get() {
            1 => vec![
                changed(20, 6, WhatAThreadDid::WentOnIt),
                SeenOfAThread::Ended { at_ns: 30 },
            ],
            _ => Vec::new(),
        }))))
    };
    let mut threads = ThreadsOfTheProjectOnTheirCores::seen_by(Some(begins_to_see), 0);
    threads.see([thread(1), thread(2)], || 10, |_| ());
    assert_eq!(times_of(&mut threads), (vec![(OnTheCore(6), 20, 30)], 0));

    let mut seen_anew = Vec::new();
    threads.see(
        [thread(1), thread(2)],
        || 40,
        |time| seen_anew.push(time.thread),
    );
    assert_eq!(seen_anew, [thread(1)], "another thread may have its number");
    let mut under_way = Vec::new();
    threads.end_each_time_under_way(50, |time| under_way.push(time));
    assert!(under_way.contains(&TimeOfAThread::of(thread(2), (NotSeen, 10, 50))));
}
