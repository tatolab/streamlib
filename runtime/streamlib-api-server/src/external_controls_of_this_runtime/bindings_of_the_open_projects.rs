// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bindings of every open project, each moving its input or its action as its control
//! moves and showing the value back on a motor fader or a lit pad.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Weak, mpsc};
use std::time::{Duration, Instant};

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
use streamlib_external_control_devices::{ExternalControlMove, MidiMessageBytes};
use streamlib_project_repository::{ProjectRepositoriesOpenInThisRuntime, TatolabProjectFile};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBinding, ExternalControlTarget, GraphOnTheWire,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::action_a_control_moves::{ACTION_INPUT, PRESS_INPUT};
use super::bindings_at_work::{
    BindingAtWork, BindingsAtWork, WhatABindingSets, WhetherALaterValueReplacesIt,
};
use super::input_a_control_moves::the_value_in;
use super::moves_waiting::MovesWaiting;
use super::{ExternalControlsOfThisRuntime, MidiDevicesWantedHeard};

/// How many of the things heard are taken before the values they leave are set.
const MOST_HEARD_AT_ONCE: usize = 1024;
/// How long after this machine's MIDI system did not open it is tried again.
const MIDI_IS_TRIED_AGAIN_AFTER: Duration = Duration::from_secs(5);

/// Why the input of each binding of an open project does not follow its control, by the binding's
/// UUID; `None` where it does.
pub(super) type WhyEachInputDoesNotFollow = HashMap<Uuid, Option<String>>;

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
    /// A MIDI device was plugged in, or those named were unplugged.
    TheMidiDevicesChanged {
        unplugged: Vec<String>,
    },
    /// Someone asks why the inputs of the project do not follow, as all heard before leaves them.
    AskedWhyEachInputDoesNotFollow {
        project: Uuid,
        answer: oneshot::Sender<WhyEachInputDoesNotFollow>,
    },
    /// Someone asks whether the project joins the event `name` to anything, as all heard before
    /// leaves it.
    AskedWhetherAnEventIsListenedFor {
        project: Uuid,
        name: String,
        answer: oneshot::Sender<WhetherAnEventIsListenedFor>,
    },
    TheRuntimeStops,
}

/// Whether a project joins anything to an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WhetherAnEventIsListenedFor {
    Yes,
    No,
    TheProjectIsNotOpen,
}

impl HeardByTheBindings {
    fn reads_the_bindings_or_their_values_again(&self) -> bool {
        matches!(
            self,
            Self::TheOpenProjectsChanged
                | Self::TheProjectFileChanged(_)
                | Self::EveryProjectFileMayHaveChanged
                | Self::TheGraphChanged(_)
                | Self::ChangesWereLost(_)
        )
    }
}

/// An open project that has bindings.
struct OpenProjectWithBindings {
    loaded: LoadedProjectIdentity,
    location: ProjectLocation,
    at_work: BindingsAtWork,
    _listener_kept_subscribed: Option<Arc<Mutex<dyn EventListener>>>,
}

/// The values to set live on one project.
#[derive(Default)]
struct ValuesToSetLive {
    sets: Vec<WhatABindingSets>,
}

/// The bindings of every open project, by project id.
#[derive(Default)]
pub(super) struct BindingsOfTheOpenProjects {
    projects: BTreeMap<String, OpenProjectWithBindings>,
}

impl BindingsOfTheOpenProjects {
    /// Whether the project `project` joins the event `name` to anything.
    fn whether_an_event_is_listened_for(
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
        let joined = open.flat_map(|open| &open.at_work.bindings).any(|at_work| {
            matches!(&at_work.saved.control, ExternalControl::Event { name: heard } if heard == name)
        });
        if joined {
            WhetherAnEventIsListenedFor::Yes
        } else {
            WhetherAnEventIsListenedFor::No
        }
    }

    /// Why the input of each binding of the project `project` does not follow its control; empty
    /// for a project that is not open.
    fn why_each_input_does_not_follow(&self, project: Uuid) -> WhyEachInputDoesNotFollow {
        self.projects
            .values()
            .filter(|open| open.location.project == project)
            .flat_map(|open| &open.at_work.bindings)
            .map(|at_work| {
                let why = at_work
                    .moves
                    .as_ref()
                    .err()
                    .or(at_work.refused_because.as_ref())
                    .cloned();
                (at_work.saved.binding, why)
            })
            .collect()
    }
}

