// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When each thread that runs a node of a recorded project was on a processor core, and when it
//! wanted one and had none. Other programs are not seen: an ordinary user may not see them.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::num::NonZeroU32;

use streamlib_runtime_client_contract::local_api_wire_contract::HowThreadsWereSeenOnTheirCores;

use super::performance_recorder_of_one_project::RowOfANodeInRecordings;

/// What a thread did with a core.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(any(target_os = "linux", test)),
    allow(dead_code, reason = "only Linux tells an ordinary user")
)]
pub(crate) enum WhatAThreadDid {
    WentOnIt,
    /// It had nothing to do until something it waits for.
    LeftItToWait,
    /// The system gave the core to another thread, though it had more to do.
    WasTakenOffIt,
}

/// One change of a thread, on the core `core`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChangeOfAThreadOnItsCore {
    /// On the machine's monotonic clock.
    pub(crate) at_ns: u64,
    pub(crate) core: u32,
    pub(crate) did: WhatAThreadDid,
}

/// What is seen of a thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(any(target_os = "linux", test)),
    allow(dead_code, reason = "only Linux tells an ordinary user")
)]
pub(crate) enum SeenOfAThread {
    Changed(ChangeOfAThreadOnItsCore),
    /// This many changes happened that are not told.
    Lost(u64),
    /// The thread ended, which nothing follows.
    Ended {
        at_ns: u64,
    },
}

/// Sees one thread go on a core and off it.
pub(crate) trait SeesAThreadOnItsCore: std::fmt::Debug + Send {
    /// Hand `take` all that was seen since this last did, in order.
    fn take_what_was_seen(&mut self, take: &mut dyn FnMut(SeenOfAThread));
}

/// Begins to see the thread of a number, `None` where it is there no longer; refused where the
/// system does not let it.
pub(super) type BeginsToSeeAThread =
    fn(NonZeroU32) -> std::io::Result<Option<Box<dyn SeesAThreadOnItsCore>>>;

/// What sees a thread on its core on this platform; `None` where nothing does for an ordinary user.
pub(super) fn what_sees_a_thread_here() -> Option<BeginsToSeeAThread> {
    #[cfg(target_os = "linux")]
    return Some(|thread| {
        crate::linux::core_switches_of_a_thread::CoreSwitchesOfAThread::of_the_thread(thread)
            .map(|seen| seen.map(|seen| Box::new(seen) as Box<dyn SeesAThreadOnItsCore>))
    });
    #[cfg(not(target_os = "linux"))]
    None
}

/// A thread that runs the node of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct ThreadOfANode {
    pub(super) row: RowOfANodeInRecordings,
    /// The kernel's number of it.
    pub(super) number: NonZeroU32,
}

/// Where a thread was for a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhereAThreadWas {
    OnTheCore(u32),
    /// Off every core, with more to do.
    WaitingForACore,
    /// On a core or off one, which nothing told of.
    NotSeen,
}

/// A time a thread was in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TimeOfAThread {
    pub(super) thread: ThreadOfANode,
    pub(super) was: WhereAThreadWas,
    /// On the machine's monotonic clock.
    pub(super) from_ns: u64,
    pub(super) to_ns: u64,
}

