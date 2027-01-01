// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bindings of every open project, each moving its input or its action as its control moves and showing the
//! input's value back on a motor fader or a lit pad.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak, mpsc};

use parking_lot::Mutex;
use serde_json::Value;
use streamlib::sdk::error::Result as StreamlibResult;
use streamlib::sdk::graph::input_values::{
    InputValueToSetLive, InputValuesSetLive, LiveInputValueSetRefusal,
};
use streamlib::sdk::pubsub::{
    Event, EventListener, LoadedProjectIdentity, PUBSUB, RuntimeEvent, topics,
};
use streamlib::sdk::runtime::{OperationsOnTheProjectsLoadedInThisRuntime, ProjectLocation};
use streamlib_external_control_devices::{
    ExternalControlMove, MidiMessageBytes, the_midi_message_showing,
};
use streamlib_project_repository::{ProjectRepositoriesOpenInThisRuntime, TatolabProjectFile};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget,
    GraphOnTheWire,
};
use uuid::Uuid;

use super::action_a_control_moves::ACTION_INPUT;
use super::input_a_control_moves::the_value_in;
use super::what_a_binding_moves::WhatABindingMoves;
use super::what_a_control_did::{WhoHoldsEachTarget, WhoPressesAControl, is_the_control_moved};
use super::{ExternalControlsOfThisRuntime, MidiDevicesWantedHeard};

/// What the bindings hear of, in the order it happened.
pub(super) enum HeardByTheBindings {
    /// A control was moved, in the one project named or in every open one.
    Moved {
        moved: ExternalControlMove,
        in_project: Option<Uuid>,
    },
    /// A project was opened, closed or loaded again.
    TheOpenProjectsChanged,
    /// What the project saves changed.
    TheProjectFileChanged(Uuid),
    /// What any open project saves may have changed.
    EveryProjectFileMayHaveChanged,
    /// The graph of the project, by project id, changed.
    TheGraphChanged(String),
    /// Changes of the project, by project id, went unheard.
    ChangesWereLost(String),
    /// An input of the project `project_id` reads another value.
    AnInputReads {
        project_id: String,
        node: Uuid,
        input: String,
        member: Option<String>,
        value: Option<Value>,
    },
    /// A MIDI device was plugged in or unplugged.
    TheMidiDevicesChanged,
    TheRuntimeStops,
}

/// One binding of an open project.
struct BindingAtWork {
    saved: ExternalControlBinding,
    moves: Result<WhatABindingMoves, String>,
    pressed_by: WhoPressesAControl,
    /// What the device was last told to show, or last said itself.
    shown: Option<MidiMessageBytes>,
    /// How many of its own sets the project has not announced back yet, whose values are older than
    /// the one it holds.
    own_sets_unheard: usize,
    /// Why the input did not take the last value.
    refused_because: Option<String>,
}

impl BindingAtWork {
    fn of(saved: ExternalControlBinding) -> Self {
        Self {
            saved,
            moves: Err("the project's graph is not read yet".to_owned()),
            pressed_by: WhoPressesAControl::default(),
            shown: None,
            own_sets_unheard: 0,
            refused_because: None,
        }
    }

    fn find_what_it_moves(&mut self, graph: &Result<GraphOnTheWire, String>) {
        self.refused_because = None;
        self.moves = match graph {
            Ok(graph) => WhatABindingMoves::find(&graph.nodes, &self.saved),
            Err(why) => Err(why.clone()),
        };
    }

