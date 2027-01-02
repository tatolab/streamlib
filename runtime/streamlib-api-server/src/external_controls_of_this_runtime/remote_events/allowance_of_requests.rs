// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many requests are taken: so many at once, and then so many a second.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Instant;

/// How many requests a project takes a second, and how many at once after a quiet second.
pub(super) const REQUESTS_A_SECOND_OF_A_PROJECT: u32 = 60;

/// How many connections one machine may make a second, whatever they ask.
const CONNECTIONS_A_SECOND_OF_A_MACHINE: u32 = 120;

/// How many connections one machine may have open.
const MOST_CONNECTIONS_OPEN_OF_A_MACHINE: usize = 16;

/// How many machines are kept count of; while there are more, one not yet known is refused.
const MOST_MACHINES_COUNTED: usize = 1024;

/// Requests allowed now, refilled as time passes, up to one second's worth.
#[derive(Debug)]
pub(super) struct AllowanceOfRequests {
    a_second: f64,
    left: f64,
    counted_at: Instant,
}

impl AllowanceOfRequests {
    pub(super) fn of(a_second: u32, now: Instant) -> Self {
        Self {
            a_second: f64::from(a_second),
            left: f64::from(a_second),
            counted_at: now,
        }
    }

    fn refill(&mut self, now: Instant) {
        let passed = now.saturating_duration_since(self.counted_at);
        self.left = (self.left + passed.as_secs_f64() * self.a_second).min(self.a_second);
        self.counted_at = now;
    }

    /// Whether one more is taken, which uses it up.
    pub(super) fn takes_one(&mut self, now: Instant) -> bool {
        self.refill(now);
        let takes = self.left >= 1.0;
        if takes {
            self.left -= 1.0;
        }
        takes
    }

    fn is_whole(&mut self, now: Instant) -> bool {
        self.refill(now);
        self.left >= self.a_second
    }
}

struct ConnectionsOfAMachine {
    allowance: AllowanceOfRequests,
    open: usize,
}

/// The connections of each machine heard from lately.
#[derive(Default)]
pub(super) struct ConnectionsByMachine {
    machines: HashMap<IpAddr, ConnectionsOfAMachine>,
}

impl ConnectionsByMachine {
    /// Whether one more connection from `machine` is taken; one taken is open until
    /// [`Self::one_closed`].
    pub(super) fn takes_one_from(&mut self, machine: IpAddr, now: Instant) -> bool {
        if !self.machines.contains_key(&machine) && self.machines.len() >= MOST_MACHINES_COUNTED {
            self.machines
                .retain(|_, known| known.open > 0 || !known.allowance.is_whole(now));
            if self.machines.len() >= MOST_MACHINES_COUNTED {
                return false;
            }
        }
        let known = self
            .machines
            .entry(machine)
            .or_insert_with(|| ConnectionsOfAMachine {
                allowance: AllowanceOfRequests::of(CONNECTIONS_A_SECOND_OF_A_MACHINE, now),
                open: 0,
            });
        let takes =
            known.open < MOST_CONNECTIONS_OPEN_OF_A_MACHINE && known.allowance.takes_one(now);
        if takes {
            known.open += 1;
        }
        takes
    }

    pub(super) fn one_closed(&mut self, machine: IpAddr) {
        if let Some(known) = self.machines.get_mut(&machine) {
            known.open = known.open.saturating_sub(1);
        }
    }
}
