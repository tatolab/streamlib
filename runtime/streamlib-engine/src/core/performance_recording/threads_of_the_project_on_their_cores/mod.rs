// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When each thread that runs a node of a recorded project was on a processor core, and when it
//! wanted one and had none. Other programs are not seen: an ordinary user may not see them.

use std::collections::BTreeMap;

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
}

/// Sees one thread go on a core and off it.
pub(crate) trait SeesAThreadOnItsCore: std::fmt::Debug + Send {
    /// Hand `take` all that was seen since this last did, in order.
    fn take_what_was_seen(&mut self, take: &mut dyn FnMut(SeenOfAThread));
}

/// Begins to see the thread of a number; refused where the system does not let it.
pub(super) type BeginsToSeeAThread = fn(u32) -> std::io::Result<Box<dyn SeesAThreadOnItsCore>>;

/// What sees a thread on its core on this platform; `None` where nothing does for an ordinary user.
pub(super) fn what_sees_a_thread_here() -> Option<BeginsToSeeAThread> {
    #[cfg(target_os = "linux")]
    return Some(|thread| {
        crate::linux::core_switches_of_a_thread::CoreSwitchesOfAThread::of_the_thread(thread)
            .map(|seen| Box::new(seen) as Box<dyn SeesAThreadOnItsCore>)
    });
    #[cfg(not(target_os = "linux"))]
    None
}

/// A thread that runs the node of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct ThreadOfANode {
    pub(super) row: RowOfANodeInRecordings,
    /// The kernel's number of it.
    pub(super) number: u32,
}

/// Where a thread was for a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WhereAThreadWas {
    OnTheCore(u32),
    /// Off every core, with more to do.
    WaitingForACore,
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

#[derive(Debug, Clone, Copy)]
enum WhereAThreadIs {
    /// It has not changed since this moment, when it began to be seen.
    AsItWasAt(u64),
    /// Changes of it were lost.
    NotKnown,
    In(WhereAThreadWas, u64),
    WaitingForSomething,
}

#[derive(Debug)]
struct ThreadSeen {
    sees: Box<dyn SeesAThreadOnItsCore>,
    is: WhereAThreadIs,
}

/// Every thread that ran a node of the project while it was recorded, each seen from its first run
/// known.
#[derive(Debug)]
pub(super) struct ThreadsOfTheProjectOnTheirCores {
    begins_to_see: Option<BeginsToSeeAThread>,
    /// `None` for one the system does not let this see.
    threads: BTreeMap<ThreadOfANode, Option<ThreadSeen>>,
}

impl ThreadsOfTheProjectOnTheirCores {
    pub(super) fn seen_by(begins_to_see: Option<BeginsToSeeAThread>) -> Self {
        Self {
            begins_to_see,
            threads: BTreeMap::new(),
        }
    }

    /// See each of `threads` from `now_ns` on, those not seen yet.
    pub(super) fn see(&mut self, threads: impl IntoIterator<Item = ThreadOfANode>, now_ns: u64) {
        let Some(begins_to_see) = self.begins_to_see else {
            return;
        };
        for thread in threads {
            let none_was_refused = self.threads.values().all(Option::is_some);
            self.threads
                .entry(thread)
                .or_insert_with(|| match begins_to_see(thread.number) {
                    Ok(sees) => Some(ThreadSeen {
                        sees,
                        is: WhereAThreadIs::AsItWasAt(now_ns),
                    }),
                    Err(refusal) => {
                        if none_was_refused {
                            tracing::info!(
                                "A recording holds the core each run began and ended on, and not \
                                 when its thread was off one: the system refuses that to an \
                                 ordinary user ({refusal})"
                            );
                        }
                        None
                    }
                });
        }
    }

    /// Hand `take` each time a thread was on a core or waited for one that ended since this last
    /// did, and answer how many changes were lost.
    pub(super) fn take_the_times_that_ended(&mut self, mut take: impl FnMut(TimeOfAThread)) -> u64 {
        let mut lost_in_all = 0;
        for (thread, seen) in &mut self.threads {
            let Some(ThreadSeen { sees, is }) = seen else {
                continue;
            };
            sees.take_what_was_seen(&mut |seen| {
                let change = match seen {
                    SeenOfAThread::Changed(change) => change,
                    SeenOfAThread::Lost(lost) => {
                        lost_in_all += lost;
                        *is = WhereAThreadIs::NotKnown;
                        return;
                    }
                };
                let began = match (*is, change.did) {
                    // What it leaves first it was on as it began to be seen.
                    (
                        WhereAThreadIs::AsItWasAt(at_ns),
                        WhatAThreadDid::LeftItToWait | WhatAThreadDid::WasTakenOffIt,
                    ) => Some((WhereAThreadWas::OnTheCore(change.core), at_ns)),
                    (WhereAThreadIs::In(was, from_ns), _) => Some((was, from_ns)),
                    _ => None,
                };
                if let Some((was, from_ns)) = began {
                    take(TimeOfAThread {
                        thread: *thread,
                        was,
                        from_ns,
                        to_ns: change.at_ns.max(from_ns),
                    });
                }
                *is = match change.did {
                    WhatAThreadDid::WentOnIt => {
                        WhereAThreadIs::In(WhereAThreadWas::OnTheCore(change.core), change.at_ns)
                    }
                    WhatAThreadDid::LeftItToWait => WhereAThreadIs::WaitingForSomething,
                    WhatAThreadDid::WasTakenOffIt => {
                        WhereAThreadIs::In(WhereAThreadWas::WaitingForACore, change.at_ns)
                    }
                };
            });
        }
        lost_in_all
    }

    /// Hand `take` the time each thread is in as the recording ends at `now_ns`.
    pub(super) fn end_each_time_under_way(
        &mut self,
        now_ns: u64,
        mut take: impl FnMut(TimeOfAThread),
    ) {
        for (thread, seen) in &mut self.threads {
            let Some(seen) = seen else { continue };
            if let WhereAThreadIs::In(was, from_ns) = seen.is {
                seen.is = WhereAThreadIs::NotKnown;
                take(TimeOfAThread {
                    thread: *thread,
                    was,
                    from_ns,
                    to_ns: now_ns.max(from_ns),
                });
            }
        }
    }

    /// How the project's threads were seen so far.
    pub(super) fn how_they_were_seen(&self) -> HowThreadsWereSeenOnTheirCores {
        let seen = self.threads.values().filter(|seen| seen.is_some()).count();
        if self.begins_to_see.is_some() && seen == self.threads.len() {
            HowThreadsWereSeenOnTheirCores::AtEachSwitch
        } else if seen > 0 {
            HowThreadsWereSeenOnTheirCores::AtEachSwitchOfSome
        } else {
            HowThreadsWereSeenOnTheirCores::AsEachRunBeganAndEnded
        }
    }
}

#[cfg(test)]
mod tests;
