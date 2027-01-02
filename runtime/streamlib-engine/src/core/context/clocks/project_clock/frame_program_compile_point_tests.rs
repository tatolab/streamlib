// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use streamlib_ipc_types::{FrameProgramTickAnswered, FrameProgramTickOutcome};

use super::collections_of_a_tick_of_the_beat::NodesOnTheBeatAndTheirLinks;
use super::frame_program_compile_point::{
    FrameProgramCompilePoint, FrameProgramCompilesCounted, FrameProgramTickAtTheCompilePoint,
    FrameProgramTickTurnToSubmit, FrameProgramWorkerNumber, HowACollectionCompiles,
    WhetherATickOfTheBeatRuns,
};
use super::frame_program_ticks_submitted_together::WhenATickIsAnswered;
use crate::core::test_support::CapturedTracingEvents;
use crate::vulkan::rhi::note_a_queue_submission;

pub(super) const CUTOFF: Duration = Duration::from_millis(150);
pub(super) const FREE_OF_THE_BARRIER: HowACollectionCompiles =
    HowACollectionCompiles::ByItsCutoff(CUTOFF);

/// A graph of nodes on the beat, each by its depth, with no link between them.
fn the_depths(depths: &[(&str, u32)]) -> NodesOnTheBeatAndTheirLinks {
    NodesOnTheBeatAndTheirLinks {
        depth_of_each_node: depths
            .iter()
            .map(|(node, depth)| ((*node).to_owned(), *depth))
            .collect(),
        links: Vec::new(),
    }
}

/// Each submission ticks made, the ticks in it by node, in its order.
#[derive(Clone, Default)]
pub(super) struct TicksRun(Arc<Mutex<Vec<Vec<String>>>>);

impl TicksRun {
    /// Every tick submitted, by node, in the order submitted.
    pub(super) fn taken(&self) -> Vec<String> {
        self.submissions_taken().concat()
    }

    /// Each submission made, the ticks in it by node.
    pub(super) fn submissions_taken(&self) -> Vec<Vec<String>> {
        std::mem::take(&mut self.0.lock())
    }