    /// Each value to set live, in order, now that its control `moved`, `held` holding who
    /// holds each target of its project.
    fn take_a_move(
        &mut self,
        moved: &ExternalControlMove,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<InputValueToSetLive> {
        let behavior = self.saved.behavior;
        let said = the_midi_message_showing(&moved.control, moved.position);
        if behavior == ExternalControlBehavior::Follow && said.is_some() && said == self.shown {
            // A motor fader saying it reached where it was sent.
            return Vec::new();
        }
        let did = self.pressed_by.what_it_did(&self.saved, moved, held);
        let Ok(moves) = &mut self.moves else {
            return Vec::new();
        };
        let sets = moves.the_sets_after(behavior, did);
        if behavior == ExternalControlBehavior::Follow {
            // Its motor stays where the hand put it, whatever step the value took.
            self.shown = the_midi_message_showing(&moved.control, moves.position_shown());
        } else if did.press.is_some() {
            // A pad lights and darkens by itself as it is pressed and let go.
            self.shown = None;
        }
        sets
    }

    /// Take in `value`, which the project announced the input reads.
    fn take_a_value_read(&mut self, value: Option<Value>) {
        self.own_sets_unheard = self.own_sets_unheard.saturating_sub(1);
        if self.own_sets_unheard == 0
            && let Ok(moves) = &mut self.moves
            && let Some(value) = value
        {
            moves.take_a_value_read(value);
        }
    }

    /// The message that shows the input's value on its control, when it shows another now.
    fn the_message_to_show(&mut self) -> Option<(String, MidiMessageBytes)> {
        let ExternalControl::Midi {
            device: Some(device),
            ..
        } = &self.saved.control
        else {
            return None;
        };
        if self.saved.behavior == ExternalControlBehavior::Fire {
            return None;
        }
        let position = self.moves.as_ref().ok()?.position_shown();
        let message = the_midi_message_showing(&self.saved.control, position)?;
        (self.shown.replace(message) != Some(message)).then(|| (device.clone(), message))
    }
}

/// An open project that has bindings.
struct OpenProjectWithBindings {
    loaded: LoadedProjectIdentity,
    location: ProjectLocation,
    bindings: Vec<BindingAtWork>,
    held: WhoHoldsEachTarget,
    _listener_kept_subscribed: Option<Arc<Mutex<dyn EventListener>>>,
}

/// The values to set live on one project, each with the bindings that set it.
#[derive(Default)]
struct ValuesToSetLive {
    sets: Vec<(InputValueToSetLive, usize, WhetherALaterValueReplacesIt)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WhetherALaterValueReplacesIt {
    /// A knob's, of which only the last matters.
    Yes,
    /// A press's, which the node is handed whatever follows.
    No,
}

/// The bindings of every open project, by project id.
#[derive(Default)]
pub(super) struct BindingsOfTheOpenProjects {
    projects: BTreeMap<String, OpenProjectWithBindings>,
}

/// Whether a project joins anything to an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WhetherAnEventIsListenedFor {
    Yes,
    No,
    TheProjectIsNotOpen,
}

impl BindingsOfTheOpenProjects {
    /// Whether the project `project` joins the event `name` to anything.
    pub(super) fn whether_an_event_is_listened_for(
        &self,
        project: Uuid,
        name: &str,
    ) -> WhetherAnEventIsListenedFor {
        let mut open = self
            .projects
            .values()
            .filter(|open| open.location.project == project)
            .peekable();
        if open.peek().is_none() {
            return WhetherAnEventIsListenedFor::TheProjectIsNotOpen;
        }
        let joined = open.flat_map(|open| &open.bindings).any(|at_work| {
            matches!(&at_work.saved.control, ExternalControl::Event { name: heard } if heard == name)
        });
        if joined {
            WhetherAnEventIsListenedFor::Yes
        } else {
            WhetherAnEventIsListenedFor::No
        }
    }

