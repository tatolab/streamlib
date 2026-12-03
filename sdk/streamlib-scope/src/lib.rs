// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A node's scope: its inputs, written by a set or a wire alike, and the values computed from
//! them, built on a worker thread off the frame thread. A build is a function of no arguments
//! whose `.get()` reads are its dependencies; a frame reads the values handed over at its last
//! frame boundary and never waits for a build.
//!
//! Inputs written together, as a transaction writes them, land as one write: no build and no
//! frame sees some of them written and not the others. The frame thread takes new values
//! without blocking or allocating, and the values it replaces are dropped on another thread.

use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, Location, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, TryLockError};
use std::time::Instant;

/// What the scope's threads meet through: std's locks and threads, or loom's in a loom model
/// build.
mod sync {
    #[cfg(loom)]
    pub(crate) use loom::sync::{Mutex, MutexGuard};
    #[cfg(loom)]
    pub(crate) use loom::thread::{Builder, JoinHandle, Thread, current, park};
    #[cfg(not(loom))]
    pub(crate) use std::sync::{Mutex, MutexGuard};
    #[cfg(not(loom))]
    pub(crate) use std::thread::{Builder, JoinHandle, Thread, current, park};

    /// Park the worker until an unpark, or until `due` when it is set; loom keeps no time, so
    /// its model parks until an unpark.
    pub(crate) fn park_until(due: Option<std::time::Instant>) {
        match due {
            #[cfg(not(loom))]
            Some(due) => {
                std::thread::park_timeout(due.saturating_duration_since(std::time::Instant::now()))
            }
            _ => park(),
        }
    }
}

use sync::{Mutex, MutexGuard, Thread};

mod builds_a_device_refused;
mod builds_of_computed_values;
mod built_value_ended_by_its_device;
mod call_refused_in_a_frame;
mod device_refusal;
mod doubling_wait;
mod read_refusal;
mod worker_builds;
mod written_before_the_scope_starts;

use builds_a_device_refused::BuiltAgainAfterAFailureOutsideTheGraph;
use builds_of_computed_values::BuildsReported;
pub use builds_of_computed_values::{
    BuildFailure, BuildsOfAComputedValue, BuildsOfAScope, ComputedValueDeclared, LastBuild,
};
use built_value_ended_by_its_device::BuildInFlight;
pub use built_value_ended_by_its_device::{
    EndOfABuiltValue, the_end_of_the_value_this_build_returns,
};
pub use call_refused_in_a_frame::{CallRefusedInAFrame, CallTooSlowForAFrame};
pub use device_refusal::{DeviceRefusal, WhyTheDeviceRefused};
pub use doubling_wait::{DoublingWait, FIRST_DOUBLING_WAIT, LONGEST_DOUBLING_WAIT};
use read_refusal::{ReadOfAComputedValueNotYetBuilt, Refusal, refuse, refuse_the_read};
pub use read_refusal::{ReadRefused, fail_this_build_on_a_computed_value_not_yet_built};

type AnyValue = Arc<dyn Any + Send + Sync>;
type BuildOfAnyValue = Arc<dyn Fn() -> Result<AnyValue, BuildFailure> + Send + Sync>;
type EqualityOfAnyValues = fn(&dyn Any, &dyn Any) -> bool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScopeId(u64);

impl ScopeId {
    fn next() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// The slot a handle names, in the scope it was declared in.
#[derive(Clone, Copy)]
struct SlotOf {
    scope_id: ScopeId,
    slot: usize,
}

impl SlotOf {
    fn in_scope(self, scope_id: ScopeId) -> usize {
        self.read_in_scope(scope_id)
            .unwrap_or_else(|_| refuse(Refusal::HandleOfAnotherScope))
    }