    /// The tick `tick` of `node`'s program `program_id`: it prepares as
    /// `preparing` does, then submits with the rest of its compile, noted
    /// here, its helper answered only then.
    fn submitting(
        &self,
        node: &str,
        program_id: u64,
        tick: u64,
        preparing: impl FnOnce() + Send + 'static,
    ) -> impl FnOnce(FrameProgramTickTurnToSubmit<'_>) -> FrameProgramTickAnswered + Send + 'static
    {
        let once_submitted = WhenATickIsAnswered::OnceSubmitted;
        self.submitting_answered(node, (program_id, tick), once_submitted, preparing)
    }

    /// [`Self::submitting`] for the program and the tick named, its helper
    /// answered as `is_answered` says.
    pub(super) fn submitting_answered(
        &self,
        node: &str,
        (program_id, tick): (u64, u64),
        is_answered: WhenATickIsAnswered,
        preparing: impl FnOnce() + Send + 'static,
    ) -> impl FnOnce(FrameProgramTickTurnToSubmit<'_>) -> FrameProgramTickAnswered + Send + 'static
    {
        let ran = self.clone();
        let node = node.to_owned();
        move |turn| {
            preparing();
            turn.submitting_with_the_rest_of_its_compile(
                node,
                is_answered,
                |nodes: Vec<String>| {
                    let submitted_together = nodes.iter().map(|_| ()).collect();
                    ran.0.lock().push(nodes);
                    submitted_together
                },
            );
            FrameProgramTickAnswered::of(program_id, 1, tick, FrameProgramTickOutcome::Submitted)
        }
    }
}

/// Hand in a tick of `node`'s program 1, numbered `tick`, on a thread of its
/// own, compiling as `how` says, which submits in its turn; the thread
/// answers what became of it.
pub(super) fn hand_in(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    tick: u64,
    how: HowACollectionCompiles,
    ran: &TicksRun,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    hand_in_a_tick_of_the_program(compile_point, node, 1, tick, how, ran)
}

/// [`hand_in`] for the program `program_id`.
fn hand_in_a_tick_of_the_program(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    program_id: u64,
    tick: u64,
    how: HowACollectionCompiles,
    ran: &TicksRun,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    hand_in_running(
        compile_point,
        node,
        (program_id, tick),
        how,
        ran.submitting(node, program_id, tick, || {}),
    )
}

/// The worker each node hands its ticks in from, unless a test starts another.
pub(super) const THE_FIRST_WORKER: FrameProgramWorkerNumber = FrameProgramWorkerNumber::numbered(0);

/// Hand in a tick of `node`'s program `program_id`, on the tick `tick` of the
/// beat, on a thread of its own, compiling as `how` says, which runs as
/// `the_tick` does once compiled; the thread answers what became of it.
pub(super) fn hand_in_running(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    (program_id, tick): (u64, u64),
    how: HowACollectionCompiles,
    the_tick: impl FnOnce(FrameProgramTickTurnToSubmit<'_>) -> FrameProgramTickAnswered + Send + 'static,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    hand_in_from_the_worker(
        compile_point,
        node,
        THE_FIRST_WORKER,
        (program_id, Some(tick as i64)),
        how,
        the_tick,
    )
}

/// [`hand_in_running`] from the worker `worker_number` of `node`, on the tick
/// `beat_tick` of the beat, or on none.
pub(super) fn hand_in_from_the_worker(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    worker_number: FrameProgramWorkerNumber,
    (program_id, beat_tick): (u64, Option<i64>),
    how: HowACollectionCompiles,
    the_tick: impl FnOnce(FrameProgramTickTurnToSubmit<'_>) -> FrameProgramTickAnswered + Send + 'static,
) -> JoinHandle<Option<FrameProgramTickAnswered>> {
    let compile_point = Arc::clone(compile_point);
    let node = node.to_owned();
    std::thread::spawn(move || {
        match compile_point.run_in_its_compile(
            &node,
            worker_number,
            (program_id, 0, beat_tick),
            move || how,
            || false,
            the_tick,
        ) {
            FrameProgramTickAtTheCompilePoint::Answered(answered) => Some(*answered),
            FrameProgramTickAtTheCompilePoint::NotAMember
            | FrameProgramTickAtTheCompilePoint::Withdrawn => None,
        }
    })
}

/// What `handed_in` answered, once it has, within `within`.
pub(super) fn answered_within<Answer>(handed_in: JoinHandle<Answer>, within: Duration) -> Answer {
    let until = Instant::now() + within;
    while !handed_in.is_finished() {
        assert!(
            Instant::now() < until,
            "a tick waits for its turn past {within:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    handed_in.join().unwrap()
}

pub(super) const A_TURN_COMES_WITHIN: Duration = Duration::from_secs(2);

const A_TICK_HANDED_IN_IS_COLLECTED_WITHIN: Duration = Duration::from_secs(2);

/// Wait, at most [`A_TICK_HANDED_IN_IS_COLLECTED_WITHIN`], until a tick the
/// worker `worker_number` of `node` handed in is in a collection still open.
pub(super) fn wait_until_a_tick_of_the_worker_is_collected(
    compile_point: &FrameProgramCompilePoint,
    node: &str,
    worker_number: FrameProgramWorkerNumber,
) {
    let until = Instant::now() + A_TICK_HANDED_IN_IS_COLLECTED_WITHIN;
    while !compile_point.a_tick_of_the_worker_is_in_an_open_collection(node, worker_number) {
        assert!(
            Instant::now() < until,
            "no tick of {node}'s worker {worker_number:?} is collected within \
             {A_TICK_HANDED_IN_IS_COLLECTED_WITHIN:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Have each of `nodes` tick twice free of the barrier, one after another, so
/// each is expected in the collections after, having run the same two ticks.
/// They come upstream first: until a member's first tick it counts as a node
/// off the GPU, which parts the members on either side of it, and what each ran
/// is forgotten as it joins them again.
pub(super) fn each_ticks_lately(
    compile_point: &Arc<FrameProgramCompilePoint>,
    nodes: &[&str],
    ran: &TicksRun,
) {
    for tick in 0..=1 {
        for node in nodes {
            let handed_in = hand_in(compile_point, node, tick, FREE_OF_THE_BARRIER, ran);
            assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
        }
    }
    ran.taken();
}

/// A node the step coordinator did not place on the beat is no member: its
/// tick is never run, and is left to its caller to run.
///
/// Red without the check: the tick waits in a collection no one compiles.
#[test]
fn a_tick_of_a_node_not_on_the_beat_is_left_to_its_caller() {
    let compile_point = FrameProgramCompilePoint::default();
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("on_the_beat", 0)]));

    let left_to_its_caller = compile_point.run_in_its_compile(
        "off_the_beat",
        THE_FIRST_WORKER,
        (1, 0, Some(0)),
        || FREE_OF_THE_BARRIER,
        || false,
        |_| panic!("the tick of a node off the beat is never run"),
    );

    assert!(matches!(
        left_to_its_caller,
        FrameProgramTickAtTheCompilePoint::NotAMember
    ));
    assert_eq!(
        compile_point.counted(),
        FrameProgramCompilesCounted::default()
    );
}

/// Two members at one depth that both ticked lately are compiled together
/// once both are in, in node order whichever came first, and not at the
/// cutoff.
///
/// Red without the expected set: each tick compiles alone as it arrives.
#[test]
fn members_at_one_depth_compile_together_in_node_order_once_every_one_is_in() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("b_grade", 0), ("a_render", 0)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["a_render", "b_grade"], &ran);
    let before = compile_point.counted();

    let grade = hand_in(&compile_point, "b_grade", 2, FREE_OF_THE_BARRIER, &ran);
    std::thread::sleep(CUTOFF / 3);
    let render = hand_in(&compile_point, "a_render", 2, FREE_OF_THE_BARRIER, &ran);
    for handed_in in [grade, render] {
        assert_eq!(
            answered_within(handed_in, A_TURN_COMES_WITHIN).map(|answered| answered.tick),
            Some(2)
        );
    }

    assert_eq!(ran.taken(), ["a_render", "b_grade"]);
    let after = compile_point.counted();
    assert_eq!(after.compiles - before.compiles, 1);
    assert_eq!(after.ticks_compiled - before.ticks_compiled, 2);
    assert_eq!(
        after.compiles_at_their_cutoff,
        before.compiles_at_their_cutoff
    );
}

/// A member with two programs hands their ticks in one after the other, as
/// its worker does: each tick finds the member in, so none waits for the
/// cutoff for a tick of the other program, which cannot come until it is
/// answered.
///
/// Red with each program expected on its own: every collection waits for
/// the other program's tick and compiles at its cutoff.
#[test]
fn a_member_ticking_two_programs_in_turn_never_waits_for_its_cutoff() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("scene", 0)]));
    let ran = TicksRun::default();