impl TimeOfAThread {
    fn of(thread: ThreadOfANode, (was, from_ns, to_ns): (WhereAThreadWas, u64, u64)) -> Self {
        Self {
            thread,
            was,
            from_ns,
            to_ns,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum WhereAThreadIs {
    In(WhereAThreadWas),
    WaitingForSomething,
    /// Where it was as it began to be seen, which its first change tells.
    WhereItWasFirstSeen,
}

#[derive(Debug)]
struct ThreadSeen {
    sees: Box<dyn SeesAThreadOnItsCore>,
    is: WhereAThreadIs,
    since_ns: u64,
}

impl ThreadSeen {
    /// Note that it `is` somewhere else from `at_ns` on, and answer where it was until then, where
    /// that is told.
    fn moves(&mut self, is: WhereAThreadIs, at_ns: u64) -> Option<(WhereAThreadWas, u64, u64)> {
        let from_ns = std::mem::replace(&mut self.since_ns, at_ns);
        match std::mem::replace(&mut self.is, is) {
            WhereAThreadIs::In(was) => Some((was, from_ns, at_ns.max(from_ns))),
            WhereAThreadIs::WaitingForSomething | WhereAThreadIs::WhereItWasFirstSeen => None,
        }
    }

    /// Where it was as it ended, or the recording did, at `at_ns`, where that is told.
    fn ends(&mut self, at_ns: u64) -> Option<(WhereAThreadWas, u64, u64)> {
        if matches!(self.is, WhereAThreadIs::WhereItWasFirstSeen) {
            self.is = WhereAThreadIs::In(WhereAThreadWas::NotSeen);
        }
        self.moves(WhereAThreadIs::WaitingForSomething, at_ns)
    }
}

/// Every thread that runs a node of the project while it is recorded, each seen from its first run
/// known until it ends.
#[derive(Debug)]
pub(super) struct ThreadsOfTheProjectOnTheirCores {
    begins_to_see: Option<BeginsToSeeAThread>,
    /// On the machine's monotonic clock.
    recording_began_at_ns: u64,
    /// `None` for one the system does not let this see.
    threads: BTreeMap<ThreadOfANode, Option<ThreadSeen>>,
    any_was_seen: bool,
    any_was_refused: bool,
}

impl ThreadsOfTheProjectOnTheirCores {
    /// Those of a recording that began at `recording_began_at_ns`, each seen by what
    /// `begins_to_see` answers.
    pub(super) fn seen_by(
        begins_to_see: Option<BeginsToSeeAThread>,
        recording_began_at_ns: u64,
    ) -> Self {
        Self {
            begins_to_see,
            recording_began_at_ns,
            threads: BTreeMap::new(),
            any_was_seen: false,
            any_was_refused: false,
        }
    }

    /// See each of `threads` from now on, which `now_ns` answers, those not seen yet, and hand
    /// `take` the time before that.
    pub(super) fn see(
        &mut self,
        threads: impl IntoIterator<Item = ThreadOfANode>,
        now_ns: impl Fn() -> u64,
        mut take: impl FnMut(TimeOfAThread),
    ) {
        let Some(begins_to_see) = self.begins_to_see else {
            return;
        };
        for thread in threads {
            let Entry::Vacant(not_seen_yet) = self.threads.entry(thread) else {
                continue;
            };
            match begins_to_see(thread.number) {
                Ok(Some(sees)) => {
                    let since_ns = now_ns();
                    not_seen_yet.insert(Some(ThreadSeen {
                        sees,
                        is: WhereAThreadIs::WhereItWasFirstSeen,
                        since_ns,
                    }));
                    self.any_was_seen = true;
                    take(TimeOfAThread {
                        thread,
                        was: WhereAThreadWas::NotSeen,
                        from_ns: self.recording_began_at_ns,
                        to_ns: since_ns.max(self.recording_began_at_ns),
                    });
                }
                Ok(None) => {}
                Err(refusal) => {
                    not_seen_yet.insert(None);
                    if !std::mem::replace(&mut self.any_was_refused, true) {
                        tracing::info!(
                            "A recording holds only the cores each run began and ended on, for \
                             the threads it is not let see go on a core and off it: {refusal}"
                        );
                    }
                }
            }
        }
    }

    /// Hand `take` each time a thread was somewhere told of that ended since this last did, and
    /// answer how many changes were lost.
    pub(super) fn take_the_times_that_ended(&mut self, mut take: impl FnMut(TimeOfAThread)) -> u64 {
        let mut lost_in_all = 0;
        self.threads.retain(|thread, seen| {
            let Some(seen) = seen else {
                return true;
            };
            let mut it_ended = false;
            let mut seen_since_this_last_did = Vec::new();
            seen.sees
                .take_what_was_seen(&mut |what| seen_since_this_last_did.push(what));
            for what in seen_since_this_last_did {
                let moved = match what {
                    SeenOfAThread::Changed(ChangeOfAThreadOnItsCore { at_ns, core, did }) => {
                        if matches!(seen.is, WhereAThreadIs::WhereItWasFirstSeen)
                            && did != WhatAThreadDid::WentOnIt
                        {
                            seen.is = WhereAThreadIs::In(WhereAThreadWas::OnTheCore(core));
                        }
                        let is = match did {
                            WhatAThreadDid::WentOnIt => {
                                WhereAThreadIs::In(WhereAThreadWas::OnTheCore(core))
                            }
                            WhatAThreadDid::LeftItToWait => WhereAThreadIs::WaitingForSomething,
                            WhatAThreadDid::WasTakenOffIt => {
                                WhereAThreadIs::In(WhereAThreadWas::WaitingForACore)
                            }
                        };
                        seen.moves(is, at_ns)
                    }
                    SeenOfAThread::Lost(lost) => {
                        lost_in_all += lost;
                        // From its last change known: when the next, lost, came is not.
                        seen.is = WhereAThreadIs::In(WhereAThreadWas::NotSeen);
                        None
                    }
                    SeenOfAThread::Ended { at_ns } => {
                        it_ended = true;
                        seen.ends(at_ns)
                    }
                };
                if let Some(time) = moved {
                    take(TimeOfAThread::of(*thread, time));
                }
            }
            !it_ended
        });
        lost_in_all
    }

    /// Hand `take` the time each thread is in as the recording ends at `now_ns`, and see none any
    /// longer.
    pub(super) fn end_each_time_under_way(
        &mut self,
        now_ns: u64,
        mut take: impl FnMut(TimeOfAThread),
    ) {
        for (thread, seen) in std::mem::take(&mut self.threads) {
            if let Some(time) = seen.and_then(|mut seen| seen.ends(now_ns)) {
                take(TimeOfAThread::of(thread, time));
            }
        }
    }

    /// How the project's threads were seen so far.
    pub(super) fn how_they_were_seen(&self) -> HowThreadsWereSeenOnTheirCores {
        if self.begins_to_see.is_some() && !self.any_was_refused {
            HowThreadsWereSeenOnTheirCores::AtEachSwitch
        } else if self.any_was_seen {
            HowThreadsWereSeenOnTheirCores::AtEachSwitchOfSome
        } else {
            HowThreadsWereSeenOnTheirCores::AsEachRunBeganAndEnded
        }
    }
}

#[cfg(test)]
mod tests;