    fn read_in_scope(self, scope_id: ScopeId) -> Result<usize, ReadRefused> {
        if self.scope_id == scope_id {
            Ok(self.slot)
        } else {
            Err(ReadRefused::HandleOfAnotherScope)
        }
    }
}

/// An input of a scope holding a `T`, read with [`Input::get`] in a build or a frame.
pub struct Input<T> {
    slot: SlotOf,
    of: PhantomData<fn() -> T>,
}

/// A value computed from a scope's inputs and other computed values, holding a `T`, read with
/// [`Computed::get`] in a build or a frame.
pub struct Computed<T> {
    slot: SlotOf,
    of: PhantomData<fn() -> T>,
}

impl<T> Clone for Input<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Input<T> {}
impl<T> Clone for Computed<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Computed<T> {}

/// What a build or a frame on this thread reads from.
enum Reading {
    Build {
        scope_id: ScopeId,
        values: Vec<Option<AnyValue>>,
        read: Vec<usize>,
        running: EndOfABuiltValue,
    },
    Frame {
        scope_id: ScopeId,
        values: Vec<Option<AnyValue>>,
    },
}

struct Declaring {
    scope_id: ScopeId,
    slots: Vec<Slot>,
}

#[cfg(not(loom))]
std::thread_local! {
    static READING: RefCell<Option<Reading>> = const { RefCell::new(None) };
    static DECLARING: RefCell<Option<Declaring>> = const { RefCell::new(None) };
}

#[cfg(loom)]
loom::thread_local! {
    static READING: RefCell<Option<Reading>> = RefCell::new(None);
    static DECLARING: RefCell<Option<Declaring>> = RefCell::new(None);
}

fn replace_reading(reading: Option<Reading>) -> Option<Reading> {
    READING.with(|cell| cell.replace(reading))
}

fn replace_declaring(declaring: Option<Declaring>) -> Option<Declaring> {
    DECLARING.with(|cell| cell.replace(declaring))
}

fn read_slot(slot: SlotOf) -> Result<Option<AnyValue>, ReadRefused> {
    READING.with(|reading| match &mut *reading.borrow_mut() {
        None if DECLARING.with(|declaring| declaring.borrow().is_some()) => {
            Err(ReadRefused::InTheBody)
        }
        None => Err(ReadRefused::OutsideABuildOrAFrame),
        Some(Reading::Build {
            scope_id,
            values,
            read,
            ..
        }) => {
            let slot = slot.read_in_scope(*scope_id)?;
            read.push(slot);
            Ok(values[slot].clone())
        }
        Some(Reading::Frame { scope_id, values }) => {
            Ok(values[slot.read_in_scope(*scope_id)?].clone())
        }
    })
}

impl<T: Send + Sync + 'static> Input<T> {
    /// The input's value: in a build, as it was when the build started, recorded as read; in a
    /// frame, as of the frame's boundary. Refused anywhere else.
    #[must_use]
    pub fn get(self) -> Arc<T> {
        self.try_get()
            .unwrap_or_else(|refused| refuse_the_read(refused))
    }

    /// [`Input::get`], answering why instead of panicking when it reads no value.
    pub fn try_get(self) -> Result<Arc<T>, ReadRefused> {
        Ok(read_slot(self.slot)?
            .expect("an input always holds a value")
            .downcast::<T>()
            .expect("an input holds its own type"))
    }
}

impl<T: Send + Sync + 'static> Computed<T> {
    /// The computed value: in a build, as it was when the build started, recorded as read, and a
    /// value not yet built fails the build until it is built; in a frame, always a value, since
    /// frames run only once every computed value has one. Refused anywhere else.
    #[must_use]
    pub fn get(self) -> Arc<T> {
        self.try_get()
            .unwrap_or_else(|refused| refuse_the_read(refused))
    }

    /// [`Computed::get`], answering why instead of panicking or failing the build when it reads
    /// no value.
    pub fn try_get(self) -> Result<Arc<T>, ReadRefused> {
        match read_slot(self.slot)? {
            Some(value) => Ok(value
                .downcast::<T>()
                .expect("a computed value holds its own type")),
            None => Err(ReadRefused::ComputedValueNotYetBuilt),
        }
    }
}