    for tick in 1..=3 {
        for program_id in [1, 2] {
            let handed_in = hand_in_a_tick_of_the_program(
                &compile_point,
                "scene",
                program_id,
                tick,
                FREE_OF_THE_BARRIER,
                &ran,
            );
            let answered =
                answered_within(handed_in, A_TURN_COMES_WITHIN).expect("the tick is answered");
            assert_eq!((answered.program_id, answered.tick), (program_id, tick));
        }
    }

    let counted = compile_point.counted();
    assert_eq!(counted.ticks_compiled, 6, "{counted:?}");
    assert_eq!(counted.compiles_at_their_cutoff, 0, "{counted:?}");
}

/// A member whose helper was killed hands no tick in: the other member's
/// tick is compiled at its cutoff, never later, and once the killed member
/// has missed the one collection it was expected in, the other's ticks compile
/// as they arrive.
///
/// Red without the cutoff: the live member's tick waits for good.
#[test]
fn a_killed_members_absence_delays_no_tick_past_its_cutoff() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("killed", 0), ("live", 0)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["killed", "live"], &ran);
    let cutoffs_before = compile_point.counted().compiles_at_their_cutoff;

    let mut waits = Vec::new();
    for tick in 2..=4 {
        let handed_in_at = Instant::now();
        let handed_in = hand_in(&compile_point, "live", tick, FREE_OF_THE_BARRIER, &ran);
        let answered = answered_within(handed_in, A_TURN_COMES_WITHIN);
        assert_eq!(answered.map(|answered| answered.tick), Some(tick));
        waits.push(handed_in_at.elapsed());
    }

    let slack = Duration::from_millis(100);
    assert!(
        waits.iter().all(|waited| *waited < CUTOFF + slack),
        "no tick waits past its cutoff: {waits:?}"
    );
    assert!(waits[0] >= CUTOFF, "{waits:?}");
    assert!(
        waits[1] < CUTOFF && waits[2] < CUTOFF,
        "a member gone for a tick is expected no more: {waits:?}"
    );
    assert_eq!(
        compile_point.counted().compiles_at_their_cutoff - cutoffs_before,
        1
    );
}