    /// Why the input of the binding `binding` of the project `project` does not follow its
    /// control; `None` while it does.
    pub(super) fn why_the_input_does_not_follow(
        &self,
        project: Uuid,
        binding: Uuid,
    ) -> Option<String> {
        let at_work = self
            .projects
            .values()
            .filter(|open| open.location.project == project)
            .flat_map(|open| &open.bindings)
            .find(|at_work| at_work.saved.binding == binding);
        match at_work {
            None => Some("the project is not open, or the binding was saved only now".to_owned()),
            Some(at_work) => at_work
                .moves
                .as_ref()
                .err()
                .or(at_work.refused_because.as_ref())
                .cloned(),
        }
    }
}

/// What applies every move to the open projects, on a thread of its own, so a knob turned fast
/// leaves only its last value waiting.
pub(super) struct WhatMovesTheBoundInputs {
    pub(super) heard: mpsc::Receiver<HeardByTheBindings>,
    pub(super) tells: mpsc::Sender<HeardByTheBindings>,
    pub(super) external_controls: Weak<ExternalControlsOfThisRuntime>,
    pub(super) bindings: Arc<Mutex<BindingsOfTheOpenProjects>>,
    pub(super) operations_on_the_loaded_projects:
        Weak<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    pub(super) project_repositories: Weak<ProjectRepositoriesOpenInThisRuntime>,
    pub(super) async_runtime: tokio::runtime::Handle,
}

impl WhatMovesTheBoundInputs {
    /// Apply everything heard until the runtime stops.
    pub(super) fn run(self) {
        let mut midi_wanted = None;
        while let Ok(first) = self.heard.recv() {
            let mut values_to_set = BTreeMap::new();
            let mut heard_now = Some(first);
            while let Some(heard) = heard_now {
                if matches!(heard, HeardByTheBindings::TheRuntimeStops) {
                    return;
                }
                if self.take(heard, &mut values_to_set).is_none() {
                    return;
                }
                heard_now = self.heard.try_recv().ok();
            }
            if self.set_every_value_waiting(&mut values_to_set).is_none() {
                return;
            }
            let Some(external_controls) = self.external_controls.upgrade() else {
                return;
            };
            self.want_midi_heard_while_a_binding_does(&external_controls, &mut midi_wanted);
            self.show_each_value_on_its_control(&external_controls);
        }
    }

    /// Take in `heard`; `None` once the runtime is gone.
    fn take(
        &self,
        heard: HeardByTheBindings,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        match heard {
            HeardByTheBindings::Moved { moved, in_project } => {
                self.move_what_the_control_is_bound_to(&moved, in_project, values_to_set)?;
            }
            HeardByTheBindings::AnInputReads {
                project_id,
                node,
                input,
                member,
                value,
            } => {
                let mut moves_an_action = false;
                for at_work in self
                    .bindings
                    .lock()
                    .projects
                    .get_mut(&project_id)
                    .into_iter()
                    .flat_map(|open| &mut open.bindings)
                {
                    moves_an_action |=
                        matches!(at_work.saved.target, ExternalControlTarget::Action { .. });
                    if at_work.moves.as_ref().is_ok_and(|moves| {
                        moves.holds_its_value_in(node, &input, member.as_deref())
                    }) {
                        at_work.take_a_value_read(value.clone());
                    }
                }
                if moves_an_action && input == ACTION_INPUT {
                    // A node may carry another action now.
                    self.find_what_each_binding_moves(&project_id)?;
                }
            }
            HeardByTheBindings::TheOpenProjectsChanged => self.read_the_open_projects()?,
            HeardByTheBindings::TheProjectFileChanged(project) => {
                self.read_the_bindings_again(Some(project))?;
            }
            HeardByTheBindings::EveryProjectFileMayHaveChanged => {
                self.read_the_bindings_again(None)?;
            }
            HeardByTheBindings::TheGraphChanged(project_id) => {
                self.find_what_each_binding_moves(&project_id)?;
            }
            HeardByTheBindings::ChangesWereLost(project_id) => {
                if let Some(open) = self.bindings.lock().projects.get_mut(&project_id) {
                    for at_work in &mut open.bindings {
                        at_work.own_sets_unheard = 0;
                    }
                }
                self.find_what_each_binding_moves(&project_id)?;
            }
            HeardByTheBindings::TheMidiDevicesChanged => {
                for at_work in self
                    .bindings
                    .lock()
                    .projects
                    .values_mut()
                    .flat_map(|open| &mut open.bindings)
                {
                    at_work.shown = None;
                }
            }
            HeardByTheBindings::TheRuntimeStops => return None,
        }
        Some(())
    }

