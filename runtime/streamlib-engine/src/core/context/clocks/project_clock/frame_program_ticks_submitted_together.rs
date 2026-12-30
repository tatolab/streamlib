// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ticks of one compile, submitted together.
//!
//! A collection is open to ticks until it is closed. Each tick that joins it
//! prepares its work on its own thread, at once, and hands it in. Once the
//! collection is closed and no tick of it is still preparing, one of those
//! that handed in submits what every tick did, ordered by depth on the beat,
//! then node, in one call, and hands each tick back what its own work became.
//! A tick that hands nothing in, as one refused or panicking before its
//! submit, lets go of its turn as it is dropped, so the rest submit without
//! it. While it is open, each tick that handed its work in looks again and
//! again whether it is to be closed. Nothing here knows what the work is.

use std::any::Any;
use std::collections::BTreeMap;
#[cfg(test)]
use std::sync::atomic::AtomicU64;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::{Condvar, Mutex, MutexGuard};

use super::frame_program_compile_point::{FrameProgramCompilesCounted, WhyACollectionCompiled};
use crate::core::context::texture_pools_and_rings::surface_completion_timeline::HasAReservedWriteSubmitted;
use crate::vulkan::rhi::{WhoReadsTheNodesNamed, naming_whose_work_this_thread_submits};

/// How often a tick that handed its work in looks whether its collection is to
/// be closed.
const LOOKS_WHETHER_ITS_COLLECTION_IS_TO_BE_CLOSED_EVERY: Duration = Duration::from_millis(1);

/// A tick's place among those of its compile, which are submitted in this
/// order. No member has two ticks in one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct PlaceOfATickInItsCompile {
    pub(super) depth_on_the_beat: u32,
    pub(super) node_run_id: Arc<str>,
    pub(super) program_id: u64,
    /// The tick of the beat its run is on; `None` for a run on none.
    pub(super) beat_tick: Option<i64>,
}

/// When the helper that asked for a tick is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WhenATickIsAnswered {
    /// It was, before the tick handed its work in: its node goes on.
    Already,
    /// Not before the tick is submitted: its node waits, and with it whatever
    /// its node feeds.
    OnceSubmitted,
}

/// Where one tick of a compile is.
enum WhereATickOfTheCompileIs {
    Preparing,
    HandedIn {
        work: Box<dyn Any + Send>,
        is_answered: WhenATickIsAnswered,
    },
    HandsNothingIn,
    BeingSubmitted,
    Submitted(Box<dyn Any + Send>),
    Answered,
}

/// Where each tick of one compile is, whether more may join, and whether
/// submitting them panicked.
#[derive(Default)]
struct TicksOfOneCompile {
    places: BTreeMap<PlaceOfATickInItsCompile, WhereATickOfTheCompileIs>,
    is_closed: bool,
    the_submission_panicked: bool,
}

impl TicksOfOneCompile {
    /// Whether no more ticks join, every one has handed its work in or let go
    /// of its turn, and what was handed in waits to be submitted.
    fn every_tick_is_in_and_waits_to_be_submitted(&self) -> bool {
        let mut waits_to_be_submitted = false;
        for place in self.places.values() {
            match place {
                WhereATickOfTheCompileIs::Preparing | WhereATickOfTheCompileIs::BeingSubmitted => {
                    return false;
                }
                WhereATickOfTheCompileIs::HandedIn { .. } => waits_to_be_submitted = true,
                WhereATickOfTheCompileIs::HandsNothingIn
                | WhereATickOfTheCompileIs::Submitted(_)
                | WhereATickOfTheCompileIs::Answered => {}
            }
        }
        self.is_closed && waits_to_be_submitted
    }

    /// Take what each tick handed in, in their order, with its place, each
    /// then being submitted.
    fn take_what_was_handed_in(&mut self) -> Vec<(PlaceOfATickInItsCompile, Box<dyn Any + Send>)> {
        let mut handed_in = Vec::new();
        for (place, where_it_is) in &mut self.places {
            match std::mem::replace(where_it_is, WhereATickOfTheCompileIs::BeingSubmitted) {
                WhereATickOfTheCompileIs::HandedIn { work, .. } => {
                    handed_in.push((place.clone(), work));
                }
                elsewhere => *where_it_is = elsewhere,
            }
        }
        handed_in
    }

