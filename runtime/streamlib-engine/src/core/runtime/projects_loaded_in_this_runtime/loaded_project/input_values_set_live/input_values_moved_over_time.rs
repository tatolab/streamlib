// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Input values moved live to new ones over a stretch of the project's pace time: each number,
//! color, vector, rectangle and transform a little further each tick or step, every other value
//! set at once. Each move is a live set, and a value anyone else sets on an input meanwhile ends
//! that input's move.

use std::time::Duration;

use parking_lot::Mutex;
use serde_json::Value;
use uuid::Uuid;

use super::super::LoadedProjectInThisRuntime;
use super::super::tasks_ended_when_let_go::{EndedWhenLetGo, asked_off_the_async_threads};
use super::{
    is_held_on_the_graph, refuse_a_set_its_input_does_not_take,
    set_the_input_values_live_and_hand_each_node_its_own,
    the_live_value_each_input_holds_after_the_sets, the_sets_under_the_current_input_names,
};
use crate::core::context::{ProjectBeatDrivenByItsSource, ProjectClock, RuntimeContext};
use crate::core::descriptors::PinType;
use crate::core::graph::Graph;
use crate::core::graph::input_values::{
    InputValueNotSetLive, InputValueToSetLive, LiveInputValueSetRefusal,
    the_value_an_unlinked_input_is_handed, the_value_part_way_to_another,
};
use crate::core::media_clock::MediaClock;

/// How long the step coordinator waits for a change of an input value under way before it looks
/// for a stop again.
const ANOTHER_CHANGE_RECHECK: Duration = Duration::from_millis(5);

/// The input values of one loaded project moving to new ones, and the task moving them while its
/// clock runs free of the step barrier.
#[derive(Default)]
pub(in crate::core::runtime::projects_loaded_in_this_runtime::loaded_project) struct InputValuesMovingToNewOnes
{
    moving: Mutex<Vec<InputValueMovingToANewOne>>,
    moving_them_each_tick: Mutex<Option<EndedWhenLetGo>>,
}

impl InputValuesMovingToNewOnes {
    /// Leave every value where its move has brought it, and end the task moving them.
    pub(in crate::core::runtime::projects_loaded_in_this_runtime::loaded_project) fn end_every_move(
        &self,
    ) {
        *self.moving_them_each_tick.lock() = None;
        self.moving.lock().clear();
    }
}

/// One input's value moving from one value of its pin type to another.
struct InputValueMovingToANewOne {
    node: Uuid,
    input: String,
    member: Option<String>,
    pin_type: PinType,
    from: Value,
    to: Value,
    began_at_pace_ns: i64,
    arrives_after_ns: i64,
    /// The live value its last move left on the input or the member, which any other set replaces.
    live_value_it_left: Option<Value>,
}

impl InputValueMovingToANewOne {
    /// The value it is at, `pace_ns` being the pace time, and whether that is its new one.
    fn at(&self, pace_ns: i64) -> (Value, bool) {
        let share = pace_ns.saturating_sub(self.began_at_pace_ns).max(0) as f64
            / self.arrives_after_ns as f64;
        if share >= 1.0 {
            return (self.to.clone(), true);
        }
        let eased = share * share * (3.0 - 2.0 * share);
        match the_value_part_way_to_another(&self.pin_type, &self.from, &self.to, eased) {
            Some(value) => (value, false),
            None => (self.to.clone(), true),
        }
    }

    fn is_on(&self, set: &InputValueToSetLive) -> bool {
        self.node == set.node
            && self.input == set.input
            && (self.member.is_none() || set.member.is_none() || self.member == set.member)
    }

    fn live_value_held(&self, graph: &Graph) -> Option<Value> {
        the_live_value_held(graph, self.node, &self.input, self.member.as_deref())
    }
}

/// The value set live in `graph` on input `input` of `node`, or on its member `member`.
fn the_live_value_held(
    graph: &Graph,
    node: Uuid,
    input: &str,
    member: Option<&str>,
) -> Option<Value> {
    streamlib_project_repository::the_value_held_on_the_input_or_its_member(
        graph.live_input_values().value_of(node, input).as_ref(),
        member,
    )
    .cloned()
}

/// The values a move sets at once and those it moves over time, each set under its input's
/// current name, and those it leaves out.
#[derive(Default)]
struct ValuesSortedByHowTheyMove {
    set_at_once: Vec<InputValueToSetLive>,
    moving: Vec<InputValueMovingToANewOne>,
    left_out: Vec<InputValueNotSetLive>,
}