/// A member that leaves, as its helper is torn down, is expected no more: a
/// collection waiting on it compiles at once, and so does the one its own tick
/// still waits in, whose surfaces others may have been told of. Started again,
/// it is late for the tick the staying one ran, and waits in the one after.
///
/// Red without the leave: each collection waits for good for a member that
/// hands nothing in.
#[test]
fn a_member_leaving_releases_the_collection_and_has_its_own_tick_submitted() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("leaving", 0), ("staying", 0)]));
    let ran = TicksRun::default();
    let behind_the_barrier = HowACollectionCompiles::ByTheLedger;
    // Behind the barrier only the ledger tells a member finished; the
    // members first tick free of it, so each is a member before the test.
    each_ticks_lately(&compile_point, &["leaving", "staying"], &ran);

    let staying = hand_in(&compile_point, "staying", 2, behind_the_barrier, &ran);
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, "staying", THE_FIRST_WORKER);
    assert!(!staying.is_finished(), "it waits for the leaving member");
    compile_point.a_member_leaves("leaving", THE_FIRST_WORKER);
    assert_eq!(
        answered_within(staying, A_TURN_COMES_WITHIN).map(|answered| answered.tick),
        Some(2)
    );

    let started_again = FrameProgramWorkerNumber::numbered(1);
    let the_one_started_again_hands_in = |tick| {
        hand_in_from_the_worker(
            &compile_point,
            "leaving",
            started_again,
            (1, Some(tick as i64)),
            behind_the_barrier,
            ran.submitting("leaving", 1, tick, || {}),
        )
    };
    let late = the_one_started_again_hands_in(2);
    assert!(answered_within(late, A_TURN_COMES_WITHIN).is_some());
    let leaving = the_one_started_again_hands_in(3);
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, "leaving", started_again);
    assert!(!leaving.is_finished(), "it waits for the staying member");
    compile_point.a_member_leaves("leaving", started_again);

    assert_eq!(
        answered_within(leaving, A_TURN_COMES_WITHIN).map(|answered| answered.tick),
        Some(3)
    );
    assert_eq!(compile_point.counted().ticks_withdrawn, 0);
    assert_eq!(
        ran.submissions_taken(),
        [["staying"], ["leaving"], ["leaving"]]
    );
}

/// A worker that left before it handed its tick in, as a worker past its
/// look at its helper does while its bridge's teardown runs, has the tick
/// withdrawn at once rather than waiting on another member, and a worker
/// started again for the node hands its ticks in as before, untouched by the
/// first worker leaving again.
///
/// Red without the check for a worker gone: the tick handed in after its
/// worker left runs. Red with a leave closing the collection of any tick of
/// the node: the replacement's tick is submitted without the staying member's.
#[test]
fn a_worker_that_left_hands_no_tick_in_while_its_replacement_does() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("leaving", 0), ("staying", 0)]));
    let ran = TicksRun::default();
    let behind_the_barrier = HowACollectionCompiles::ByTheLedger;
    each_ticks_lately(&compile_point, &["leaving", "staying"], &ran);
    let first_worker = THE_FIRST_WORKER;
    let replacement = FrameProgramWorkerNumber::numbered(1);

    compile_point.a_member_leaves("leaving", first_worker);
    let handed_in_after_it_left = hand_in_from_the_worker(
        &compile_point,
        "leaving",
        first_worker,
        (1, Some(2)),
        behind_the_barrier,
        |_turn| panic!("a tick of a worker that left never runs"),
    );
    assert!(
        answered_within(handed_in_after_it_left, A_TURN_COMES_WITHIN).is_none(),
        "its tick is withdrawn"
    );

    let ticks_withdrawn_before = compile_point.counted().ticks_withdrawn;
    let the_replacement_hands_in = |tick| {
        hand_in_from_the_worker(
            &compile_point,
            "leaving",
            replacement,
            (1, Some(tick as i64)),
            behind_the_barrier,
            ran.submitting("leaving", 1, tick, || {}),
        )
    };
    // The staying member runs this one alone, so the late one waits for no one.
    let alone = hand_in(&compile_point, "staying", 2, behind_the_barrier, &ran);
    assert!(answered_within(alone, A_TURN_COMES_WITHIN).is_some());
    let late = the_replacement_hands_in(2);
    assert!(answered_within(late, A_TURN_COMES_WITHIN).is_some());
    let replaced = the_replacement_hands_in(3);
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, "leaving", replacement);
    assert!(!replaced.is_finished(), "it waits for the staying member");
    compile_point.a_member_leaves("leaving", first_worker);
    let staying = hand_in(&compile_point, "staying", 3, behind_the_barrier, &ran);

    for handed_in in [replaced, staying] {
        assert_eq!(
            answered_within(handed_in, A_TURN_COMES_WITHIN).map(|answered| answered.tick),
            Some(3)
        );
    }
    assert_eq!(
        ran.submissions_taken(),
        [vec!["staying"], vec!["leaving"], vec!["leaving", "staying"]]
    );
    assert_eq!(
        compile_point.counted().ticks_withdrawn,
        ticks_withdrawn_before
    );
}

