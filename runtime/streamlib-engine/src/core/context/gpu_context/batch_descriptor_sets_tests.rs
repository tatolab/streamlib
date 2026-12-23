// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use super::GpuContext;
use super::batch_descriptor_sets::DescriptorSetsLookedOver;
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::HasAReservedWriteSubmitted;

/// The one set of a kernel a batch reserved.
const RESERVED: (usize, usize) = (1, 0);

const A_WAIT_RUNS_OUT_AFTER: Duration = Duration::from_millis(500);

/// A batch submitted once it is asked for: it lets go of the set it reserved.
struct BatchSubmittedOnceAskedFor {
    gpu: GpuContext,
    times_asked: AtomicUsize,
}

impl HasAReservedWriteSubmitted for BatchSubmittedOnceAskedFor {
    fn have_the_reserved_write_submitted_now(&self) {
        self.times_asked.fetch_add(1, Ordering::SeqCst);
        let sets_in_use = &self.gpu.latest_submission_per_kernel_descriptor_set;
        sets_in_use
            .lock()
            .let_go_of_the_reservations_of(&[RESERVED]);
        sets_in_use.tell_a_reservation_was_let_go();
    }
}

/// A batch that finds every set of its kernel reserved has the batch that
/// reserved them submitted, with the lock both take let go.
///
/// Red without the ask: a reservation of a compile that waits for another node
/// outlasts the wait.
#[test]
fn a_batch_has_the_one_reserving_every_set_of_its_kernel_submitted() {
    let Ok(gpu) = GpuContext::init_for_platform() else {
        println!("no GPU — skipping");
        return;
    };
    let batch = Arc::new(BatchSubmittedOnceAskedFor {
        gpu: gpu.clone(),
        times_asked: AtomicUsize::new(0),
    });
    let submits_the_batch: Weak<BatchSubmittedOnceAskedFor> = Arc::downgrade(&batch);
    let sets_in_use = &gpu.latest_submission_per_kernel_descriptor_set;
    sets_in_use.lock().reserve(RESERVED, submits_the_batch);
    gpu.wait_on_a_batchs_submission_at_most(Some(A_WAIT_RUNS_OUT_AFTER));

    let (kernel, set) = RESERVED;
    let (locked, free) = gpu
        .lock_once_the_batch_may_be_submitted(sets_in_use, "a test's batch", |latest_submissions| {
            Ok(
                match gpu.first_free_descriptor_set(latest_submissions, kernel, [set])? {
                    DescriptorSetsLookedOver::Free(set) => Ok(set),
                    DescriptorSetsLookedOver::EveryOneInUse(waits_for) => Err(waits_for),
                    DescriptorSetsLookedOver::NoneLookedAt => panic!("one set is looked at"),
                },
            )
        })
        .expect("the set comes free");
    drop(locked);

    gpu.wait_on_a_batchs_submission_at_most(None);
    assert_eq!(free, set);
    assert_eq!(batch.times_asked.load(Ordering::SeqCst), 1);
}