fn declare_slot(scope_id: ScopeId, slots: &mut Vec<Slot>, slot: Slot) -> SlotOf {
    slots.push(slot);
    SlotOf {
        scope_id,
        slot: slots.len() - 1,
    }
}

/// Declare a value `build` computes from what it reads with `.get()`, into the scope being
/// declared on this thread, named in its node's diagnostics by the type it holds and where it is
/// declared. Refused outside [`ScopeBeingDeclared::declare`].
#[track_caller]
pub fn computed<T, E, B>(build: B) -> Computed<T>
where
    T: PartialEq + Send + Sync + 'static,
    E: fmt::Display,
    B: Fn() -> Result<T, E> + Send + Sync + 'static,
{
    computed_declared_as(
        ComputedValueDeclared::InRust {
            holding: std::any::type_name::<T>(),
            at: Location::caller(),
        },
        move || build().map_err(|error| BuildFailure::Returned(error.to_string())),
    )
}

/// [`computed`], for a binding that names the value in its node's diagnostics itself, as
/// `declared` says, and words why a build failed itself: as an error it returned, or as a
/// device that refused it.
pub fn computed_declared_as<T, B>(declared: ComputedValueDeclared, build: B) -> Computed<T>
where
    T: PartialEq + Send + Sync + 'static,
    B: Fn() -> Result<T, BuildFailure> + Send + Sync + 'static,
{
    let build: BuildOfAnyValue = Arc::new(move || build().map(|value| Arc::new(value) as AnyValue));
    let slot = Slot {
        role: SlotRole::Computed {
            build,
            read_at: Vec::new(),
            last_build: LastBuild::NotYetBuilt,
            declared,
            built_again: BuiltAgainAfterAFailureOutsideTheGraph::default(),
            value_built_by: None,
        },
        value: None,
        changed_at: 0,
        equal: equal_as::<T>,
    };
    DECLARING.with(|declaring| {
        let Some(declaring) = &mut *declaring.borrow_mut() else {
            refuse(Refusal::ComputedOutsideADeclaration)
        };
        Computed {
            slot: declare_slot(declaring.scope_id, &mut declaring.slots, slot),
            of: PhantomData,
        }
    })
}

/// A slot a build read, and the revision it had changed at when the build started.
struct Read {
    slot: usize,
    seen: u64,
}

enum SlotRole {
    Input,
    Computed {
        build: BuildOfAnyValue,
        read_at: Vec<Read>,
        last_build: LastBuild,
        declared: ComputedValueDeclared,
        built_again: BuiltAgainAfterAFailureOutsideTheGraph,
        /// The build whose value the slot holds, until its device ends it.
        value_built_by: Option<BuildNumber>,
    },
}

/// A build of one scope's computed values, counted from 1 in the order the worker starts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BuildNumber(u64);

struct Slot {
    role: SlotRole,
    value: Option<AnyValue>,
    changed_at: u64,
    equal: EqualityOfAnyValues,
}

struct ScopeSlots {
    revision: u64,
    slots: Vec<Slot>,
    /// Set by the writer as the scope closes; the worker starts no build once it sees it.
    closing: bool,
    /// How many reports of the builds were taken, so an older one never replaces a newer one.
    reports_taken: u64,
    /// How many builds the worker started.
    builds_started: u64,
    /// The build the worker runs off the lock, from when it starts until it lands or is thrown
    /// away.
    in_flight: Option<BuildInFlight>,
}

/// A build to run off the lock: the slot it builds and the slots' values and revisions as it
/// starts.
struct NextBuild {
    index: usize,
    number: BuildNumber,
    build: BuildOfAnyValue,
    values: Vec<Option<AnyValue>>,
    changed_at: Vec<u64>,
}

impl ScopeSlots {
    /// How the builds of the computed value in slot `index` stand at `now`; `None` for an input.
    fn builds_of(&self, index: usize, now: Instant) -> Option<BuildsOfAComputedValue> {
        let slot = &self.slots[index];
        match &slot.role {
            SlotRole::Input => None,
            SlotRole::Computed {
                last_build,
                declared,
                ..
            } => Some(BuildsOfAComputedValue {
                declared: declared.clone(),
                has_a_value: slot.value.is_some(),
                last_build: last_build.clone(),
                building_again: self.is_left_to_build(index, now),
            }),
        }
    }