    fn move_what_the_control_is_bound_to(
        &self,
        moved: &ExternalControlMove,
        in_project: Option<Uuid>,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        let mut presses = Vec::new();
        {
            let mut bindings = self.bindings.lock();
            for (project_id, open) in &mut bindings.projects {
                if in_project.is_some_and(|project| project != open.location.project) {
                    continue;
                }
                for (place, at_work) in open.bindings.iter_mut().enumerate() {
                    if !is_the_control_moved(&at_work.saved.control, moved) {
                        continue;
                    }
                    let sets = at_work.take_a_move(moved, &mut open.held);
                    let replaced = match at_work.saved.behavior {
                        ExternalControlBehavior::Follow => WhetherALaterValueReplacesIt::Yes,
                        _ => WhetherALaterValueReplacesIt::No,
                    };
                    presses.extend(
                        sets.into_iter()
                            .map(|set| (project_id.clone(), set, place, replaced)),
                    );
                }
            }
        }
        for (project_id, set, place, replaced) in presses {
            let waiting = values_to_set.entry(project_id.clone()).or_default();
            let on_the_same_input = waiting.sets.iter().position(|(before, ..)| {
                let both_fire = before.value.is_none() && set.value.is_none();
                // One transaction's fires are made at one time, and a press after a release is
                // another.
                before.node == set.node
                    && (both_fire || (before.input == set.input && before.member == set.member))
            });
            if let Some(before) = on_the_same_input {
                let both_replaced = replaced == WhetherALaterValueReplacesIt::Yes
                    && waiting.sets[before].2 == WhetherALaterValueReplacesIt::Yes;
                if both_replaced {
                    waiting.sets[before] = (set, place, replaced);
                    continue;
                }
                self.set_the_values_waiting(&project_id, waiting)?;
            }
            waiting.sets.push((set, place, replaced));
        }
        Some(())
    }

    fn set_every_value_waiting(
        &self,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        for (project_id, waiting) in values_to_set {
            self.set_the_values_waiting(project_id, waiting)?;
        }
        Some(())
    }

    fn set_the_values_waiting(
        &self,
        project_id: &str,
        waiting: &mut ValuesToSetLive,
    ) -> Option<()> {
        let operations = self.operations_on_the_loaded_projects.upgrade()?;
        let Ok(project) = operations.runtime_operations_of_the_project_a_call_names(project_id)
        else {
            waiting.sets.clear();
            return Some(());
        };
        let (sets, places): (Vec<_>, Vec<_>) = std::mem::take(&mut waiting.sets)
            .into_iter()
            .map(|(set, place, _)| (set, place))
            .unzip();
        if sets.is_empty() {
            return Some(());
        }
        let refused_of = |sets: &[InputValueToSetLive]| {
            why_the_values_were_not_set(project.set_input_values_live(sets))
        };
        let refused: Vec<Option<String>> = match refused_of(&sets) {
            None => vec![None; sets.len()],
            Some(why) if sets.len() == 1 => vec![Some(why)],
            // One refused set leaves every other unset.
            Some(_) => sets.chunks(1).map(refused_of).collect(),
        };
        let mut bindings = self.bindings.lock();
        let Some(open) = bindings.projects.get_mut(project_id) else {
            return Some(());
        };
        for place in &places {
            if let Some(at_work) = open.bindings.get_mut(*place) {
                at_work.refused_because = None;
            }
        }
        for ((set, place), refused_because) in sets.iter().zip(places).zip(refused) {
            let Some(at_work) = open.bindings.get_mut(place) else {
                continue;
            };
            let is_announced_back = refused_because.is_none()
                && at_work.moves.as_ref().is_ok_and(|moves| {
                    moves.holds_its_value_in(set.node, &set.input, set.member.as_deref())
                });
            at_work.own_sets_unheard += usize::from(is_announced_back);
            // One binding of an action makes many sets, and any refused is told.
            at_work.refused_because = at_work.refused_because.take().or(refused_because);
        }
        Some(())
    }

