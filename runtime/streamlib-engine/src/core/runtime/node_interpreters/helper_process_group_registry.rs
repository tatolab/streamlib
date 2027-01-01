// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The helper process groups a third interrupt, the teardown watchdog and a
//! project's own watchdog kill.
//!
//! The third interrupt kills every
//! helper's process group and exits at once. It is read from the
//! signal-forwarding thread while any other thread may be wedged holding any
//! lock, so the registry takes none.
//!
//! Each slot packs the loaded project's tag in its high 32 bits and the group id
//! in its low 32, so one project's watchdog kills that project's groups alone.
//!
//! A helper registers its group once it has started and leaves the registry
//! after the last signal its shutdown ladder sends and before its group leader
//! is reaped: a reaped leader's pid, and the group id equal to it, are free for
//! the OS to hand to someone else. A kill landing between that departure and
//! the kill it was about to send is the stated residual, and it can only reach
//! a group the ladder has already killed.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::core::child_process_lifetime::{
    SignalToAChildProcess, signal_the_process_group, the_process_group_this_process_is_in,
};
use crate::core::runtime::LoadedProjectTag;

/// How many helper process groups can be registered at once.
const HELPER_PROCESS_GROUP_REGISTRY_CAPACITY: usize = 1024;

/// A free slot. Never a registered value: a registered slot carries a non-zero
/// project tag in its high half.
const FREE_HELPER_PROCESS_GROUP_SLOT: u64 = 0;

/// Whether `process_group_id` could be a helper's own group.
///
/// Never zero, one or a negative, and never the app's own group: a kill of
/// that would take the shell job the app runs in with it — `tatolab dev | tee
/// log` included.
fn is_a_registrable_helper_process_group_id(process_group_id: i32) -> bool {
    process_group_id > 1 && process_group_id != the_process_group_this_process_is_in()
}

fn a_slot_holding(process_group_id: i32, project_tag: LoadedProjectTag) -> u64 {
    (u64::from(project_tag.get()) << 32) | u64::from(process_group_id as u32)
}

fn the_process_group_id_in(slot_value: u64) -> i32 {
    (slot_value & u64::from(u32::MAX)) as u32 as i32
}

fn the_project_tag_in(slot_value: u64) -> u32 {
    (slot_value >> 32) as u32
}

static REGISTERED_HELPER_PROCESS_GROUPS_TAGGED_WITH_THEIR_PROJECT: [AtomicU64;
    HELPER_PROCESS_GROUP_REGISTRY_CAPACITY] = [const { AtomicU64::new(FREE_HELPER_PROCESS_GROUP_SLOT) };
    HELPER_PROCESS_GROUP_REGISTRY_CAPACITY];