    fn values(&self) -> Vec<Option<AnyValue>> {
        self.slots.iter().map(|slot| slot.value.clone()).collect()
    }

    /// A report of how the builds of each computed value stand, to publish once the lock is let
    /// go: a write or a landed build can leave any of them to build again.
    fn take_a_report_of_the_builds(&mut self) -> BuildsReported {
        self.reports_taken += 1;
        let now = Instant::now();
        BuildsReported {
            taken: self.reports_taken,
            closed: false,
            of_each: (0..self.slots.len())
                .filter_map(|index| self.builds_of(index, now))
                .collect(),
        }
    }

    fn any_changed_since(&self, read_at: &[Read]) -> bool {
        read_at
            .iter()
            .any(|read| self.slots[read.slot].changed_at > read.seen)
    }

    fn is_left_to_build(&self, index: usize, now: Instant) -> bool {
        match &self.slots[index].role {
            SlotRole::Input => false,
            SlotRole::Computed {
                read_at,
                last_build,
                built_again,
                ..
            } => {
                *last_build == LastBuild::NotYetBuilt
                    || self.any_changed_since(read_at)
                    || built_again.is_due(now)
            }
        }
    }

    /// The soonest a build its device refused is built again.
    fn soonest_built_again(&self) -> Option<Instant> {
        self.slots
            .iter()
            .filter_map(|slot| match &slot.role {
                SlotRole::Computed { built_again, .. } => built_again.due(),
                SlotRole::Input => None,
            })
            .min()
    }

    fn is_settled(&self) -> bool {
        let now = Instant::now();
        (0..self.slots.len()).all(|index| !self.is_left_to_build(index, now))
    }

    /// Store `value` in slot `index` and return it to hand over, unless it equals the value the
    /// slot holds. The slot's previous value is never its last holder: the frame view or the
    /// hand-over holds it too.
    fn store(&mut self, index: usize, value: &AnyValue) -> Option<AnyValue> {
        (!self.holds_equal(index, value)).then(|| self.replace(index, value))
    }

    /// Whether slot `index` holds a value equal to `value`, by the value's `PartialEq`.
    fn holds_equal(&self, index: usize, value: &AnyValue) -> bool {
        let slot = &self.slots[index];
        slot.value
            .as_ref()
            .is_some_and(|held| (slot.equal)(held.as_ref(), value.as_ref()))
    }

    /// Put `value` in slot `index` as a change, and return it to hand over.
    fn replace(&mut self, index: usize, value: &AnyValue) -> AnyValue {
        self.revision += 1;
        let slot = &mut self.slots[index];
        slot.value = Some(Arc::clone(value));
        slot.changed_at = self.revision;
        Arc::clone(value)
    }

    /// The first slot left to build, in declaration order from `first`, wrapping around.
    fn next_build(&mut self, first: usize) -> Option<NextBuild> {
        let count = self.slots.len();
        let now = Instant::now();
        let index = (0..count)
            .map(|offset| (first + offset) % count)
            .find(|index| self.is_left_to_build(*index, now))?;
        let SlotRole::Computed { build, .. } = &self.slots[index].role else {
            unreachable!("only a computed slot is left to build")
        };
        self.builds_started += 1;
        let number = BuildNumber(self.builds_started);
        self.in_flight = Some(BuildInFlight::new(index, number));
        Some(NextBuild {
            index,
            number,
            build: Arc::clone(build),
            values: self.values(),
            changed_at: self.slots.iter().map(|slot| slot.changed_at).collect(),
        })
    }