    /// Follow each project open now that has bindings.
    fn read_the_open_projects(&self) -> Option<()> {
        let operations = self.operations_on_the_loaded_projects.upgrade()?;
        let mut loaded_now = BTreeSet::new();
        for listing in operations.list_open_projects() {
            let (Some(location), Ok(loaded)) = (
                listing.project_location,
                operations.loaded_project_identity_of_the_project_a_call_names(&listing.project_id),
            ) else {
                continue;
            };
            loaded_now.insert(listing.project_id.clone());
            let is_followed = self
                .bindings
                .lock()
                .projects
                .get(&listing.project_id)
                .is_some_and(|open| open.loaded == loaded);
            if !is_followed {
                self.bindings.lock().projects.insert(
                    listing.project_id.clone(),
                    OpenProjectWithBindings {
                        loaded,
                        location,
                        bindings: Vec::new(),
                        held: WhoHoldsEachTarget::default(),
                        _listener_kept_subscribed: None,
                    },
                );
                self.read_the_bindings_of(&listing.project_id)?;
            }
        }
        self.bindings
            .lock()
            .projects
            .retain(|project_id, _| loaded_now.contains(project_id));
        Some(())
    }

    /// Read again the bindings of the project `project`, or of every open one.
    fn read_the_bindings_again(&self, project: Option<Uuid>) -> Option<()> {
        let open: Vec<String> = self
            .bindings
            .lock()
            .projects
            .iter()
            .filter(|(_, open)| project.is_none_or(|project| open.location.project == project))
            .map(|(project_id, _)| project_id.clone())
            .collect();
        for project_id in open {
            self.read_the_bindings_of(&project_id)?;
        }
        Some(())
    }

    fn read_the_bindings_of(&self, project_id: &str) -> Option<()> {
        let Some(location) = self
            .bindings
            .lock()
            .projects
            .get(project_id)
            .map(|open| open.location.clone())
        else {
            return Some(());
        };
        let saved = self.the_bindings_saved_in(&location)?;
        {
            let mut bindings = self.bindings.lock();
            let Some(open) = bindings.projects.get_mut(project_id) else {
                return Some(());
            };
            let is_as_it_was = open
                .bindings
                .iter()
                .map(|at_work| &at_work.saved)
                .eq(saved.iter());
            if is_as_it_was {
                return Some(());
            }
            let mut before: BTreeMap<Uuid, BindingAtWork> = std::mem::take(&mut open.bindings)
                .into_iter()
                .map(|at_work| (at_work.saved.binding, at_work))
                .collect();
            open.bindings = saved
                .into_iter()
                .map(|saved| {
                    before
                        .remove(&saved.binding)
                        .filter(|at_work| at_work.saved == saved)
                        .unwrap_or_else(|| BindingAtWork::of(saved))
                })
                .collect();
            let bindings = &open.bindings;
            open.held.keep_the_holds_of(|held| {
                bindings.iter().any(|at_work| at_work.saved.binding == held)
            });
            if open.bindings.is_empty() {
                open._listener_kept_subscribed = None;
            } else if open._listener_kept_subscribed.is_none() {
                open._listener_kept_subscribed =
                    self.the_listener_of(&open.loaded).inspect_err(|failure| {
                        tracing::warn!(project_id, "the project's changes are not heard, so its controls may show an old value: {failure}");
                    }).ok();
            }
        }
        self.find_what_each_binding_moves(project_id)
    }

    fn the_bindings_saved_in(
        &self,
        location: &ProjectLocation,
    ) -> Option<Vec<ExternalControlBinding>> {
        let open_repository = self
            .project_repositories
            .upgrade()?
            .the_open_project_repository_of(location.project);
        if let Some(open_repository) = open_repository {
            return Some(
                open_repository
                    .lock()
                    .project_file()
                    .external_control_bindings
                    .clone(),
            );
        }
        match TatolabProjectFile::read_from_project_directory(&location.project_directory) {
            Ok(project_file) => Some(project_file.external_control_bindings),
            Err(refusal) => {
                tracing::warn!("no control moves an input of the project: {refusal}");
                Some(Vec::new())
            }
        }
    }

    fn the_listener_of(
        &self,
        loaded: &LoadedProjectIdentity,
    ) -> StreamlibResult<Arc<Mutex<dyn EventListener>>> {
        let listener: Arc<Mutex<dyn EventListener>> =
            Arc::new(Mutex::new(ChangesOfAProjectToldToTheBindings {
                project_id: loaded.project_id.clone(),
                tells: self.tells.clone(),
            }));
        PUBSUB.subscribe(&topics::loaded_project(loaded), Arc::clone(&listener))?;
        Ok(listener)
    }

