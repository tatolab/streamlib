// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::VecDeque;
use std::sync::Arc;

/// What one second lists, before it is given a number.
pub(super) trait WhatASecondLists {
    /// The list as it is sent.
    type List;

    fn lists_the_same_as(&self, list: &Self::List) -> bool;

    fn numbered(self, number: u64) -> Self::List;
}

/// Every list one of the seconds kept names by its number, the latest last.
pub(super) struct ListsSecondsName<List> {
    lists: VecDeque<(u64, Arc<List>)>,
}

impl<List> Default for ListsSecondsName<List> {
    fn default() -> Self {
        Self {
            lists: VecDeque::new(),
        }
    }
}

impl<List: Clone> ListsSecondsName<List> {
    /// The number a second that lists `listed` names it by: the last list's while it is the same,
    /// one more from then on.
    pub(super) fn number_of(&mut self, listed: impl WhatASecondLists<List = List>) -> u64 {
        let the_last_number = match self.lists.back() {
            Some((number, list)) if listed.lists_the_same_as(list) => return *number,
            last => last.map_or(0, |(number, _)| *number),
        };
        let number = the_last_number + 1;
        self.lists
            .push_back((number, Arc::new(listed.numbered(number))));
        number
    }

    /// The number of the last list; zero before the first.
    pub(super) fn the_last_number(&self) -> u64 {
        self.lists.back().map_or(0, |(number, _)| *number)
    }

    pub(super) fn let_go_of_those_before(&mut self, number: u64) {
        self.lists.retain(|(held, _)| *held >= number);
    }

    /// Every list after `the_last_sent` that is no older than `the_oldest_named`.
    pub(super) fn not_sent_since(
        &self,
        the_last_sent: u64,
        the_oldest_named: u64,
    ) -> Vec<Arc<List>> {
        self.lists
            .iter()
            .filter(|(number, _)| *number > the_last_sent && *number >= the_oldest_named)
            .map(|(_, list)| Arc::clone(list))
            .collect()
    }
}