    /// Record how the build in flight, build `number` of slot `index`, went, and return its value
    /// to hand over when it changed. A failure keeps the previous value, built again when what it
    /// read changes, or, refused by its device, after a wait. A value whose device stream ended
    /// before its build landed fails as what ended it, and is built again after a wait.
    fn record_build(
        &mut self,
        index: usize,
        number: BuildNumber,
        read_at: Vec<Read>,
        built: &Result<AnyValue, BuildFailure>,
    ) -> Option<AnyValue> {
        let ended_before_it_landed = self.take_an_end_before_it_landed(index, number, built);
        let SlotRole::Computed { last_build, .. } = &self.slots[index].role else {
            unreachable!("only a computed slot is built")
        };
        let builds = last_build.builds() + 1;
        let (handed_over, last_build) = match (built, &ended_before_it_landed) {
            (Ok(_), Some(why)) => (
                None,
                LastBuild::Failed {
                    builds,
                    why: why.clone(),
                },
            ),
            // Caught here, the panic unwinds no further than the comparison, so the lock the
            // worker holds is not poisoned and the slot is left as it was.
            (Ok(value), None) => {
                match catch_unwind(AssertUnwindSafe(|| self.store(index, value))) {
                    Ok(handed_over) => (handed_over, LastBuild::Built { builds }),
                    Err(payload) => (
                        None,
                        LastBuild::Failed {
                            builds,
                            why: BuildFailure::ComparisonPanicked(message_of_a_panic(
                                payload.as_ref(),
                            )),
                        },
                    ),
                }
            }
            (Err(why), _) => (
                None,
                LastBuild::Failed {
                    builds,
                    why: why.clone(),
                },
            ),
        };
        let SlotRole::Computed {
            read_at: recorded_read_at,
            last_build: recorded_last_build,
            built_again,
            value_built_by,
            ..
        } = &mut self.slots[index].role
        else {
            unreachable!("only a computed slot is built")
        };
        if ended_before_it_landed.is_some() {
            built_again.after_a_failure_outside_the_graph(Instant::now());
        } else {
            built_again.after_a_build(built, Instant::now());
        }
        if handed_over.is_some() {
            *value_built_by = Some(number);
        }
        *recorded_read_at = read_at;
        *recorded_last_build = last_build;
        handed_over
    }
}

/// What one slot's hand-over cell holds between the writer or the worker and the frame view.
enum HandOver {
    Empty,
    /// The slot's newest value, not yet taken by the frame view.
    New(AnyValue),
    /// The value the frame view replaced, left for another thread to drop.
    Replaced(AnyValue),
}

impl HandOver {
    fn into_value(self) -> Option<AnyValue> {
        match self {
            HandOver::Empty => None,
            HandOver::New(value) | HandOver::Replaced(value) => Some(value),
        }
    }

    /// The new value the cell holds, leaving it empty; any other cell is left as it is.
    fn take_new(&mut self) -> Option<AnyValue> {
        match std::mem::replace(self, HandOver::Empty) {
            HandOver::New(value) => Some(value),
            other => {
                *self = other;
                None
            }
        }
    }

    /// The replaced value the cell holds, leaving it empty; any other cell is left as it is.
    fn take_replaced(&mut self) -> Option<AnyValue> {
        match std::mem::replace(self, HandOver::Empty) {
            HandOver::Replaced(value) => Some(value),
            other => {
                *self = other;
                None
            }
        }
    }
}

struct ScopeAcrossThreads {
    scope_id: ScopeId,
    slots: Mutex<ScopeSlots>,
    hand_over: Mutex<Vec<HandOver>>,
    /// Never held with another of the scope's locks.
    builds_reported: Arc<Mutex<BuildsReported>>,
}

const NO_LOCK_HELD_ACROSS_A_PANIC: &str = "a value's PartialEq panicked while the scope was locked";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect(NO_LOCK_HELD_ACROSS_A_PANIC)
}

/// The lock if no other thread holds it, for the frame thread, which never waits.
fn lock_if_free<T>(mutex: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match mutex.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::WouldBlock) => None,
        Err(TryLockError::Poisoned(_)) => panic!("{NO_LOCK_HELD_ACROSS_A_PANIC}"),
    }
}