    fn find_what_each_binding_moves(&self, project_id: &str) -> Option<()> {
        let has_bindings = self
            .bindings
            .lock()
            .projects
            .get(project_id)
            .is_some_and(|open| !open.bindings.is_empty());
        if !has_bindings {
            return Some(());
        }
        let operations = self.operations_on_the_loaded_projects.upgrade()?;
        let graph = operations
            .runtime_operations_of_the_project_a_call_names(project_id)
            .and_then(|project| self.async_runtime.block_on(project.to_json_async()))
            .map_err(|failure| failure.to_string())
            .and_then(|graph| {
                serde_json::from_value::<GraphOnTheWire>(graph)
                    .map_err(|failure| format!("the project's graph does not read: {failure}"))
            });
        if let Some(open) = self.bindings.lock().projects.get_mut(project_id) {
            for at_work in &mut open.bindings {
                at_work.find_what_it_moves(&graph);
            }
        }
        Some(())
    }

    fn want_midi_heard_while_a_binding_does(
        &self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
        midi_wanted: &mut Option<MidiDevicesWantedHeard>,
    ) {
        let is_wanted = self
            .bindings
            .lock()
            .projects
            .values()
            .flat_map(|open| &open.bindings)
            .any(|at_work| matches!(at_work.saved.control, ExternalControl::Midi { .. }));
        if !is_wanted {
            *midi_wanted = None;
        } else if midi_wanted.is_none() {
            *midi_wanted = Arc::clone(external_controls)
                .want_midi_heard()
                .inspect_err(|unavailable| {
                    tracing::debug!("No MIDI control is heard: {unavailable}")
                })
                .ok();
        }
    }

    fn show_each_value_on_its_control(&self, external_controls: &ExternalControlsOfThisRuntime) {
        let to_show: Vec<(String, MidiMessageBytes)> = self
            .bindings
            .lock()
            .projects
            .values_mut()
            .flat_map(|open| &mut open.bindings)
            .filter_map(BindingAtWork::the_message_to_show)
            .collect();
        for (device, message) in to_show {
            external_controls.send_to_a_midi_device(&device, message);
        }
    }
}

/// Why none of the values asked for were set, `None` when all were.
fn why_the_values_were_not_set(
    asked: Result<InputValuesSetLive, LiveInputValueSetRefusal>,
) -> Option<String> {
    match asked {
        Ok(InputValuesSetLive::ApartFromTheGraph(_)) => None,
        Ok(InputValuesSetLive::OnTheGraph) => Some(
            "its node reads the input only as it starts, so only an edit changes it".to_owned(),
        ),
        Err(LiveInputValueSetRefusal::TheInputDoesNotTakeIt { refusal, .. }) => Some(refusal.words),
        Err(LiveInputValueSetRefusal::TheInputIsSetTwice { runtime_words, .. }) => {
            Some(runtime_words)
        }
        Err(
            LiveInputValueSetRefusal::TheNodeDoesNotRun { refusal, .. }
            | LiveInputValueSetRefusal::NotHandedOver(refusal),
        ) => Some(refusal.to_string()),
    }
}

/// Tells the bindings of one project's graph changes and input values.
struct ChangesOfAProjectToldToTheBindings {
    project_id: String,
    tells: mpsc::Sender<HeardByTheBindings>,
}

impl ChangesOfAProjectToldToTheBindings {
    fn tell(&self, heard: HeardByTheBindings) {
        if self.tells.send(heard).is_err() {
            tracing::debug!("a project change was heard after the runtime stopped");
        }
    }
}

impl EventListener for ChangesOfAProjectToldToTheBindings {
    fn on_event(&mut self, event: &Event) -> StreamlibResult<()> {
        let Event::OfALoadedProject { event, .. } = event else {
            return Ok(());
        };
        match event {
            RuntimeEvent::GraphDidChange | RuntimeEvent::RuntimeStarted => {
                self.tell(HeardByTheBindings::TheGraphChanged(self.project_id.clone()));
            }
            RuntimeEvent::InputValueDidChange {
                node,
                input,
                member,
                value_read,
            } => self.tell(HeardByTheBindings::AnInputReads {
                project_id: self.project_id.clone(),
                node: *node,
                input: input.clone(),
                member: member.clone(),
                value: value_read.as_ref().and_then(the_value_in),
            }),
            _ => {}
        }
        Ok(())
    }