/// Register a helper's process group, tagged with the project it belongs to,
/// and say whether it was taken.
///
/// Refused for an id that cannot name a helper's own group, and when every slot
/// is taken.
#[must_use = "a refused registration leaves the group out of every kill the registry serves"]
pub fn register_a_helper_process_group(
    process_group_id: i32,
    project_tag: LoadedProjectTag,
) -> bool {
    if !is_a_registrable_helper_process_group_id(process_group_id) {
        return false;
    }
    let registered = a_slot_holding(process_group_id, project_tag);
    REGISTERED_HELPER_PROCESS_GROUPS_TAGGED_WITH_THEIR_PROJECT
        .iter()
        .any(|slot| {
            slot.compare_exchange(
                FREE_HELPER_PROCESS_GROUP_SLOT,
                registered,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_ok()
        })
}

/// Take a helper's process group out of the registry, whichever project it was
/// tagged with. A group that was never registered is left alone.
pub fn deregister_a_helper_process_group(process_group_id: i32) {
    if !is_a_registrable_helper_process_group_id(process_group_id) {
        return;
    }
    for slot in &REGISTERED_HELPER_PROCESS_GROUPS_TAGGED_WITH_THEIR_PROJECT {
        let slot_value = slot.load(Ordering::SeqCst);
        if slot_value != FREE_HELPER_PROCESS_GROUP_SLOT
            && the_process_group_id_in(slot_value) == process_group_id
            && slot
                .compare_exchange(
                    slot_value,
                    FREE_HELPER_PROCESS_GROUP_SLOT,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .is_ok()
        {
            return;
        }
    }
}

/// Whether a helper's process group is registered, so that its leader's id is still its own.
pub(crate) fn a_helper_process_group_is_registered(process_group_id: i32) -> bool {
    REGISTERED_HELPER_PROCESS_GROUPS_TAGGED_WITH_THEIR_PROJECT
        .iter()
        .map(|slot| slot.load(Ordering::SeqCst))
        .any(|slot_value| {
            slot_value != FREE_HELPER_PROCESS_GROUP_SLOT
                && the_process_group_id_in(slot_value) == process_group_id
        })
}

/// `SIGKILL` every registered helper process group, returning how many were
/// signaled.
pub(crate) fn kill_every_registered_helper_process_group() -> usize {
    kill_every_registered_helper_process_group_whose_slot(|_| true)
}

/// `SIGKILL` every registered helper process group tagged with `project_tag`,
/// returning how many were signaled.
pub(crate) fn kill_every_registered_helper_process_group_of_one_project(
    project_tag: LoadedProjectTag,
) -> usize {
    kill_every_registered_helper_process_group_whose_slot(|slot_value| {
        the_project_tag_in(slot_value) == project_tag.get()
    })
}

fn kill_every_registered_helper_process_group_whose_slot(is_killed: impl Fn(u64) -> bool) -> usize {
    let mut signaled = 0usize;
    for slot in &REGISTERED_HELPER_PROCESS_GROUPS_TAGGED_WITH_THEIR_PROJECT {
        let slot_value = slot.load(Ordering::SeqCst);
        if slot_value == FREE_HELPER_PROCESS_GROUP_SLOT || !is_killed(slot_value) {
            continue;
        }
        // The id was registered as a helper's own group and is taken out before
        // that group's leader is reaped.
        signal_the_process_group(
            the_process_group_id_in(slot_value) as u32,
            SignalToAChildProcess::Kill,
        );
        signaled += 1;
    }
    signaled
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_support::a_process_parked_in_a_process_group_of_its_own;
    use serial_test::serial;
    use std::time::{Duration, Instant};

    /// Leaves nothing registered however the test ends.
    struct EveryRegisteredHelperProcessGroupDeregisteredOnDrop(Vec<i32>);

    impl Drop for EveryRegisteredHelperProcessGroupDeregisteredOnDrop {
        fn drop(&mut self) {
            for process_group_id in &self.0 {
                deregister_a_helper_process_group(*process_group_id);
            }
        }
    }

    fn has_exited_within(child: &mut std::process::Child, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        loop {
            if child.try_wait().expect("the child is waitable").is_some() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    #[serial]
    fn a_registered_group_is_killed_and_one_that_left_the_registry_is_not() {
        let mut registered = a_process_parked_in_a_process_group_of_its_own();
        let mut departed = a_process_parked_in_a_process_group_of_its_own();
        let registered_group = registered.id() as i32;
        let departed_group = departed.id() as i32;
        let _cleanup = EveryRegisteredHelperProcessGroupDeregisteredOnDrop(vec![
            registered_group,
            departed_group,
        ]);

        let project_tag = LoadedProjectTag::next_in_this_process().expect("a fresh project tag");
        assert!(register_a_helper_process_group(
            registered_group,
            project_tag
        ));
        assert!(register_a_helper_process_group(departed_group, project_tag));
        deregister_a_helper_process_group(departed_group);

        assert_eq!(kill_every_registered_helper_process_group(), 1);

        assert!(
            has_exited_within(&mut registered, Duration::from_secs(5)),
            "a registered helper process group survived the kill"
        );
        assert!(
            !has_exited_within(&mut departed, Duration::from_millis(200)),
            "a group that had left the registry was killed anyway"
        );
        let _ = departed.kill();
        let _ = departed.wait();
    }

    /// Fail-without-fix: registering zero makes the third interrupt
    /// `killpg(0, SIGKILL)`, and registering the app's own group id does the
    /// same by name — either kills the app's whole shell job.
    #[test]
    #[serial]
    fn no_id_that_could_name_the_apps_own_group_is_registered() {
        // SAFETY: `getpgrp` takes no arguments and cannot fail.
        let the_apps_own_group = unsafe { libc::getpgrp() };
        let project_tag = LoadedProjectTag::next_in_this_process().expect("a fresh project tag");
        for unregistrable_id in [0, 1, -1, -4242, the_apps_own_group] {
            assert!(
                !register_a_helper_process_group(unregistrable_id, project_tag),
                "{unregistrable_id} was registered"
            );
        }
    }

    #[test]
    #[serial]
    fn a_full_registry_refuses_rather_than_overwriting_a_group() {
        // Ids far above any live pid, never signaled here.
        let first_fake_id = 1_000_000_000;
        let fake_ids: Vec<i32> = (0..HELPER_PROCESS_GROUP_REGISTRY_CAPACITY as i32)
            .map(|offset| first_fake_id + offset)
            .collect();
        let _cleanup = EveryRegisteredHelperProcessGroupDeregisteredOnDrop(fake_ids.clone());

        let project_tag = LoadedProjectTag::next_in_this_process().expect("a fresh project tag");
        for fake_id in &fake_ids {
            assert!(register_a_helper_process_group(*fake_id, project_tag));
        }
        assert!(!register_a_helper_process_group(
            first_fake_id - 1,
            LoadedProjectTag::next_in_this_process().expect("a fresh project tag")
        ));
        assert!(
            REGISTERED_HELPER_PROCESS_GROUPS_TAGGED_WITH_THEIR_PROJECT
                .iter()
                .all(|slot| {
                    let slot_value = slot.load(Ordering::SeqCst);
                    the_project_tag_in(slot_value) == project_tag.get()
                        && fake_ids.contains(&the_process_group_id_in(slot_value))
                }),
            "a refused registration overwrote a group that was already there"
        );
    }

    #[test]
    #[serial]
    fn one_projects_kill_takes_only_the_groups_tagged_with_that_project() {
        let mut first_projects_helper = a_process_parked_in_a_process_group_of_its_own();
        let mut second_projects_helper = a_process_parked_in_a_process_group_of_its_own();
        let first_projects_group = first_projects_helper.id() as i32;
        let second_projects_group = second_projects_helper.id() as i32;
        let _cleanup = EveryRegisteredHelperProcessGroupDeregisteredOnDrop(vec![
            first_projects_group,
            second_projects_group,
        ]);
        let first_project = LoadedProjectTag::next_in_this_process().expect("a fresh project tag");
        let second_project = LoadedProjectTag::next_in_this_process().expect("a fresh project tag");
        assert_ne!(first_project, second_project);

        assert!(register_a_helper_process_group(
            first_projects_group,
            first_project
        ));
        assert!(register_a_helper_process_group(
            second_projects_group,
            second_project
        ));

        assert_eq!(
            kill_every_registered_helper_process_group_of_one_project(first_project),
            1
        );

        assert!(
            has_exited_within(&mut first_projects_helper, Duration::from_secs(5)),
            "the killed project's helper process group survived its project's kill"
        );
        assert!(
            !has_exited_within(&mut second_projects_helper, Duration::from_millis(200)),
            "another project's helper process group was killed with the first project's"
        );
        let _ = second_projects_helper.kill();
        let _ = second_projects_helper.wait();
    }
}