fn equal_as<T: PartialEq + 'static>(left: &dyn Any, right: &dyn Any) -> bool {
    match (left.downcast_ref::<T>(), right.downcast_ref::<T>()) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

/// A node's scope while it is being declared: its inputs, then its computed values.
pub struct ScopeBeingDeclared {
    scope_id: ScopeId,
    slots: Vec<Slot>,
}

impl Default for ScopeBeingDeclared {
    fn default() -> Self {
        Self {
            scope_id: ScopeId::next(),
            slots: Vec::new(),
        }
    }
}

/// Gives the slots `computed` declared on this thread back to the scope, also when the body
/// unwinds.
struct DeclaringOnThisThread<'scope> {
    slots: &'scope mut Vec<Slot>,
    previous: Option<Declaring>,
}

impl Drop for DeclaringOnThisThread<'_> {
    fn drop(&mut self) {
        if let Some(declaring) = replace_declaring(self.previous.take()) {
            *self.slots = declaring.slots;
        }
    }
}

impl ScopeBeingDeclared {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// An input holding `value` until it is written.
    pub fn input<T: PartialEq + Send + Sync + 'static>(&mut self, value: T) -> Input<T> {
        let slot = Slot {
            role: SlotRole::Input,
            value: Some(Arc::new(value)),
            changed_at: 0,
            equal: equal_as::<T>,
        };
        Input {
            slot: declare_slot(self.scope_id, &mut self.slots, slot),
            of: PhantomData,
        }
    }

    /// Run a node's body once, with every [`computed`] it calls declared into this scope.
    pub fn declare<R>(&mut self, body: impl FnOnce() -> R) -> R {
        let previous = replace_declaring(Some(Declaring {
            scope_id: self.scope_id,
            slots: std::mem::take(&mut self.slots),
        }));
        let _declaring = DeclaringOnThisThread {
            slots: &mut self.slots,
            previous,
        };
        body()
    }

    /// Start the scope, and return it and the one view its frame thread reads. A scope with a
    /// computed value starts a worker thread to build it; a scope of inputs alone starts none.
    pub fn start(self) -> std::io::Result<(Scope, FrameView)> {
        let builds_anything = self
            .slots
            .iter()
            .any(|slot| matches!(slot.role, SlotRole::Computed { .. }));
        let mut slots = ScopeSlots {
            revision: 0,
            slots: self.slots,
            closing: false,
            reports_taken: 0,
            builds_started: 0,
            in_flight: None,
        };
        let initial = slots.values();
        let slot_count = initial.len();
        let builds_reported = slots.take_a_report_of_the_builds();
        let shared = Arc::new(ScopeAcrossThreads {
            scope_id: self.scope_id,
            slots: Mutex::new(slots),
            hand_over: Mutex::new((0..slot_count).map(|_| HandOver::Empty).collect()),
            builds_reported: Arc::new(Mutex::new(builds_reported)),
        });
        let worker = if builds_anything {
            let shared = Arc::clone(&shared);
            Some(
                sync::Builder::new()
                    .name("scope-builds".into())
                    .spawn(move || worker_builds::build_until_closed(&shared))?,
            )
        } else {
            None
        };
        let view = FrameView {
            ready: initial.iter().all(Option::is_some),
            values: initial,
            worker: worker.as_ref().map(|worker| worker.thread().clone()),
            shared: Arc::clone(&shared),
        };
        let writer = Scope { shared, worker };
        Ok((writer, view))
    }
}

/// The writer's side of a running scope: sets and wires write here.
#[must_use]
pub struct Scope {
    shared: Arc<ScopeAcrossThreads>,
    worker: Option<sync::JoinHandle<()>>,
}

/// The inputs one [`Scope::write`] writes, applied together once it has them all.
pub struct Writes {
    scope_id: ScopeId,
    values: Vec<(usize, AnyValue)>,
    /// A write here was refused; the whole write is, even if the refusal was caught.
    refused: bool,
}

