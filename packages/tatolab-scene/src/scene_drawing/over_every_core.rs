// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The same work on each of many items, as many at once as the machine has cores.

use std::sync::atomic::{AtomicUsize, Ordering};

/// What `work` makes of each of `items`, in their order; the first are begun first. A panic of
/// `work` is the caller's.
pub(crate) fn over_every_core<Item: Sync, Made: Send>(
    items: &[Item],
    work: impl Fn(&Item) -> Made + Sync,
) -> Vec<Made> {
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism()
        .map_or(1, |threads| threads.get())
        .min(items.len());
    let take_the_next = || {
        let index = next.fetch_add(1, Ordering::Relaxed);
        items.get(index).map(|item| (index, work(item)))
    };
    let mut made: Vec<(usize, Made)> = std::thread::scope(|scope| {
        let working: Vec<_> = (0..threads)
            .map(|_| scope.spawn(|| std::iter::from_fn(take_the_next).collect::<Vec<_>>()))
            .collect();
        working
            .into_iter()
            .flat_map(|thread| {
                thread
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    made.sort_by_key(|(index, _)| *index);
    made.into_iter().map(|(_, made)| made).collect()
}