/// Behind the step barrier a collection never compiles at a cutoff: it waits
/// for the ledger, and compiles once the absent member finished the step.
///
/// Red with a cutoff behind the barrier: the tick compiles alone before the
/// ledger says anything.
#[test]
fn behind_the_barrier_a_collection_waits_for_the_ledger_and_takes_no_cutoff() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("absent", 0), ("in", 0)]));
    let ran = TicksRun::default();
    let behind_the_barrier = HowACollectionCompiles::ByTheLedger;
    // Behind the barrier only the ledger tells a member finished; the
    // members first tick free of it, so each is a member before the test.
    each_ticks_lately(&compile_point, &["absent", "in"], &ran);
    let before = compile_point.counted();

    let in_tick = hand_in(&compile_point, "in", 2, behind_the_barrier, &ran);
    wait_until_a_tick_of_the_worker_is_collected(&compile_point, "in", THE_FIRST_WORKER);
    // Long enough for a cutoff to pass, were one taken behind the barrier.
    std::thread::sleep(CUTOFF * 2);
    compile_point.compile_each_collection_the_rest_of_whose_members_finished_the_step(|_| false);
    assert!(!in_tick.is_finished(), "nothing compiles before the ledger");
    compile_point.compile_each_collection_the_rest_of_whose_members_finished_the_step(|node| {
        node == "absent"
    });

    assert_eq!(
        answered_within(in_tick, A_TURN_COMES_WITHIN).map(|answered| answered.tick),
        Some(2)
    );
    let counted = compile_point.counted();
    assert_eq!(
        counted.compiles_at_their_cutoff,
        before.compiles_at_their_cutoff
    );
    assert_eq!(
        counted.compiles_once_the_rest_finished_the_step
            - before.compiles_once_the_rest_finished_the_step,
        1
    );
}

/// A tick that panics panics on its own node's thread, and every other tick
/// of the compile, after it in node order, still submits and is answered.
///
/// Red without the turn let go of as the panic unwinds: the tick after it
/// waits for its turn for good.
#[test]
fn a_tick_that_panics_panics_on_its_own_nodes_thread_only() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("a_panicking", 0), ("b_sound", 0)]));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &["a_panicking", "b_sound"], &ran);

    let panicking = hand_in_running(
        &compile_point,
        "a_panicking",
        (1, 2),
        FREE_OF_THE_BARRIER,
        |_turn| panic!("the tick fails"),
    );
    std::thread::sleep(Duration::from_millis(20));
    let sound = hand_in(&compile_point, "b_sound", 2, FREE_OF_THE_BARRIER, &ran);

    assert_eq!(
        answered_within(sound, A_TURN_COMES_WITHIN).map(|answered| answered.tick),
        Some(2)
    );
    let panic = panicking
        .join()
        .expect_err("the panicking tick panics on its own thread");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"the tick fails"));
}

/// How many ticks are preparing at once, and whether every one of a compile
/// was at some point.
#[derive(Default)]
struct TicksPreparing {
    preparing: Mutex<usize>,
    one_more_preparing: parking_lot::Condvar,
}

impl TicksPreparing {
    /// Count this tick preparing, and wait, at most `within`, until `every`
    /// tick is: whether they all were.
    fn every_one_prepares_at_once(&self, every: usize, within: Duration) -> bool {
        let mut preparing = self.preparing.lock();
        *preparing += 1;
        self.one_more_preparing.notify_all();
        let until = Instant::now() + within;
        while *preparing < every {
            if self
                .one_more_preparing
                .wait_until(&mut preparing, until)
                .timed_out()
            {
                return false;
            }
        }
        true
    }
}

