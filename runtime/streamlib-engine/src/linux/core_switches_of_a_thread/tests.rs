// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::core::media_clock::MediaClock;
use crate::core::performance_recording::number_of_this_thread;

#[test]
fn a_thread_that_sleeps_is_seen_off_its_core_until_it_wakes() {
    let (tell_its_number, its_number) = mpsc::channel();
    let (let_it_sleep, may_sleep) = mpsc::channel::<()>();
    let sleeper = std::thread::spawn(move || {
        tell_its_number.send(number_of_this_thread()).unwrap();
        may_sleep.recv().unwrap();
        let slept_from_ns = MediaClock::now().as_nanos() as u64;
        std::thread::sleep(Duration::from_millis(20));
        (slept_from_ns, MediaClock::now().as_nanos() as u64)
    });
    let thread = its_number.recv().unwrap().expect("Linux numbers a thread");
    let mut seen = match CoreSwitchesOfAThread::of_the_thread(thread) {
        Ok(seen) => seen.expect("the thread waits to be let sleep"),
        Err(refusal) => {
            eprintln!("this machine lets nobody see a thread on its core: {refusal}");
            let_it_sleep.send(()).unwrap();
            sleeper.join().unwrap();
            return;
        }
    };
    let_it_sleep.send(()).unwrap();
    let (slept_from_ns, woke_at_ns) = sleeper.join().unwrap();

    let mut changes = Vec::new();
    let mut ended_at_ns = None;
    seen.take_what_was_seen(&mut |seen| match seen {
        SeenOfAThread::Changed(change) => changes.push(change),
        SeenOfAThread::Lost(lost) => panic!("{lost} changes of one sleep were lost"),
        SeenOfAThread::Ended { at_ns } => ended_at_ns = Some(at_ns),
    });
    let asleep = changes
        .windows(2)
        .find(|pair| pair[0].did == WhatAThreadDid::LeftItToWait && pair[0].at_ns >= slept_from_ns)
        .expect("it left its core as it slept");
    assert_eq!(asleep[1].did, WhatAThreadDid::WentOnIt);
    assert!(asleep[1].at_ns - asleep[0].at_ns >= 19_000_000);
    assert!(asleep[1].at_ns <= woke_at_ns);
    assert!(ended_at_ns.expect("its end is seen") >= woke_at_ns);

    let mut again = 0;
    seen.take_what_was_seen(&mut |_| again += 1);
    assert_eq!(again, 0, "each is told once");
}

#[test]
fn a_thread_that_is_no_longer_there_is_not_seen() {
    let gone = std::thread::spawn(number_of_this_thread).join().unwrap();
    assert!(!matches!(
        CoreSwitchesOfAThread::of_the_thread(gone.unwrap()),
        Ok(Some(_))
    ));
}