    /// Take what the submission made of the work of the tick at `place`, once
    /// it was submitted.
    fn take_what_was_submitted(
        &mut self,
        place: &PlaceOfATickInItsCompile,
    ) -> Option<Box<dyn Any + Send>> {
        let where_it_is = self.places.get_mut(place)?;
        match std::mem::replace(where_it_is, WhereATickOfTheCompileIs::Answered) {
            WhereATickOfTheCompileIs::Submitted(submitted) => Some(submitted),
            elsewhere => {
                *where_it_is = elsewhere;
                None
            }
        }
    }
}

/// One tick of the beat, as the members at one depth run it, over each
/// collection they run it in. Skipped for all of them or for
/// none, as the first of them to ask is answered.
pub(crate) struct TickOfTheBeatAtOneDepth {
    /// How deep on the beat its members are.
    pub(crate) depth: u32,
    /// Its number, unique among the project's ticks and the same at every
    /// depth.
    pub(crate) number: u64,
    /// Whether it is skipped; `None` until a member asks.
    whether_it_runs: Mutex<Option<WhetherATickOfTheBeatRuns>>,
    /// Whether any member's frame of it was dropped.
    a_frame_of_it_was_dropped: AtomicBool,
}

/// Whether the members at one depth run a tick of the beat, or skip it over
/// the earlier ticks still running on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhetherATickOfTheBeatRuns {
    Runs,
    IsSkipped { earlier_ticks_running: usize },
}

impl TickOfTheBeatAtOneDepth {
    /// The tick numbered `number` of the members `depth` deep on the beat.
    pub(crate) fn numbered(depth: u32, number: u64) -> Self {
        Self {
            depth,
            number,
            whether_it_runs: Mutex::new(None),
            a_frame_of_it_was_dropped: AtomicBool::new(false),
        }
    }

    /// Note a member's frame of the tick dropped, and answer whether it is the
    /// first of them.
    pub(crate) fn note_a_frame_of_it_dropped(&self) -> bool {
        !self.a_frame_of_it_was_dropped.swap(true, Ordering::Relaxed)
    }

    /// Whether the tick runs, as `decided` answers the first member to ask; the
    /// others wait for it, and are answered the same. A refusal decides
    /// nothing: the next to ask, asks again.
    pub(crate) fn whether_it_runs<Refusal>(
        &self,
        decided: impl FnOnce() -> std::result::Result<WhetherATickOfTheBeatRuns, Refusal>,
    ) -> std::result::Result<WhetherATickOfTheBeatRuns, Refusal> {
        let mut whether_it_runs = self.whether_it_runs.lock();
        match *whether_it_runs {
            Some(decided) => Ok(decided),
            None => Ok(*whether_it_runs.insert(decided()?)),
        }
    }
}

/// The ticks of one compile, which submit together.
pub(super) struct TurnsOfOneCompile {
    ticks: Mutex<TicksOfOneCompile>,
    a_tick_moved_on: Condvar,
    /// Locked under every other lock here, and none under it.
    counted: Arc<Mutex<FrameProgramCompilesCounted>>,
    #[cfg(test)]
    ticks_that_waited_for_the_rest_of_their_compile: Arc<AtomicU64>,
}

impl TurnsOfOneCompile {
    /// The turns of a compile open to ticks, none of them in yet, which counts
    /// itself in `counted` as it closes.
    pub(super) fn open_to_ticks(
        counted: Arc<Mutex<FrameProgramCompilesCounted>>,
        #[cfg(test)] ticks_that_waited_for_the_rest_of_their_compile: Arc<AtomicU64>,
    ) -> Arc<Self> {
        Arc::new(Self {
            ticks: Mutex::default(),
            a_tick_moved_on: Condvar::new(),
            counted,
            #[cfg(test)]
            ticks_that_waited_for_the_rest_of_their_compile,
        })
    }

    /// Have a tick prepare at `place`: whether it does, the compile being open.
    pub(super) fn a_tick_joins(&self, place: PlaceOfATickInItsCompile) -> bool {
        let mut ticks = self.ticks.lock();
        if !ticks.is_closed {
            ticks
                .places
                .insert(place, WhereATickOfTheCompileIs::Preparing);
        }
        !ticks.is_closed
    }

    pub(super) fn is_closed(&self) -> bool {
        self.ticks.lock().is_closed
    }

    /// Let no more ticks join, for `why`, so those in are submitted once none
    /// is still preparing, on the thread of one of them. Never blocks.
    pub(super) fn close(&self, why: WhyACollectionCompiled) {
        let mut ticks = self.ticks.lock();
        if std::mem::replace(&mut ticks.is_closed, true) {
            return;
        }
        let mut counted = self.counted.lock();
        counted.count_a_compile_of(ticks.places.len(), why);
        tracing::debug!(
            target: "streamlib::frame_program_compile",
            ?why,
            ticks = ticks.places.len(),
            members = ?ticks
                .places
                .keys()
                .map(|place| (place.depth_on_the_beat, &*place.node_run_id))
                .collect::<Vec<_>>(),
            counted = ?*counted,
            "a collection of frame program ticks compiles"
        );
        drop(counted);
        drop(ticks);
        self.a_tick_moved_on.notify_all();
    }