/// The members of one compile each prepare their tick on their own thread,
/// all at once, and are submitted together, in one submission in node
/// order, whichever finished preparing first.
///
/// Red with the ticks of a compile run one after another: no tick finds the
/// others preparing with it. Red with each tick submitting on its own once
/// it is prepared: three submissions, not one.
#[test]
fn members_of_one_compile_prepare_at_once_and_submit_together_in_node_order() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    let nodes = ["a_render", "b_grade", "c_mix"];
    compile_point.tell_the_nodes_on_the_beat(the_depths(&nodes.map(|node| (node, 0))));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &nodes, &ran);
    let preparing = Arc::new(TicksPreparing::default());
    let prepared_at_once = Arc::new(Mutex::new(Vec::new()));

    let handed_in: Vec<_> = nodes
        .iter()
        .zip([40, 20, 0])
        .map(|(node, preparing_for_ms)| {
            let preparing = Arc::clone(&preparing);
            let prepared_at_once = Arc::clone(&prepared_at_once);
            let the_tick = ran.submitting(node, 1, 2, move || {
                let at_once = preparing.every_one_prepares_at_once(nodes.len(), CUTOFF);
                prepared_at_once.lock().push(at_once);
                std::thread::sleep(Duration::from_millis(preparing_for_ms));
            });
            hand_in_running(&compile_point, node, (1, 2), FREE_OF_THE_BARRIER, the_tick)
        })
        .collect();
    for handed_in in handed_in {
        assert!(answered_within(handed_in, A_TURN_COMES_WITHIN).is_some());
    }

    assert_eq!(*prepared_at_once.lock(), [true; 3]);
    assert_eq!(ran.submissions_taken(), [nodes.map(str::to_owned).to_vec()]);
}

/// The one submission of a compile is logged as carrying the work of each
/// member in it, on its tick of the beat, whichever member's thread made it.
///
/// Red with the submitting thread naming its own node alone: the line names
/// one member.
#[test]
fn the_submission_of_a_compile_is_logged_naming_each_member_on_its_tick() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    let nodes = ["a_render", "b_grade"];
    compile_point.tell_the_nodes_on_the_beat(the_depths(&nodes.map(|node| (node, 0))));
    each_ticks_lately(&compile_point, &nodes, &TicksRun::default());

    let lines: Vec<String> = std::thread::scope(|scope| {
        let ticking = nodes.map(|node| {
            let compile_point = &compile_point;
            scope.spawn(move || {
                CapturedTracingEvents::debugs_captured_while(|| {
                    compile_point.run_in_its_compile(
                        node,
                        THE_FIRST_WORKER,
                        (1, 0, Some(2)),
                        || FREE_OF_THE_BARRIER,
                        || false,
                        |turn| {
                            turn.submitting_with_the_rest_of_its_compile(
                                node,
                                WhenATickIsAnswered::OnceSubmitted,
                                |handed_in: Vec<&'static str>| {
                                    note_a_queue_submission(1, "a tick", std::time::Duration::ZERO);
                                    handed_in
                                },
                            );
                            FrameProgramTickAnswered::of(
                                1,
                                1,
                                2,
                                FrameProgramTickOutcome::Submitted,
                            )
                        },
                    )
                })
                .1
            })
        });
        ticking
            .into_iter()
            .flat_map(|ticking| ticking.join().unwrap())
            .filter(|line| line.contains("a queue submission is made"))
            .collect()
    });

    let [line] = lines.as_slice() else {
        panic!("the compile is submitted once: {lines:?}");
    };
    assert!(
        line.contains(r#"carries=[["a_render",2],["b_grade",2]]"#),
        "{line}"
    );
}

/// A member whose tick is refused before it submits, or panics, lets go of
/// its turn: the rest of its compile still submit together, in node order.
///
/// Red without the turn let go of as a tick ends without submitting: the
/// rest wait for it for good.
#[test]
fn a_tick_refused_or_panicking_before_its_turn_holds_back_no_member_after_it() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    let nodes = ["a_render", "b_refused", "c_panicking", "d_mix"];
    compile_point.tell_the_nodes_on_the_beat(the_depths(&nodes.map(|node| (node, 0))));
    let ran = TicksRun::default();
    each_ticks_lately(&compile_point, &nodes, &ran);

    let free = FREE_OF_THE_BARRIER;
    let render = hand_in_running(
        &compile_point,
        "a_render",
        (1, 2),
        free,
        ran.submitting("a_render", 1, 2, || {
            std::thread::sleep(Duration::from_millis(30))
        }),
    );
    let refused = hand_in_running(&compile_point, "b_refused", (1, 2), free, |_turn| {
        FrameProgramTickAnswered::of(1, 1, 2, FrameProgramTickOutcome::Refused)
    });
    let panicking = hand_in_running(&compile_point, "c_panicking", (1, 2), free, |_turn| {
        panic!("the tick fails as it prepares")
    });
    let mix = hand_in_running(
        &compile_point,
        "d_mix",
        (1, 2),
        free,
        ran.submitting("d_mix", 1, 2, || {}),
    );

    for (submitted, tick) in [(render, "a_render"), (mix, "d_mix")] {
        assert_eq!(
            answered_within(submitted, A_TURN_COMES_WITHIN).map(|answered| answered.outcome()),
            Some(Some(FrameProgramTickOutcome::Submitted)),
            "{tick} submits"
        );
    }
    assert_eq!(
        answered_within(refused, A_TURN_COMES_WITHIN).map(|answered| answered.outcome()),
        Some(Some(FrameProgramTickOutcome::Refused))
    );
    assert!(
        panicking.join().is_err(),
        "the panic stays on its own thread"
    );
    assert_eq!(ran.taken(), ["a_render", "d_mix"]);
}

