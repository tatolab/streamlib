// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The ticks of one compile, submitted together.
//!
//! Each tick a compile hands its turn prepares its work on its own thread,
//! all of them at once, and hands it in. Once no tick of the compile is still
//! preparing, the last to hand in submits what every tick handed in, in node
//! order, in one call, and hands each tick back what its own work became. A
//! tick that hands nothing in, as one refused or panicking before its
//! submit, lets go of its turn as it is dropped, so the rest submit without
//! it. Nothing here knows what the work is.

use std::any::Any;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::{Condvar, Mutex};

/// Where one tick of a compile is, by its place in node order.
enum WhereATickOfTheCompileIs {
    Preparing,
    HandedIn(Box<dyn Any + Send>),
    HandsNothingIn,
    BeingSubmitted,
    Submitted(Box<dyn Any + Send>),
    Answered,
}

/// Where each tick of one compile is, and whether submitting them panicked.
struct TicksOfOneCompile {
    places: Vec<WhereATickOfTheCompileIs>,
    the_submission_panicked: bool,
}

impl TicksOfOneCompile {
    /// Whether every tick has handed its work in or let go of its turn, and
    /// what was handed in waits to be submitted.
    fn every_tick_is_in_and_waits_to_be_submitted(&self) -> bool {
        let mut waits_to_be_submitted = false;
        for place in &self.places {
            match place {
                WhereATickOfTheCompileIs::Preparing | WhereATickOfTheCompileIs::BeingSubmitted => {
                    return false;
                }
                WhereATickOfTheCompileIs::HandedIn(_) => waits_to_be_submitted = true,
                WhereATickOfTheCompileIs::HandsNothingIn
                | WhereATickOfTheCompileIs::Submitted(_)
                | WhereATickOfTheCompileIs::Answered => {}
            }
        }
        waits_to_be_submitted
    }

    /// Take what each tick handed in, in node order, with its place, each
    /// place then being submitted.
    fn take_what_was_handed_in(&mut self) -> Vec<(usize, Box<dyn Any + Send>)> {
        let mut handed_in = Vec::new();
        for (place, where_it_is) in self.places.iter_mut().enumerate() {
            match std::mem::replace(where_it_is, WhereATickOfTheCompileIs::BeingSubmitted) {
                WhereATickOfTheCompileIs::HandedIn(work) => handed_in.push((place, work)),
                elsewhere => *where_it_is = elsewhere,
            }
        }
        handed_in
    }
}

/// One tick of the beat, as the members at one depth run it, over each
/// collection a compile took ticks of it from. Skipped for all of them or for
/// none, as the first of them to ask is answered.
pub(crate) struct TickOfTheBeatAtOneDepth {
    /// How deep on the beat its members are.
    pub(crate) depth: u32,
    /// The number of the first collection compiled of it, among those
    /// compiled at that depth.
    pub(crate) number: u64,
    /// Whether it is skipped; `None` until a member asks.
    whether_it_runs: Mutex<Option<WhetherATickOfTheBeatRuns>>,
}

/// Whether the members at one depth run a tick of the beat, or skip it over
/// the earlier ticks still running on the GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WhetherATickOfTheBeatRuns {
    Runs,
    IsSkipped { earlier_ticks_running: usize },
}