    /// Whether any tick in it prepares its work, or waits for its submission.
    pub(super) fn a_tick_is_to_be_submitted(&self) -> bool {
        self.ticks.lock().places.values().any(|tick| {
            matches!(
                tick,
                WhereATickOfTheCompileIs::Preparing | WhereATickOfTheCompileIs::HandedIn { .. }
            )
        })
    }

    /// The depth of the shallowest tick that waits for its submission to be
    /// answered.
    pub(super) fn shallowest_tick_answered_once_submitted(&self) -> Option<u32> {
        self.ticks.lock().places.iter().find_map(|(place, tick)| {
            matches!(
                tick,
                WhereATickOfTheCompileIs::HandedIn {
                    is_answered: WhenATickIsAnswered::OnceSubmitted,
                    ..
                }
            )
            .then_some(place.depth_on_the_beat)
        })
    }
}

impl HasAReservedWriteSubmitted for TurnsOfOneCompile {
    fn have_the_reserved_write_submitted_now(&self) {
        self.close(WhyACollectionCompiled::SomethingOutsideItWaits);
    }
}

/// Marks the compile's submission as panicked if dropped while armed, so the
/// ticks waiting on it panic too rather than wait on.
struct TheSubmissionUnderway<'turns> {
    turns: &'turns TurnsOfOneCompile,
    finished: bool,
}

impl Drop for TheSubmissionUnderway<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.turns.ticks.lock().the_submission_panicked = true;
            self.turns.a_tick_moved_on.notify_all();
        }
    }
}

/// A tick's turn to submit its work to the GPU: a tick run alone submits on
/// its own, and a tick of a compile with every other tick of it. Let go of
/// once dropped without handing anything in, whether the tick was answered
/// without submitting or panicked, so the rest of its compile submit
/// without it.
pub(crate) struct FrameProgramTickTurnToSubmit<'compile_point> {
    in_its_compile: Option<TurnInACompile<'compile_point>>,
}

/// The turn of one tick of a compile.
pub(super) struct TurnInACompile<'compile_point> {
    pub(super) turns: Arc<TurnsOfOneCompile>,
    pub(super) place: PlaceOfATickInItsCompile,
    pub(super) tick_of_the_beat: Option<Arc<TickOfTheBeatAtOneDepth>>,
    /// Closes the compile where it is to wait for no other tick.
    pub(super) close_it_where_it_waits_for_no_more:
        Box<dyn Fn(&Arc<TurnsOfOneCompile>) + 'compile_point>,
}

impl<'compile_point> FrameProgramTickTurnToSubmit<'compile_point> {
    /// The turn of a tick run alone, which submits on its own.
    pub(crate) fn of_a_tick_run_alone() -> Self {
        Self {
            in_its_compile: None,
        }
    }

    pub(super) fn in_a_compile(turn: TurnInACompile<'compile_point>) -> Self {
        Self {
            in_its_compile: Some(turn),
        }
    }

    /// Whether the tick submits with the other ticks of a compile.
    pub(crate) fn submits_with_the_rest_of_its_compile(&self) -> bool {
        self.in_its_compile.is_some()
    }

    /// The tick of the beat it is of; `None` for a tick run alone, or one its
    /// node's own budget answers.
    pub(crate) fn tick_of_the_beat(&self) -> Option<&TickOfTheBeatAtOneDepth> {
        self.in_its_compile
            .as_ref()
            .and_then(|turn| turn.tick_of_the_beat.as_deref())
    }

    /// What has the tick's compile submitted without waiting for another
    /// tick; nothing for a tick run alone.
    pub(crate) fn what_submits_its_compile(&self) -> Weak<dyn HasAReservedWriteSubmitted> {
        match &self.in_its_compile {
            Some(turn) => {
                let submits_it: Weak<TurnsOfOneCompile> = Arc::downgrade(&turn.turns);
                submits_it
            }
            None => Weak::<TurnsOfOneCompile>::new(),
        }
    }