/// Fail-without-fix: ask each member in turn, and the second is answered as
/// the GPU stands by then.
#[test]
fn every_member_of_a_tick_is_answered_alike_whether_it_is_skipped() {
    let skipped = WhetherATickOfTheBeatRuns::IsSkipped {
        earlier_ticks_running: 2,
    };
    let tick = super::TickOfTheBeatAtOneDepth::numbered(0, 7);
    assert_eq!(
        tick.whether_it_runs(|| Err("the GPU was not read")),
        Err("the GPU was not read")
    );
    assert_eq!(tick.whether_it_runs(|| Ok::<_, &str>(skipped)), Ok(skipped));
    assert_eq!(
        tick.whether_it_runs(|| Ok::<_, &str>(WhetherATickOfTheBeatRuns::Runs)),
        Ok(skipped)
    );
}

/// Hand in a tick of the frame `frame_number` of `node`, run on the tick
/// `beat_tick` of the beat or on none, on a thread of its own, which answers
/// the number of the tick of the beat it was of, or none where its node's own
/// budget answers it.
fn the_tick_of_the_beat_a_frame_is_of(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    frame: (u64, u64, Option<i64>),
) -> JoinHandle<Option<u64>> {
    the_tick_of_the_beat_a_frame_of_the_worker_is_of(compile_point, node, THE_FIRST_WORKER, frame)
}

/// [`the_tick_of_the_beat_a_frame_is_of`], of the worker `worker_number`.
fn the_tick_of_the_beat_a_frame_of_the_worker_is_of(
    compile_point: &Arc<FrameProgramCompilePoint>,
    node: &str,
    worker_number: FrameProgramWorkerNumber,
    (program_id, frame_number, beat_tick): (u64, u64, Option<i64>),
) -> JoinHandle<Option<u64>> {
    let compile_point = Arc::clone(compile_point);
    let node = node.to_owned();
    std::thread::spawn(move || {
        let mut number = None;
        compile_point.run_in_its_compile(
            &node,
            worker_number,
            (program_id, frame_number, beat_tick),
            || FREE_OF_THE_BARRIER,
            || false,
            |turn| {
                number = turn.tick_of_the_beat().map(|tick| tick.number);
                FrameProgramTickAnswered::of(
                    program_id,
                    1,
                    frame_number,
                    FrameProgramTickOutcome::Submitted,
                )
            },
        );
        number
    })
}

/// A frame of three programs, each compiled in a collection of its own, is one
/// tick of the beat, and so counts once against the budget; the next frame is
/// the next tick.
///
/// Fail-without-fix: number a tick by its collection, and a node of three
/// programs has its third dropped in a frame its first two were drawn in.
#[test]
fn every_program_of_one_frame_is_of_one_tick_of_the_beat() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("three", 0)]));
    let tick_of = |program_id, frame_number| {
        answered_within(
            the_tick_of_the_beat_a_frame_is_of(
                &compile_point,
                "three",
                (program_id, frame_number, Some(frame_number as i64)),
            ),
            A_TURN_COMES_WITHIN,
        )
    };
    let first = [1, 2, 3].map(|program_id| tick_of(program_id, 1));
    assert!(first[0].is_some());
    assert_eq!(first, [first[0]; 3]);
    let next = [1, 2, 3].map(|program_id| tick_of(program_id, 2));
    assert_eq!(next, [next[0]; 3]);
    assert_ne!(first[0], next[0]);
}

/// A member late for its tick's cutoff, in a collection after it, is of that
/// tick, and the next tick the members run is another.
///
/// Fail-without-fix: number a tick by its collection, and one late member has
/// one tick of the beat take both places of the budget. Keep only the latest
/// tick, and one later still is of a tick no other member ran.
#[test]
fn a_member_late_for_its_collection_is_of_the_tick_it_was_late_for() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("prompt", 0), ("late", 0)]));
    let tick_of = |node, tick: u64| {
        the_tick_of_the_beat_a_frame_is_of(&compile_point, node, (1, tick, Some(tick as i64)))
    };
    let prompt = answered_within(tick_of("prompt", 1), A_TURN_COMES_WITHIN);
    let late = answered_within(tick_of("late", 1), A_TURN_COMES_WITHIN);
    assert!(prompt.is_some());
    assert_eq!(late, prompt);
    let [second, third] = [2, 3].map(|tick| {
        let ticking = tick_of("prompt", tick);
        answered_within(ticking, A_TURN_COMES_WITHIN)
    });
    let late = answered_within(tick_of("late", 2), A_TURN_COMES_WITHIN);
    assert_eq!(late, second);
    assert_ne!(second, prompt);
    assert_ne!(third, second);
}