impl Writes {
    /// Write `value` to `input` with the others. A later write of the same input wins.
    pub fn write<T: Send + Sync + 'static>(&mut self, input: Input<T>, value: T) {
        if input.slot.scope_id != self.scope_id {
            self.refused = true;
            refuse(Refusal::HandleOfAnotherScope);
        }
        let index = input.slot.slot;
        let value: AnyValue = Arc::new(value);
        match self
            .values
            .iter_mut()
            .find(|(written, _)| *written == index)
        {
            Some((_, earlier)) => *earlier = value,
            None => self.values.push((index, value)),
        }
    }
}

impl Scope {
    /// Write the inputs `writes` names, all as one write: a build or a frame sees all of them
    /// or none. A value equal to the one its input holds changes nothing.
    pub fn write(&self, writes: impl FnOnce(&mut Writes)) {
        let mut written = Writes {
            scope_id: self.shared.scope_id,
            values: Vec::new(),
            refused: false,
        };
        writes(&mut written);
        if written.refused || written.scope_id != self.shared.scope_id {
            refuse(Refusal::HandleOfAnotherScope);
        }
        let mut slots = lock(&self.shared.slots);
        // Every value is compared before any is stored, and a comparison that panics is caught
        // here, so the write is refused whole and the lock is not poisoned.
        let unchanged = catch_unwind(AssertUnwindSafe(|| {
            written
                .values
                .iter()
                .map(|(index, value)| slots.holds_equal(*index, value))
                .collect::<Vec<bool>>()
        }));
        let unchanged = match unchanged {
            Ok(unchanged) => unchanged,
            Err(payload) => {
                drop(slots);
                drop(written);
                resume_unwind(payload)
            }
        };
        let changed: Vec<(usize, AnyValue)> = written
            .values
            .iter()
            .zip(unchanged)
            .filter(|(_, unchanged)| !unchanged)
            .map(|((index, value), _)| (*index, slots.replace(*index, value)))
            .collect();
        if changed.is_empty() {
            drop(slots);
            drop(written);
            return;
        }
        let superseded = self.shared.hand_over(changed);
        let report = slots.take_a_report_of_the_builds();
        drop(slots);
        self.shared.publish(report);
        if let Some(worker) = &self.worker {
            worker.thread().unpark();
        }
        drop(superseded);
        drop(written);
    }

    /// A reader of how the builds of each computed value stand, for the node's diagnostics.
    #[must_use]
    pub fn builds(&self) -> BuildsOfAScope {
        BuildsOfAScope {
            reported: Arc::clone(&self.shared.builds_reported),
        }
    }

    /// How the last build of `computed` went.
    #[must_use]
    pub fn last_build_of<T>(&self, computed: Computed<T>) -> LastBuild {
        let index = computed.slot.in_scope(self.shared.scope_id);
        match &lock(&self.shared.slots).slots[index].role {
            SlotRole::Computed { last_build, .. } => last_build.clone(),
            SlotRole::Input => unreachable!("a computed handle names a computed slot"),
        }
    }