impl TickOfTheBeatAtOneDepth {
    /// The tick whose first collection is `number` of the members `depth` deep
    /// on the beat.
    pub(crate) fn numbered(depth: u32, number: u64) -> Self {
        Self {
            depth,
            number,
            whether_it_runs: Mutex::new(None),
        }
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
    tick_of_the_beat: Arc<TickOfTheBeatAtOneDepth>,
    ticks: Mutex<TicksOfOneCompile>,
    a_tick_moved_on: Condvar,
    #[cfg(test)]
    ticks_that_waited_for_the_rest_of_their_compile: Arc<AtomicU64>,
}

impl TurnsOfOneCompile {
    /// The turns of a compile of `ticks` ticks, collected as
    /// `tick_of_the_beat`, none of them in yet.
    pub(super) fn of_ticks(
        ticks: usize,
        tick_of_the_beat: Arc<TickOfTheBeatAtOneDepth>,
        #[cfg(test)] ticks_that_waited_for_the_rest_of_their_compile: Arc<AtomicU64>,
    ) -> Arc<Self> {
        Arc::new(Self {
            tick_of_the_beat,
            ticks: Mutex::new(TicksOfOneCompile {
                places: (0..ticks)
                    .map(|_| WhereATickOfTheCompileIs::Preparing)
                    .collect(),
                the_submission_panicked: false,
            }),
            a_tick_moved_on: Condvar::new(),
            #[cfg(test)]
            ticks_that_waited_for_the_rest_of_their_compile,
        })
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
pub(crate) struct FrameProgramTickTurnToSubmit {
    place_in_its_compile: Option<(Arc<TurnsOfOneCompile>, usize)>,
}

impl FrameProgramTickTurnToSubmit {
    /// The turn of a tick run alone, which submits on its own.
    pub(crate) fn of_a_tick_run_alone() -> Self {
        Self {
            place_in_its_compile: None,
        }
    }

    /// The turn of the tick at `place` in node order among `turns`.
    pub(super) fn in_its_compile(turns: Arc<TurnsOfOneCompile>, place: usize) -> Self {
        Self {
            place_in_its_compile: Some((turns, place)),
        }
    }

    /// Whether the tick submits with the other ticks of a compile.
    pub(crate) fn submits_with_the_rest_of_its_compile(&self) -> bool {
        self.place_in_its_compile.is_some()
    }

    /// The tick of the beat its compile runs; `None` for a tick run alone.
    pub(crate) fn tick_of_the_beat(&self) -> Option<&TickOfTheBeatAtOneDepth> {
        self.place_in_its_compile
            .as_ref()
            .map(|(turns, _)| turns.tick_of_the_beat.as_ref())
    }

    /// Hand `handed_in` in, and answer what `submit_together` made of it once
    /// it ran over what every tick of the compile handed in, in node order:
    /// on this thread when this tick is the last of its compile to hand in
    /// or let go, else on the thread of the tick that was. A tick run alone
    /// runs it at once, over its own work alone. `submit_together` answers
    /// one value for each it was handed, in their order. Every tick of one
    /// compile hands in work of one type.
    ///
    /// Panics where the tick running the compile's submission panicked.
    pub(crate) fn submitting_with_the_rest_of_its_compile<HandedIn, Submitted>(
        mut self,
        handed_in: HandedIn,
        submit_together: impl FnOnce(Vec<HandedIn>) -> Vec<Submitted>,
    ) -> Submitted
    where
        HandedIn: Send + 'static,
        Submitted: Send + 'static,
    {
        let Some((turns, place)) = self.place_in_its_compile.take() else {
            return submit_together(vec![handed_in])
                .pop()
                .expect("a submission of one tick's work answers one value");
        };
        let mut ticks = turns.ticks.lock();
        ticks.places[place] = WhereATickOfTheCompileIs::HandedIn(Box::new(handed_in));
        #[cfg(test)]
        if !ticks.every_tick_is_in_and_waits_to_be_submitted() {
            turns
                .ticks_that_waited_for_the_rest_of_their_compile
                .fetch_add(1, Ordering::Relaxed);
        }
        let mut submit_together = Some(submit_together);
        loop {
            match std::mem::replace(&mut ticks.places[place], WhereATickOfTheCompileIs::Answered) {
                WhereATickOfTheCompileIs::Submitted(submitted) => {
                    return *submitted
                        .downcast::<Submitted>()
                        .expect("every tick of one compile is answered values of one type");
                }
                elsewhere => ticks.places[place] = elsewhere,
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
                let (places, handed_in): (Vec<usize>, Vec<HandedIn>) = handed_in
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
                let submitted = submit_together(handed_in);
                assert_eq!(
                    submitted.len(),
                    places.len(),
                    "a submission together answers one value for each it was handed"
                );
                ticks = turns.ticks.lock();
                for (place, submitted) in places.into_iter().zip(submitted) {
                    ticks.places[place] = WhereATickOfTheCompileIs::Submitted(Box::new(submitted));
                }
                underway.finished = true;
                drop(underway);
                turns.a_tick_moved_on.notify_all();
                continue;
            }
            turns.a_tick_moved_on.wait(&mut ticks);
        }
    }
}

impl Drop for FrameProgramTickTurnToSubmit {
    fn drop(&mut self) {
        if let Some((turns, place)) = self.place_in_its_compile.take() {
            let mut ticks = turns.ticks.lock();
            if matches!(ticks.places[place], WhereATickOfTheCompileIs::Preparing) {
                ticks.places[place] = WhereATickOfTheCompileIs::HandsNothingIn;
            }
            drop(ticks);
            turns.a_tick_moved_on.notify_all();
        }
    }
}