/// A tick of the beat has one number at every depth, whichever is run first.
///
/// Fail-without-fix: number it at each depth, and a tick its deeper members
/// began reads as another one still running to its roots.
#[test]
fn a_tick_of_the_beat_is_numbered_alike_at_every_depth() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("root", 0), ("deeper", 1)]));
    let tick_of = |node, tick: u64| {
        answered_within(
            the_tick_of_the_beat_a_frame_is_of(&compile_point, node, (1, tick, Some(tick as i64))),
            A_TURN_COMES_WITHIN,
        )
    };
    let first = tick_of("root", 1);
    assert!(first.is_some());
    assert_eq!(tick_of("deeper", 1), first);
    let second = tick_of("deeper", 2);
    assert_ne!(second, first);
    assert_eq!(tick_of("root", 2), second);
}

/// A member first into a tick of the beat, having missed the one before, begins
/// that tick: what was decided for the one it missed is not taken for it.
///
/// Fail-without-fix: tell a tick by who ran it, and the member is answered with
/// the tick it missed.
#[test]
fn a_member_first_into_a_tick_after_missing_one_is_of_a_new_tick() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("missing", 0), ("steady", 0)]));
    let tick_of = |node, frame_number, beat_tick| {
        answered_within(
            the_tick_of_the_beat_a_frame_is_of(
                &compile_point,
                node,
                (1, frame_number, Some(beat_tick)),
            ),
            A_TURN_COMES_WITHIN,
        )
    };
    assert_eq!(tick_of("missing", 1, 1), tick_of("steady", 1, 1));
    let missed = tick_of("steady", 2, 2);
    let first_into_the_next = tick_of("missing", 2, 3);
    assert!(first_into_the_next.is_some());
    assert_ne!(first_into_the_next, missed);
    assert_eq!(tick_of("steady", 3, 3), first_into_the_next);
}

/// A node's second run on one tick of the beat, and a run on none, are of no
/// tick the others share: its own budget answers them.
///
/// Fail-without-fix: take the second run for the first, and it is run on the
/// room its first took.
#[test]
fn a_second_run_on_one_tick_and_a_run_on_none_answer_to_the_node_s_own_budget() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("following", 0)]));
    let tick_of = |program_id, frame_number, beat_tick| {
        answered_within(
            the_tick_of_the_beat_a_frame_is_of(
                &compile_point,
                "following",
                (program_id, frame_number, beat_tick),
            ),
            A_TURN_COMES_WITHIN,
        )
    };
    let first = tick_of(1, 1, Some(4));
    assert!(first.is_some());
    assert_eq!(tick_of(1, 2, Some(4)), None, "its second run on the tick");
    assert_eq!(
        tick_of(2, 1, Some(4)),
        first,
        "its first run's second program"
    );
    assert_eq!(tick_of(1, 3, None), None, "a run on no tick");
}

/// A node started again within a tick of the beat counts its frames anew, and
/// the first of them is of that tick.
///
/// Fail-without-fix: keep the frame its last worker ran the tick as, and the
/// new worker's is taken for a second run on it.
#[test]
fn the_first_frame_of_a_node_started_again_is_of_the_tick_its_last_worker_ran() {
    let compile_point = Arc::new(FrameProgramCompilePoint::default());
    compile_point.tell_the_nodes_on_the_beat(the_depths(&[("restarting", 0)]));
    let tick_of = |worker_number, frame_number| {
        answered_within(
            the_tick_of_the_beat_a_frame_of_the_worker_is_of(
                &compile_point,
                "restarting",
                worker_number,
                (1, frame_number, Some(9)),
            ),
            A_TURN_COMES_WITHIN,
        )
    };
    let [last_worker, started_again] = [0, 1].map(FrameProgramWorkerNumber::numbered);
    let ran_last = tick_of(last_worker, 5);
    assert!(ran_last.is_some());
    compile_point.a_member_leaves("restarting", last_worker);
    assert_eq!(tick_of(started_again, 1), ran_last);
}