    fn on_events_lost(&mut self, _lost_event_count: u64) -> StreamlibResult<()> {
        self.tell(HeardByTheBindings::ChangesWereLost(self.project_id.clone()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::external_controls_of_this_runtime::bindings_tests::{
        a_binding, a_press_of_the_pad, the_input,
    };
    use streamlib_runtime_client_contract::local_api_wire_contract::MidiControlMessageKind;

    /// A binding of `control` at work on a Float from 0 to 1 that reads 0.
    fn a_binding_at_work(
        control: ExternalControl,
        behavior: ExternalControlBehavior,
    ) -> BindingAtWork {
        let saved = ExternalControlBinding {
            control,
            low: Some(json!(0.0)),
            high: Some(json!(1.0)),
            ..a_binding(behavior)
        };
        BindingAtWork {
            moves: the_float_it_moves(&saved),
            ..BindingAtWork::of(saved)
        }
    }

    fn the_float_it_moves(saved: &ExternalControlBinding) -> Result<WhatABindingMoves, String> {
        let ExternalControlTarget::Input { node, input, .. } = &saved.target else {
            panic!("{saved:?} moves no input");
        };
        Ok(WhatABindingMoves::Input {
            node: *node,
            input: input.clone(),
            member: None,
            moves: Box::new(the_input(
                json!({ "type": "float" }),
                json!(0.0),
                None,
                saved,
            )?),
        })
    }

    fn the_last_byte_shown(at_work: &mut BindingAtWork) -> Option<u8> {
        at_work
            .the_message_to_show()
            .map(|(_, [_, _, shown])| shown)
    }

    #[test]
    fn a_motor_fader_goes_where_the_value_goes_and_never_back_to_a_value_it_sent() {
        let control = ExternalControl::Midi {
            device: Some("a mixer".to_owned()),
            channel: 1,
            message: MidiControlMessageKind::ControlChange,
            number: Some(7),
        };
        let moved = |sent: u8| ExternalControlMove {
            control: control.clone(),
            position: f64::from(sent) / 127.0,
            is_a_press_with_no_release: false,
            source: None,
        };
        let mut held = WhoHoldsEachTarget::default();
        let mut fader = a_binding_at_work(control.clone(), ExternalControlBehavior::Follow);
        assert_eq!(the_last_byte_shown(&mut fader), Some(0));
        assert_eq!(the_last_byte_shown(&mut fader), None);

        for sent in [60, 90] {
            assert_eq!(fader.take_a_move(&moved(sent), &mut held).len(), 1);
            fader.own_sets_unheard += 1;
        }
        fader.take_a_value_read(Some(json!(60.0 / 127.0)));
        assert_eq!(the_last_byte_shown(&mut fader), None);
        fader.take_a_value_read(Some(json!(90.0 / 127.0)));
        assert_eq!(the_last_byte_shown(&mut fader), None);

        fader.take_a_value_read(Some(json!(1.0)));
        assert_eq!(the_last_byte_shown(&mut fader), Some(127));
        assert!(fader.take_a_move(&moved(127), &mut held).is_empty());
    }

    #[test]
    fn a_toggled_pad_stays_lit_after_it_is_let_go() {
        let mut held = WhoHoldsEachTarget::default();
        let mut pad = a_binding_at_work(
            a_press_of_the_pad(1.0, None).control,
            ExternalControlBehavior::Toggle,
        );
        assert_eq!(the_last_byte_shown(&mut pad), Some(0));
        for (how_hard, sets, lit) in [(1.0, 1, 127), (0.0, 0, 127), (1.0, 1, 0), (0.0, 0, 0)] {
            let moved = a_press_of_the_pad(how_hard, None);
            assert_eq!(pad.take_a_move(&moved, &mut held).len(), sets);
            assert_eq!(the_last_byte_shown(&mut pad), Some(lit));
        }
    }
}