    /// Wait up to `timeout` until no computed value is left to build and the builds' newest
    /// report is published, for tests; whether it settled.
    #[must_use]
    pub fn wait_until_settled(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let settled_at_report = lock_if_free(&self.shared.slots)
                .filter(|slots| slots.is_settled())
                .map(|slots| slots.reports_taken);
            if settled_at_report
                .is_some_and(|taken| lock(&self.shared.builds_reported).taken >= taken)
            {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

impl Drop for Scope {
    /// Close the scope: a build in flight finishes, no pending build starts, and what the hand-over
    /// still holds, replaced values and values the frame view never took, is dropped here rather
    /// than with the view. A lock poisoned by a value's `PartialEq` still closes the scope, since
    /// this may run while that panic unwinds.
    fn drop(&mut self) {
        self.shared
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closing = true;
        self.shared
            .builds_reported
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .closed = true;
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
        let released: Vec<AnyValue> = self
            .shared
            .hand_over
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter_mut()
            .filter_map(|cell| std::mem::replace(cell, HandOver::Empty).into_value())
            .collect();
        drop(released);
    }
}

fn message_of_a_panic(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "a panic with no message".to_string()
    }
}

impl ScopeAcrossThreads {
    /// Hand each changed value over to the frame view, all under one lock, in place of what its
    /// slot's cell held: a value the view has not taken yet, or one it replaced. Return those,
    /// and every other value the view replaced, to drop outside the locks.
    fn hand_over(&self, changed: impl IntoIterator<Item = (usize, AnyValue)>) -> Vec<AnyValue> {
        let mut hand_over = lock(&self.hand_over);
        let mut released: Vec<AnyValue> = hand_over
            .iter_mut()
            .filter_map(HandOver::take_replaced)
            .collect();
        released.extend(changed.into_iter().filter_map(|(index, value)| {
            std::mem::replace(&mut hand_over[index], HandOver::New(value)).into_value()
        }));
        released
    }

    /// Publish `report` for the node's diagnostics, unless a report taken after it already is.
    fn publish(&self, report: BuildsReported) {
        let mut reported = lock(&self.builds_reported);
        if report.taken > reported.taken {
            reported.taken = report.taken;
            reported.of_each = report.of_each;
        }
    }

    /// Drop the values the frame view replaced, outside the lock.
    fn release_replaced(&self) {
        let mut hand_over = lock(&self.hand_over);
        let released: Vec<AnyValue> = hand_over
            .iter_mut()
            .filter_map(HandOver::take_replaced)
            .collect();
        drop(hand_over);
        drop(released);
    }
}

/// The frame thread's view of a scope. It changes only at [`FrameView::flush`].
#[must_use]
pub struct FrameView {
    values: Vec<Option<AnyValue>>,
    ready: bool,
    worker: Option<Thread>,
    shared: Arc<ScopeAcrossThreads>,
}

/// Gives the view its values back from this thread's frame reading, also when the frame
/// unwinds.
struct FrameReadingOnThisThread<'view> {
    values: &'view mut Vec<Option<AnyValue>>,
    previous: Option<Reading>,
}

impl Drop for FrameReadingOnThisThread<'_> {
    fn drop(&mut self) {
        if let Some(Reading::Frame { values, .. }) = replace_reading(self.previous.take()) {
            *self.values = values;
        }
    }
}

impl FrameView {
    /// Take every value handed over since the last flush, at a frame boundary, all under one
    /// lock, so the view never holds part of one write. Never blocks and never allocates: if
    /// another thread holds the hand-over, the view stays as it is until the next flush. Each
    /// value it replaces is left in its slot's cell, for the worker, or the next write of that
    /// slot, to drop.
    pub fn flush(&mut self) {
        let Some(mut hand_over) = lock_if_free(&self.shared.hand_over) else {
            return;
        };
        let mut replaced_any = false;
        for (slot, cell) in hand_over.iter_mut().enumerate() {
            let Some(value) = cell.take_new() else {
                continue;
            };
            if let Some(replaced) = self.values[slot].replace(value) {
                *cell = HandOver::Replaced(replaced);
                replaced_any = true;
            }
        }
        drop(hand_over);
        if replaced_any && let Some(worker) = &self.worker {
            worker.unpark();
        }
        if !self.ready {
            self.ready = self.values.iter().all(Option::is_some);
        }
    }

    /// Flush, then run `frame` with `.get()` reading this view, once every computed value has
    /// its first value; none until then.
    pub fn run_frame<R>(&mut self, frame: impl FnOnce() -> R) -> Option<R> {
        self.flush();
        if !self.ready {
            return None;
        }
        let previous = replace_reading(Some(Reading::Frame {
            scope_id: self.shared.scope_id,
            values: std::mem::take(&mut self.values),
        }));
        let _reading = FrameReadingOnThisThread {
            values: &mut self.values,
            previous,
        };
        Some(frame())
    }
}