    /// Hand `handed_in` in, the tick being answered as `is_answered` says, and
    /// answer what `submit_together` made of it once it ran over what every
    /// tick of the compile handed in, ordered by depth, then node: on this
    /// thread or on that of another tick of it, once the compile is closed and
    /// none is still preparing. A tick run alone runs it at once, over its own
    /// work alone. `submit_together` answers one value for each it was handed,
    /// in their order. Every tick of one compile hands in work of one type.
    ///
    /// Panics where the tick running the compile's submission panicked.
    pub(crate) fn submitting_with_the_rest_of_its_compile<HandedIn, Submitted>(
        mut self,
        handed_in: HandedIn,
        is_answered: WhenATickIsAnswered,
        submit_together: impl FnOnce(Vec<HandedIn>) -> Vec<Submitted>,
    ) -> Submitted
    where
        HandedIn: Send + 'static,
        Submitted: Send + 'static,
    {
        let Some(TurnInACompile {
            turns,
            place,
            close_it_where_it_waits_for_no_more,
            ..
        }) = self.in_its_compile.take()
        else {
            return submit_together(vec![handed_in])
                .pop()
                .expect("a submission of one tick's work answers one value");
        };
        let mut ticks = turns.ticks.lock();
        ticks.places.insert(
            place.clone(),
            WhereATickOfTheCompileIs::HandedIn {
                work: Box::new(handed_in),
                is_answered,
            },
        );
        #[cfg(test)]
        let mut was_counted_waiting = false;
        let mut submit_together = Some(submit_together);
        loop {
            if let Some(submitted) = ticks.take_what_was_submitted(&place) {
                return *submitted
                    .downcast::<Submitted>()
                    .expect("every tick of one compile is answered values of one type");
            }
            assert!(
                !ticks.the_submission_panicked,
                "the submission of the tick's compile panicked"
            );
            if ticks.every_tick_is_in_and_waits_to_be_submitted() {
                let handed_in = ticks.take_what_was_handed_in();
                drop(ticks);
                let mut underway = TheSubmissionUnderway {
                    turns: &turns,
                    finished: false,
                };
                let (places, handed_in): (Vec<_>, Vec<HandedIn>) = handed_in
                    .into_iter()
                    .map(|(place, work)| {
                        let work = work
                            .downcast::<HandedIn>()
                            .expect("every tick of one compile hands in work of one type");
                        (place, *work)
                    })
                    .unzip();
                let submit_together = submit_together
                    .take()
                    .expect("a tick runs its compile's submission at most once");
                let submitted = naming_whose_work_this_thread_submits(
                    // Each list was tied to its own node's run as it was prepared.
                    WhoReadsTheNodesNamed::TheSubmissionLogAlone,
                    || {
                        places
                            .iter()
                            .map(|place| (place.node_run_id.to_string(), place.beat_tick))
                            .collect()
                    },
                    || submit_together(handed_in),
                );
                assert_eq!(
                    submitted.len(),
                    places.len(),
                    "a submission together answers one value for each it was handed"
                );
                ticks = turns.ticks.lock();
                for (place, submitted) in places.into_iter().zip(submitted) {
                    ticks.places.insert(
                        place,
                        WhereATickOfTheCompileIs::Submitted(Box::new(submitted)),
                    );
                }
                underway.finished = true;
                drop(underway);
                turns.a_tick_moved_on.notify_all();
                continue;
            }
            let was_open = !ticks.is_closed;
            if was_open {
                MutexGuard::unlocked(&mut ticks, || close_it_where_it_waits_for_no_more(&turns));
                if ticks.is_closed {
                    continue;
                }
            }
            #[cfg(test)]
            if !std::mem::replace(&mut was_counted_waiting, true) {
                turns
                    .ticks_that_waited_for_the_rest_of_their_compile
                    .fetch_add(1, Ordering::Relaxed);
            }
            if was_open {
                turns.a_tick_moved_on.wait_for(
                    &mut ticks,
                    LOOKS_WHETHER_ITS_COLLECTION_IS_TO_BE_CLOSED_EVERY,
                );
            } else {
                turns.a_tick_moved_on.wait(&mut ticks);
            }
        }
    }
}

impl Drop for FrameProgramTickTurnToSubmit<'_> {
    fn drop(&mut self) {
        if let Some(TurnInACompile { turns, place, .. }) = self.in_its_compile.take() {
            if let Some(where_it_is) = turns.ticks.lock().places.get_mut(&place)
                && matches!(where_it_is, WhereATickOfTheCompileIs::Preparing)
            {
                *where_it_is = WhereATickOfTheCompileIs::HandsNothingIn;
            }
            turns.a_tick_moved_on.notify_all();
        }
    }
}