/// What applies every move to the open projects, on a thread of its own, so a knob turned fast
/// leaves only its last value waiting.
pub(super) struct WhatMovesTheBoundInputs {
    pub(super) heard: mpsc::Receiver<HeardByTheBindings>,
    pub(super) tells: mpsc::Sender<HeardByTheBindings>,
    pub(super) moves_waiting: Arc<MovesWaiting>,
    pub(super) local_api_stopping_token: CancellationToken,
    pub(super) external_controls: Weak<ExternalControlsOfThisRuntime>,
    pub(super) bindings: BindingsOfTheOpenProjects,
    pub(super) operations_on_the_loaded_projects:
        Weak<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
    pub(super) project_repositories: Weak<ProjectRepositoriesOpenInThisRuntime>,
    pub(super) async_runtime: tokio::runtime::Handle,
}

impl WhatMovesTheBoundInputs {
    /// Apply everything heard until the runtime stops.
    pub(super) fn run(mut self) {
        let mut midi_wanted = MidiWantedByTheBindings::default();
        while let Ok(first) = self.heard.recv() {
            let mut values_to_set = BTreeMap::new();
            let mut heard_now = Some(first);
            let mut taken = 0;
            while let Some(heard) = heard_now {
                if self.local_api_stopping_token.is_cancelled()
                    || matches!(heard, HeardByTheBindings::TheRuntimeStops)
                {
                    return;
                }
                if self.take(heard, &mut values_to_set).is_none() {
                    return;
                }
                taken += 1;
                heard_now = (taken < MOST_HEARD_AT_ONCE)
                    .then(|| self.heard.try_recv().ok())
                    .flatten();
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
        &mut self,
        heard: HeardByTheBindings,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        if heard.reads_the_bindings_or_their_values_again() {
            self.set_every_value_waiting(values_to_set)?;
        }
        match heard {
            HeardByTheBindings::Moved { moved, in_project } => {
                self.moves_waiting.one_was_taken();
                self.move_what_the_control_is_bound_to(&moved, in_project, values_to_set)?;
            }
            HeardByTheBindings::AnInputReads {
                project_id,
                node,
                input,
                member,
                value,
            } => {
                let Some(open) = self.bindings.projects.get_mut(&project_id) else {
                    return Some(());
                };
                for at_work in open
                    .at_work
                    .those_that_move(node, &input, member.as_deref())
                {
                    at_work.take_a_value_read(value.clone());
                }
                let moves_an_action = open.at_work.bindings.iter().any(|at_work| {
                    matches!(at_work.saved.target, ExternalControlTarget::Action { .. })
                });
                if moves_an_action && input == ACTION_INPUT {
                    // A node may carry another action now.
                    self.set_every_value_waiting(values_to_set)?;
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
                if let Some(open) = self.bindings.projects.get_mut(&project_id) {
                    for at_work in &mut open.at_work.bindings {
                        at_work.own_sets_unheard = 0;
                    }
                }
                self.find_what_each_binding_moves(&project_id)?;
            }
            HeardByTheBindings::TheMidiDevicesChanged { unplugged } => {
                self.let_go_of_the_unplugged(&unplugged, values_to_set)?;
            }
            HeardByTheBindings::AskedWhyEachInputDoesNotFollow { project, answer } => {
                if answer
                    .send(self.bindings.why_each_input_does_not_follow(project))
                    .is_err()
                {
                    tracing::debug!("whoever asked about the bindings of a project left");
                }
            }
            HeardByTheBindings::AskedWhetherAnEventIsListenedFor {
                project,
                name,
                answer,
            } => {
                let listened_for = self
                    .bindings
                    .whether_an_event_is_listened_for(project, &name);
                if answer.send(listened_for).is_err() {
                    tracing::debug!("who sent an event went away before it was answered");
                }
            }
            HeardByTheBindings::TheRuntimeStops => return None,
        }
        Some(())
    }

    fn move_what_the_control_is_bound_to(
        &mut self,
        moved: &ExternalControlMove,
        in_project: Option<Uuid>,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        let mut to_set = Vec::new();
        for (project_id, open) in &mut self.bindings.projects {
            if in_project.is_some_and(|project| project != open.location.project) {
                continue;
            }
            let sets = open.at_work.take_a_move(moved);
            to_set.extend(sets.into_iter().map(|sets| (project_id.clone(), sets)));
        }
        self.have_wait(to_set, values_to_set)
    }

    /// End each hold by a MIDI device of `unplugged`, and show every value anew on those there are.
    fn let_go_of_the_unplugged(
        &mut self,
        unplugged: &[String],
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        let mut to_set = Vec::new();
        for (project_id, open) in &mut self.bindings.projects {
            let sets = open.at_work.take_the_unplugged(unplugged);
            to_set.extend(sets.into_iter().map(|sets| (project_id.clone(), sets)));
        }
        self.have_wait(to_set, values_to_set)
    }

    /// Have each of `to_set`, by its project's id, wait to be set after those of `values_to_set`.
    fn have_wait(
        &mut self,
        to_set: Vec<(String, WhatABindingSets)>,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        for (project_id, sets) in to_set {
            let waiting = values_to_set.entry(project_id.clone()).or_default();
            let on_the_same_input = waiting.sets.iter().position(|before| {
                let (before, set) = (&before.set, &sets.set);
                let both_fire = before.value.is_none() && set.value.is_none();
                // One transaction's fires are made at one time, and a press after a release is
                // another.
                before.node == set.node
                    && (both_fire || (&before.input, &before.member) == (&set.input, &set.member))
            });
            if let Some(before) = on_the_same_input {
                let both_replaced = sets.replaced == WhetherALaterValueReplacesIt::Yes
                    && waiting.sets[before].replaced == WhetherALaterValueReplacesIt::Yes;
                if both_replaced {
                    waiting.sets[before] = sets;
                    continue;
                }
                self.set_the_values_waiting(&project_id, waiting)?;
            }
            if let Some(open) = self.bindings.projects.get_mut(&project_id) {
                open.at_work.know_that_it_waits(&sets.set);
            }
            waiting.sets.push(sets);
        }
        Some(())
    }

    fn set_every_value_waiting(
        &mut self,
        values_to_set: &mut BTreeMap<String, ValuesToSetLive>,
    ) -> Option<()> {
        for (project_id, waiting) in values_to_set {
            self.set_the_values_waiting(project_id, waiting)?;
        }
        Some(())
    }

    fn set_the_values_waiting(
        &mut self,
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
            .map(|sets| (sets.set, sets.place))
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
        let bindings = &mut self.bindings;
        let Some(open) = bindings.projects.get_mut(project_id) else {
            return Some(());
        };
        for place in places.iter().flatten() {
            if let Some(at_work) = open.at_work.bindings.get_mut(*place) {
                at_work.refused_because = None;
            }
        }
        let mut presses_taken: BTreeMap<usize, bool> = BTreeMap::new();
        for ((set, place), refused_because) in sets.iter().zip(places).zip(refused) {
            if let Some(place) = place
                && set.input == PRESS_INPUT
            {
                *presses_taken.entry(place).or_default() |= refused_because.is_none();
            }
            open.at_work
                .know_that_it_was_set(set, refused_because.is_some());
            let at_work = place.and_then(|place| open.at_work.bindings.get_mut(place));
            if let Some(at_work) = at_work {
                // One binding of an action makes many sets, and any refused is told.
                at_work.refused_because = at_work.refused_because.take().or(refused_because);
            }
        }
        for (place, _) in presses_taken.into_iter().filter(|(_, taken)| !taken) {
            open.at_work.take_back_the_toggle_of(place);
        }
        Some(())
    }

    /// Follow each project open now that has bindings.
    fn read_the_open_projects(&mut self) -> Option<()> {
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
                .projects
                .get(&listing.project_id)
                .is_some_and(|open| open.loaded == loaded);
            if !is_followed {
                self.bindings.projects.insert(
                    listing.project_id.clone(),
                    OpenProjectWithBindings {
                        loaded,
                        location,
                        at_work: BindingsAtWork::default(),
                        _listener_kept_subscribed: None,
                    },
                );
                self.read_the_bindings_of(&listing.project_id)?;
            }
        }
        self.bindings
            .projects
            .retain(|project_id, _| loaded_now.contains(project_id));
        Some(())
    }

    /// Read again the bindings of the project `project`, or of every open one.
    fn read_the_bindings_again(&mut self, project: Option<Uuid>) -> Option<()> {
        let open: Vec<String> = self
            .bindings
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

    fn read_the_bindings_of(&mut self, project_id: &str) -> Option<()> {
        let Some(location) = self
            .bindings
            .projects
            .get(project_id)
            .map(|open| open.location.clone())
        else {
            return Some(());
        };
        let saved = self.the_bindings_saved_in(&location)?;
        let sets_that_let_go = {
            let bindings = &mut self.bindings;
            let Some(open) = bindings.projects.get_mut(project_id) else {
                return Some(());
            };
            let is_as_it_was = open
                .at_work
                .bindings
                .iter()
                .map(|at_work| &at_work.saved)
                .eq(saved.iter());
            if is_as_it_was {
                return Some(());
            }
            let sets_that_let_go = open.at_work.take_the_saved(saved);
            if open.at_work.bindings.is_empty() {
                open._listener_kept_subscribed = None;
            } else if open._listener_kept_subscribed.is_none() {
                open._listener_kept_subscribed =
                    Self::listen_to_a_project(&open.loaded, self.tells.clone()).inspect_err(|failure| {
                        tracing::warn!(project_id, "the project's changes are not heard, so its controls may show an old value: {failure}");
                    }).ok();
            }
            sets_that_let_go
        };
        let mut waiting = ValuesToSetLive {
            sets: sets_that_let_go,
        };
        self.set_the_values_waiting(project_id, &mut waiting)?;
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

    fn listen_to_a_project(
        loaded: &LoadedProjectIdentity,
        tells: mpsc::Sender<HeardByTheBindings>,
    ) -> StreamlibResult<Arc<Mutex<dyn EventListener>>> {
        let listener: Arc<Mutex<dyn EventListener>> =
            Arc::new(Mutex::new(ChangesOfAProjectToldToTheBindings {
                project_id: loaded.project_id.clone(),
                tells,
            }));
        PUBSUB.subscribe(&topics::loaded_project(loaded), Arc::clone(&listener))?;
        Ok(listener)
    }

    fn find_what_each_binding_moves(&mut self, project_id: &str) -> Option<()> {
        let has_bindings = self
            .bindings
            .projects
            .get(project_id)
            .is_some_and(|open| !open.at_work.bindings.is_empty());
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
        let Some(open) = self.bindings.projects.get_mut(project_id) else {
            return Some(());
        };
        let mut waiting = ValuesToSetLive {
            sets: open.at_work.find_what_each_moves(&graph),
        };
        self.set_the_values_waiting(project_id, &mut waiting)
    }

    fn want_midi_heard_while_a_binding_does(
        &self,
        external_controls: &Arc<ExternalControlsOfThisRuntime>,
        midi_wanted: &mut MidiWantedByTheBindings,
    ) {
        let is_wanted = self
            .bindings
            .projects
            .values()
            .flat_map(|open| &open.at_work.bindings)
            .any(|at_work| matches!(at_work.saved.control, ExternalControl::Midi { .. }));
        if !is_wanted {
            *midi_wanted = MidiWantedByTheBindings::default();
            return;
        }
        let was_just_tried = midi_wanted
            .did_not_open_at
            .is_some_and(|tried| tried.elapsed() < MIDI_IS_TRIED_AGAIN_AFTER);
        if midi_wanted.heard.is_some() || was_just_tried {
            return;
        }
        match Arc::clone(external_controls).want_midi_heard() {
            Ok(heard) => midi_wanted.heard = Some(heard),
            Err(unavailable) => {
                tracing::debug!("No MIDI control is heard: {unavailable}");
                midi_wanted.did_not_open_at = Some(Instant::now());
            }
        }
    }

    fn show_each_value_on_its_control(
        &mut self,
        external_controls: &ExternalControlsOfThisRuntime,
    ) {
        let to_show: Vec<(String, MidiMessageBytes)> = self
            .bindings
            .projects
            .values_mut()
            .flat_map(|open| &mut open.at_work.bindings)
            .filter_map(BindingAtWork::the_message_to_show)
            .collect();
        for (device, message) in to_show {
            external_controls.send_to_a_midi_device(&device, message);
        }
    }
}

/// The MIDI devices as the bindings want them heard.
#[derive(Default)]
struct MidiWantedByTheBindings {
    heard: Option<MidiDevicesWantedHeard>,
    did_not_open_at: Option<Instant>,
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