/// `sets` sorted by how each moves from the value `graph` reads now when they arrive
/// `arrives_after_ns` after the pace time `pace_now_ns`.
fn sorted_by_how_they_move(
    graph: &Graph,
    sets: &[InputValueToSetLive],
    pace_now_ns: i64,
    arrives_after_ns: i64,
) -> ValuesSortedByHowTheyMove {
    let sets = the_sets_under_the_current_input_names(graph, sets);
    let live_after_the_sets = the_live_value_each_input_holds_after_the_sets(graph, &sets);
    let mut sorted = ValuesSortedByHowTheyMove::default();
    for (set_index, set) in sets.iter().enumerate() {
        let mut leave_out = |runtime_words: String| {
            sorted.left_out.push(InputValueNotSetLive {
                set_index,
                runtime_words,
            });
        };
        let Some(set_on) = graph.node_by_uuid(set.node) else {
            leave_out(format!("the project runs no node {}", set.node));
            continue;
        };
        if is_held_on_the_graph(set_on, &set.input) {
            leave_out(format!(
                "input `{}` of `{}` is not one a live value is set on",
                set.input,
                graph.the_own_name_of(set_on)
            ));
            continue;
        }
        let live_after_the_set = live_after_the_sets
            .get(&(set.node, set.input.as_str()))
            .cloned()
            .flatten();
        if let Err(refusal) =
            refuse_a_set_its_input_does_not_take(graph, set_on, set, live_after_the_set.as_ref())
        {
            leave_out(refusal.words);
            continue;
        }
        let moving = (arrives_after_ns > 0)
            .then(|| {
                let port = set_on.input_port(&set.input)?;
                let port = port.typed_by_its_setting_in(&set_on.ports.inputs, &set_on.input_values);
                let whole_type = &port.pin.as_ref()?.pin_type;
                let pin_type = match (&set.member, whole_type) {
                    (None, whole_type) => whole_type.clone(),
                    (Some(member), PinType::Bundle { members, .. }) => members
                        .iter()
                        .find(|declared| declared.name == *member)?
                        .member_type
                        .clone(),
                    _ => return None,
                };
                let whole_value_now = the_value_an_unlinked_input_is_handed(graph, set_on, &port)?;
                let from = streamlib_project_repository::the_value_held_on_the_input_or_its_member(
                    Some(&whole_value_now),
                    set.member.as_deref(),
                )?
                .clone();
                let to = set.value.clone()?;
                the_value_part_way_to_another(&pin_type, &from, &to, 0.0)?;
                Some(InputValueMovingToANewOne {
                    node: set.node,
                    input: set.input.clone(),
                    member: set.member.clone(),
                    pin_type,
                    from,
                    to,
                    began_at_pace_ns: pace_now_ns,
                    arrives_after_ns,
                    live_value_it_left: the_live_value_held(
                        graph,
                        set.node,
                        &set.input,
                        set.member.as_deref(),
                    ),
                })
            })
            .flatten();
        match moving {
            Some(moving) => sorted.moving.push(moving),
            None => sorted.set_at_once.push(set.clone()),
        }
    }
    sorted
}

impl LoadedProjectInThisRuntime {
    /// Move the live value of each input of `sets` to its new one over `over` of the project's
    /// pace time, a value with nothing between it and its new one set at once, as every one is
    /// for no time and while the project does not run. A value its input does not take, or that
    /// no live value is held of, is left out and answered, the others still made. A later move of
    /// an input replaces its earlier one, leaving every other under way.
    pub(crate) fn move_input_values_live(
        &self,
        sets: &[InputValueToSetLive],
        over: Duration,
    ) -> std::result::Result<Vec<InputValueNotSetLive>, LiveInputValueSetRefusal> {
        self.with_no_other_input_value_change(|| {
            let runtime_context = self.runtime_context.lock().clone();
            let (pace_now_ns, arrives_after_ns) =
                runtime_context.as_ref().map_or((0, 0), |runtime_context| {
                    (
                        runtime_context.project_clock.pace_now_ns(),
                        i64::try_from(over.as_nanos()).unwrap_or(i64::MAX),
                    )
                });
            let sorted = sorted_by_how_they_move(
                &self.compiler.graph_lock().read(),
                sets,
                pace_now_ns,
                arrives_after_ns,
            );
            self.set_live_and_announce(&sorted.set_at_once)?;
            let mut moving = self.input_values_moving.moving.lock();
            moving.retain(|earlier| {
                !sorted.set_at_once.iter().any(|set| earlier.is_on(set))
                    && !sorted.moving.iter().any(|later| {
                        later.node == earlier.node
                            && later.input == earlier.input
                            && (later.member.is_none()
                                || earlier.member.is_none()
                                || later.member == earlier.member)
                    })
            });
            moving.extend(sorted.moving);
            let any_moves = !moving.is_empty();
            drop(moving);
            if let Some(runtime_context) = runtime_context.filter(|_| any_moves) {
                self.move_them_each_tick(&runtime_context);
            }
            Ok(sorted.left_out)
        })
    }

    /// Set each of `sets` live apart from the graph and announce it, with no other input value
    /// changing.
    fn set_live_and_announce(
        &self,
        sets: &[InputValueToSetLive],
    ) -> std::result::Result<(), LiveInputValueSetRefusal> {
        if sets.is_empty() {
            return Ok(());
        }
        let held_live = set_the_input_values_live_and_hand_each_node_its_own(
            self.compiler.graph_lock(),
            sets,
            self.why_a_node_of_this_project_that_has_not_failed_does_not_run(),
        )?;
        for change in held_live
            .into_iter()
            .flat_map(|held_live| held_live.changes_announced)
        {
            self.publish_on_this_projects_topic(change);
        }
        Ok(())
    }

    /// Move each value under way on at each tick of the project's beat while its clock runs free
    /// of the step barrier, until each has arrived; behind the barrier the step coordinator moves
    /// them.
    fn move_them_each_tick(&self, runtime_context: &RuntimeContext) {
        let this_project = std::sync::Weak::clone(&self.this_project);
        let project_clock = std::sync::Arc::clone(&runtime_context.project_clock);
        let moving_them = EndedWhenLetGo::started_on(runtime_context, async move {
            loop {
                tokio::time::sleep(until_the_next_tick(&project_clock)).await;
                let clock = std::sync::Arc::clone(&project_clock);
                let moved = asked_off_the_async_threads(&this_project, move |project| {
                    project.with_no_other_input_value_change(|| {
                        if clock.runs_behind_the_step_barrier() {
                            return !project.input_values_moving.moving.lock().is_empty();
                        }
                        project.move_each_value_to_where_it_is_at(clock.pace_now_ns())
                    })
                });
                match moved.await {
                    Ok(Some(true)) => {}
                    Ok(Some(false) | None) => return,
                    Err(failure) => {
                        tracing::warn!("the input values under way were not moved: {failure}");
                    }
                }
            }
        });
        *self.input_values_moving.moving_them_each_tick.lock() = Some(moving_them);
    }

    /// Move each value under way to where it is once the next step of `project_clock` opens, so a
    /// step always reads the values of its own time. Gives up the step's move where
    /// `a_stop_was_requested`, since the stop may hold every input value still while it waits for
    /// the coordinator.
    pub(in crate::core::runtime::projects_loaded_in_this_runtime) fn move_input_values_before_the_next_step(
        &self,
        project_clock: &ProjectClock,
        a_stop_was_requested: impl Fn() -> bool,
    ) {
        while !self.input_values_moving.moving.lock().is_empty() {
            let Some(_one_change_at_a_time) = self
                .one_input_value_change_at_a_time
                .try_lock_for(ANOTHER_CHANGE_RECHECK)
            else {
                if a_stop_was_requested() {
                    return;
                }
                continue;
            };
            self.move_each_value_to_where_it_is_at(project_clock.pace_time_ns_of_the_next_step());
            return;
        }
    }

    /// Move each value under way to where it is at the pace time `pace_ns`, with no other input
    /// value changing; whether any is still under way. A value another set replaced, and one
    /// whose input takes no live value any more, is under way no longer.
    fn move_each_value_to_where_it_is_at(&self, pace_ns: i64) -> bool {
        let mut moving = self.input_values_moving.moving.lock();
        let graph_lock = self.compiler.graph_lock();
        {
            let graph = graph_lock.read();
            moving.retain(|moving| {
                graph
                    .node_by_uuid(moving.node)
                    .is_some_and(|node| !is_held_on_the_graph(node, &moving.input))
                    && moving.live_value_held(&graph) == moving.live_value_it_left
            });
        }
        let (sets, has_arrived): (Vec<InputValueToSetLive>, Vec<bool>) = moving
            .iter()
            .map(|moving| {
                let (value, has_arrived) = moving.at(pace_ns);
                let set = InputValueToSetLive {
                    node: moving.node,
                    input: moving.input.clone(),
                    member: moving.member.clone(),
                    value: Some(value),
                };
                (set, has_arrived)
            })
            .unzip();
        if let Err(refusal) = self.set_live_and_announce(&sets) {
            tracing::warn!("the input values under way stop where they are: {refusal:?}");
            moving.clear();
            return false;
        }
        let graph = graph_lock.read();
        for moving in moving.iter_mut() {
            moving.live_value_it_left = moving.live_value_held(&graph);
        }
        let mut has_arrived = has_arrived.into_iter();
        moving.retain(|_| !has_arrived.next().unwrap_or(true));
        !moving.is_empty()
    }
}

/// How long until the next tick of the beat of `project_clock`.
fn until_the_next_tick(project_clock: &ProjectClock) -> Duration {
    let beat = ProjectBeatDrivenByItsSource::read_off_the_board(&project_clock.published());
    let machine_now_ns = MediaClock::now().as_nanos() as i64;
    let next_tick = beat
        .current_tick_index(project_clock.pace_time_ns_at(machine_now_ns))
        .saturating_add(1);
    let machine_ns_of_the_tick =
        project_clock.machine_time_ns_reaching(beat.pace_ns_of_tick(next_tick), machine_now_ns);
    Duration::from_nanos(
        u64::try_from(machine_ns_of_the_tick.saturating_sub(machine_now_ns)).unwrap_or(0),
    )
    .clamp(Duration::from_millis(1), Duration::from_millis(100))
}
