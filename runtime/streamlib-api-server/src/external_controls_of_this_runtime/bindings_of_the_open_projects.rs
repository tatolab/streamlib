// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The bindings of every open project, each moving its input as its control moves and showing the
//! input's value back on a motor fader or a lit pad.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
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
use streamlib_external_control_devices::{
    ExternalControlMove, MidiMessageBytes, the_midi_message_showing,
};
use streamlib_project_repository::{ProjectRepositoriesOpenInThisRuntime, TatolabProjectFile};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget,
    GraphOnTheWire,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::input_a_control_moves::{InputAControlMoves, InputNamed, the_value_in};
use super::moves_waiting::MovesWaiting;
use super::what_a_control_did::{
    WhatAControlDid, WhoHoldsEachTarget, WhoPressesAControl, is_the_control_moved, what_it_sends_at,
};
use super::{ExternalControlsOfThisRuntime, MidiDevicesWantedHeard};

/// How long a motor fader may take to say it reached where it was sent, after it was sent on.
const A_MOTOR_ANSWERS_WITHIN: Duration = Duration::from_millis(250);
/// How many messages sent to one control are remembered to tell its answers from a hand.
const MOST_MESSAGES_SENT_REMEMBERED: usize = 32;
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
    TheRuntimeStops,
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

/// One binding of an open project.
struct BindingAtWork {
    saved: ExternalControlBinding,
    input: Result<InputAControlMoves, String>,
    pressed_by: WhoPressesAControl,
    /// What the device was last told to show, or last said itself.
    shown: Option<MidiMessageBytes>,
    /// The last messages that told the device what to show, each with when.
    sent_lately: VecDeque<(MidiMessageBytes, Instant)>,
    /// How many of its own sets the project has not announced back yet, whose values are older than
    /// the one it holds.
    own_sets_unheard: usize,
    /// Whether the value it holds still waits to be set, so whatever the project announces is older.
    its_value_waits_to_be_set: bool,
    /// Why the input did not take the last value.
    refused_because: Option<String>,
}

impl BindingAtWork {
    fn of(saved: ExternalControlBinding) -> Self {
        Self {
            saved,
            input: Err("the project's graph is not read yet".to_owned()),
            pressed_by: WhoPressesAControl::default(),
            shown: None,
            sent_lately: VecDeque::new(),
            own_sets_unheard: 0,
            its_value_waits_to_be_set: false,
            refused_because: None,
        }
    }

    fn find_what_it_moves(&mut self, graph: &Result<GraphOnTheWire, String>) {
        self.refused_because = None;
        let graph = match graph {
            Ok(graph) => graph,
            Err(why) => {
                self.input = Err(why.clone());
                return;
            }
        };
        self.input = InputAControlMoves::find(
            &graph.nodes,
            &self.saved,
            the_input_named_by(&self.saved.target),
        );
    }

    /// Each value to set on the input, in order, now that its control `moved`, `held` holding who
    /// holds each target of its project.
    fn take_a_move(
        &mut self,
        moved: &ExternalControlMove,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<Option<Value>> {
        let behavior = self.saved.behavior;
        let said = the_midi_message_showing(&moved.control, moved.position);
        if behavior == ExternalControlBehavior::Follow
            && let Some(said) = said
            && self.is_the_answer_of_its_motor(said)
        {
            return Vec::new();
        }
        let did = self.pressed_by.what_it_did(&self.saved, moved, held);
        let Ok(moves) = &mut self.input else {
            return Vec::new();
        };
        let sets = moves.the_sets_after(behavior, did);
        if behavior == ExternalControlBehavior::Follow {
            // Its motor stays where the hand put it, whatever step the value took.
            self.shown = the_midi_message_showing(
                &moved.control,
                what_it_sends_at(&self.saved, moves.position_shown()),
            );
        } else if did.press.is_some() {
            // A pad lights and darkens by itself as it is pressed and let go.
            self.shown = None;
        }
        sets
    }

    /// Whether `said` is a motor fader saying it reached where it was sent, last or lately.
    fn is_the_answer_of_its_motor(&mut self, said: MidiMessageBytes) -> bool {
        self.sent_lately
            .retain(|(_, sent_at)| sent_at.elapsed() < A_MOTOR_ANSWERS_WITHIN);
        if let Some(place) = self.sent_lately.iter().position(|(sent, _)| *sent == said) {
            self.sent_lately.drain(..=place);
            return true;
        }
        self.shown == Some(said)
    }

    /// Each value to set on the input now that the MIDI device `unplugged` let go of it.
    fn take_an_unplugged_device(
        &mut self,
        unplugged: &str,
        held: &mut WhoHoldsEachTarget,
    ) -> Vec<Option<Value>> {
        let hold = self.pressed_by.let_go_of(&self.saved, unplugged, held);
        let Ok(moves) = &mut self.input else {
            return Vec::new();
        };
        let did = WhatAControlDid {
            position: 0.0,
            press: None,
            hold,
        };
        match self.saved.behavior {
            ExternalControlBehavior::Hold => moves.the_sets_after(self.saved.behavior, did),
            _ => Vec::new(),
        }
    }

    /// Take in `value`, which the project announced the input reads.
    fn take_a_value_read(&mut self, value: Option<Value>) {
        self.own_sets_unheard = self.own_sets_unheard.saturating_sub(1);
        if let Ok(moves) = &mut self.input
            && value.is_some()
        {
            moves.value_announced.clone_from(&value);
            if self.own_sets_unheard == 0 && !self.its_value_waits_to_be_set {
                moves.value = value;
            }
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
        let position = what_it_sends_at(&self.saved, self.input.as_ref().ok()?.position_shown());
        let message = the_midi_message_showing(&self.saved.control, position)?;
        if self.shown.replace(message) == Some(message) {
            return None;
        }
        if self.sent_lately.len() == MOST_MESSAGES_SENT_REMEMBERED {
            self.sent_lately.pop_front();
        }
        self.sent_lately.push_back((message, Instant::now()));
        Some((device.clone(), message))
    }
}

fn the_input_named_by(target: &ExternalControlTarget) -> InputNamed<'_> {
    match target {
        ExternalControlTarget::Input {
            node,
            input,
            member,
            component,
        } => InputNamed {
            node: *node,
            input,
            member: member.as_deref(),
            component: component.as_deref(),
        },
    }
}

/// An open project that has bindings.
struct OpenProjectWithBindings {
    loaded: LoadedProjectIdentity,
    location: ProjectLocation,
    at_work: BindingsAtWork,
    _listener_kept_subscribed: Option<Arc<Mutex<dyn EventListener>>>,
}

/// The bindings of one project, and who holds what they move.
#[derive(Default)]
struct BindingsAtWork {
    bindings: Vec<BindingAtWork>,
    held: WhoHoldsEachTarget,
}

impl BindingsAtWork {
    /// Each value to set, in order, now that a control `moved`.
    fn take_a_move(&mut self, moved: &ExternalControlMove) -> Vec<WhatABindingSets> {
        let mut to_set = Vec::new();
        for place in 0..self.bindings.len() {
            let binding = &mut self.bindings[place];
            if is_the_control_moved(&binding.saved.control, &moved.control) {
                let values = binding.take_a_move(moved, &mut self.held);
                to_set.extend(self.what_it_sets(place, values));
            }
        }
        to_set
    }

    /// Each value to set, in order, now that the MIDI devices `unplugged` let go of all they held.
    /// Those there are now are shown every value anew.
    fn take_the_unplugged(&mut self, unplugged: &[String]) -> Vec<WhatABindingSets> {
        let mut to_set = Vec::new();
        for place in 0..self.bindings.len() {
            let binding = &mut self.bindings[place];
            binding.shown = None;
            binding.sent_lately.clear();
            let values = unplugged
                .iter()
                .flat_map(|device| binding.take_an_unplugged_device(device, &mut self.held))
                .collect();
            to_set.extend(self.what_it_sets(place, values));
        }
        to_set
    }

    /// Have each binding of the input `set` is for know that it waits to be set.
    fn know_that_it_waits(&mut self, set: &InputValueToSetLive) {
        for at_work in self.those_that_move(set.node, &set.input, set.member.as_deref()) {
            at_work.its_value_waits_to_be_set = true;
        }
    }

    /// Have each binding of the input `set` is for know that it was set, or `refused`.
    fn know_that_it_was_set(&mut self, set: &InputValueToSetLive, refused: bool) {
        for at_work in self.those_that_move(set.node, &set.input, set.member.as_deref()) {
            at_work.its_value_waits_to_be_set = false;
            if !refused {
                at_work.own_sets_unheard += 1;
            } else if let Ok(moves) = &mut at_work.input {
                moves.value.clone_from(&moves.value_announced);
            }
        }
    }

    /// Each of its bindings that moves the input `named`, or another number of its value.
    fn those_that_move(
        &mut self,
        node: Uuid,
        input: &str,
        member: Option<&str>,
    ) -> impl Iterator<Item = &mut BindingAtWork> {
        self.bindings.iter_mut().filter(move |at_work| {
            let named = the_input_named_by(&at_work.saved.target);
            (named.node, named.input, named.member) == (node, input, member)
        })
    }

    /// The `values` to set that the binding at `place` leads to, each known from now on to every
    /// binding of the same input.
    fn what_it_sets(&mut self, place: usize, values: Vec<Option<Value>>) -> Vec<WhatABindingSets> {
        let Some(at_work) = self.bindings.get(place) else {
            return Vec::new();
        };
        let replaced = match at_work.saved.behavior {
            ExternalControlBehavior::Follow => WhetherALaterValueReplacesIt::Yes,
            _ => WhetherALaterValueReplacesIt::No,
        };
        let named = the_input_named_by(&at_work.saved.target);
        let (node, input, member) = (
            named.node,
            named.input.to_owned(),
            named.member.map(str::to_owned),
        );
        if let Some(last @ Some(_)) = values.last() {
            for other in self.those_that_move(node, &input, member.as_deref()) {
                if let Ok(moves) = &mut other.input {
                    moves.value.clone_from(last);
                }
            }
        }
        values
            .into_iter()
            .map(|value| WhatABindingSets {
                set: InputValueToSetLive {
                    node,
                    input: input.clone(),
                    member: member.clone(),
                    value,
                },
                place,
                replaced,
            })
            .collect()
    }
}

/// A value to set live, and the place among the project's of the binding that sets it.
struct WhatABindingSets {
    set: InputValueToSetLive,
    place: usize,
    replaced: WhetherALaterValueReplacesIt,
}

/// The values to set live on one project.
#[derive(Default)]
struct ValuesToSetLive {
    sets: Vec<WhatABindingSets>,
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

impl BindingsOfTheOpenProjects {
    /// Why the input of each binding of the project `project` does not follow its control; empty
    /// for a project that is not open.
    fn why_each_input_does_not_follow(&self, project: Uuid) -> WhyEachInputDoesNotFollow {
        self.projects
            .values()
            .filter(|open| open.location.project == project)
            .flat_map(|open| &open.at_work.bindings)
            .map(|at_work| {
                let why = at_work
                    .input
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
                if let Some(open) = self.bindings.projects.get_mut(&project_id) {
                    for at_work in open
                        .at_work
                        .those_that_move(node, &input, member.as_deref())
                    {
                        at_work.take_a_value_read(value.clone());
                    }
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
                (&before.set.node, &before.set.input, &before.set.member)
                    == (&sets.set.node, &sets.set.input, &sets.set.member)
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
        for ((set, place), refused_because) in sets.iter().zip(places).zip(refused) {
            open.at_work
                .know_that_it_was_set(set, refused_because.is_some());
            if let Some(at_work) = open.at_work.bindings.get_mut(place) {
                at_work.refused_because = refused_because;
            }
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
        {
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
            let mut unchanged = BTreeSet::new();
            let mut before: BTreeMap<Uuid, BindingAtWork> =
                std::mem::take(&mut open.at_work.bindings)
                    .into_iter()
                    .map(|at_work| (at_work.saved.binding, at_work))
                    .collect();
            open.at_work.bindings = saved
                .into_iter()
                .map(|saved| {
                    before
                        .remove(&saved.binding)
                        .filter(|at_work| at_work.saved == saved)
                        .inspect(|at_work| {
                            unchanged.insert(at_work.saved.binding);
                        })
                        .unwrap_or_else(|| BindingAtWork::of(saved))
                })
                .collect();
            open.at_work
                .held
                .keep_the_holds_of(|binding| unchanged.contains(&binding));
            if open.at_work.bindings.is_empty() {
                open._listener_kept_subscribed = None;
            } else if open._listener_kept_subscribed.is_none() {
                open._listener_kept_subscribed =
                    Self::listen_to_a_project(&open.loaded, self.tells.clone()).inspect_err(|failure| {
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
        if let Some(open) = self.bindings.projects.get_mut(project_id) {
            for at_work in &mut open.at_work.bindings {
                at_work.find_what_it_moves(&graph);
            }
        }
        Some(())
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
            input: the_input(json!({ "type": "float" }), json!(0.0), None, &saved),
            ..BindingAtWork::of(saved)
        }
    }

    fn a_fader(device: &str) -> ExternalControl {
        ExternalControl::Midi {
            device: Some(device.to_owned()),
            channel: 1,
            message: MidiControlMessageKind::ControlChange,
            number: Some(7),
        }
    }

    fn moved_to(control: &ExternalControl, sent: u8) -> ExternalControlMove {
        ExternalControlMove {
            control: control.clone(),
            position: f64::from(sent) / 127.0,
            is_a_press_with_no_release: false,
            source: None,
        }
    }

    fn the_last_byte_shown(at_work: &mut BindingAtWork) -> Option<u8> {
        at_work
            .the_message_to_show()
            .map(|(_, [_, _, shown])| shown)
    }

    #[test]
    fn a_motor_fader_goes_where_the_value_goes_and_never_back_to_a_value_it_sent() {
        let control = a_fader("a mixer");
        let moved = |sent| moved_to(&control, sent);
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
    fn a_value_announced_while_a_later_one_waits_to_be_set_brings_nothing_back() {
        let control = a_fader("a mixer");
        let fader = a_binding_at_work(control.clone(), ExternalControlBehavior::Follow);
        let mut at_work = BindingsAtWork {
            bindings: vec![fader],
            ..BindingsAtWork::default()
        };
        let moves_to = |at_work: &mut BindingsAtWork, sent| {
            let sets = at_work.take_a_move(&moved_to(&control, sent)).pop();
            let set = sets.expect("the move sets a value").set;
            at_work.know_that_it_waits(&set);
            set
        };
        let earlier = moves_to(&mut at_work, 60);
        at_work.know_that_it_was_set(&earlier, false);

        moves_to(&mut at_work, 90);
        at_work.bindings[0].take_a_value_read(earlier.value.clone());
        assert_eq!(the_last_byte_shown(&mut at_work.bindings[0]), None);
        let back = moves_to(&mut at_work, 60);
        assert_eq!(back.value, earlier.value);

        at_work.know_that_it_was_set(&back, false);
        at_work.bindings[0].take_a_value_read(back.value);
        at_work.bindings[0].take_a_value_read(Some(json!(1.0)));
        assert_eq!(the_last_byte_shown(&mut at_work.bindings[0]), Some(127));
    }

    #[test]
    fn a_motor_fader_answering_late_for_a_value_sent_before_moves_nothing() {
        let control = a_fader("a mixer");
        let mut held = WhoHoldsEachTarget::default();
        let mut fader = a_binding_at_work(control.clone(), ExternalControlBehavior::Follow);
        for (read, sent) in [(60.0, 60), (90.0, 90)] {
            fader.take_a_value_read(Some(json!(read / 127.0)));
            assert_eq!(the_last_byte_shown(&mut fader), Some(sent));
        }
        for answered in [60, 90] {
            assert!(
                fader
                    .take_a_move(&moved_to(&control, answered), &mut held)
                    .is_empty()
            );
        }
        assert_eq!(
            fader.take_a_move(&moved_to(&control, 60), &mut held).len(),
            1
        );
    }

    #[test]
    fn a_motor_fader_bound_upside_down_is_shown_the_value_upside_down() {
        let mut fader = a_binding_at_work(a_fader("a mixer"), ExternalControlBehavior::Follow);
        fader.saved.control_low = Some(1.0);
        fader.saved.control_high = Some(0.0);
        assert_eq!(the_last_byte_shown(&mut fader), Some(127));
        fader.take_a_value_read(Some(json!(1.0)));
        assert_eq!(the_last_byte_shown(&mut fader), Some(0));
    }

    #[test]
    fn two_controls_of_one_color_each_move_their_own_number_of_it() {
        let follow = |number, component: &str| {
            let saved = ExternalControlBinding {
                control: ExternalControl::Osc {
                    address: "/xy".to_owned(),
                    argument: number,
                },
                target: ExternalControlTarget::Input {
                    node: Uuid::from_u128(1),
                    input: "value".to_owned(),
                    member: None,
                    component: Some(component.to_owned()),
                },
                low: Some(json!(0.0)),
                high: Some(json!(1.0)),
                ..a_binding(ExternalControlBehavior::Follow)
            };
            let reads = json!({ "red": 0.0, "green": 0.0, "blue": 0.5, "alpha": 1.0 });
            BindingAtWork {
                input: the_input(json!({ "type": "color" }), reads, Some(component), &saved),
                ..BindingAtWork::of(saved)
            }
        };
        let mut at_work = BindingsAtWork {
            bindings: vec![follow(0, "red"), follow(1, "green")],
            ..BindingsAtWork::default()
        };
        let mut last = None;
        for (argument, position) in [(0, 0.25), (1, 0.75)] {
            let moved = ExternalControlMove {
                control: ExternalControl::Osc {
                    address: "/xy".to_owned(),
                    argument,
                },
                position,
                is_a_press_with_no_release: false,
                source: None,
            };
            last = at_work
                .take_a_move(&moved)
                .pop()
                .and_then(|sets| sets.set.value);
        }
        assert_eq!(
            last,
            Some(json!({ "red": 0.25, "green": 0.75, "blue": 0.5, "alpha": 1.0 }))
        );
    }

    #[test]
    fn a_pad_unplugged_while_held_lets_go_of_its_own_hold_alone() {
        let held_by = |device: &str, how_hard| {
            let mut moved = a_press_of_the_pad(how_hard, None);
            if let ExternalControl::Midi { device: named, .. } = &mut moved.control {
                *named = Some(device.to_owned());
            }
            moved
        };
        let mut any_pad = a_press_of_the_pad(1.0, None).control;
        if let ExternalControl::Midi { device, .. } = &mut any_pad {
            *device = None;
        }
        let mut at_work = BindingsAtWork {
            bindings: vec![a_binding_at_work(any_pad, ExternalControlBehavior::Hold)],
            ..BindingsAtWork::default()
        };
        let values = |sets: Vec<WhatABindingSets>| -> Vec<Option<Value>> {
            sets.into_iter().map(|sets| sets.set.value).collect()
        };
        assert_eq!(
            values(at_work.take_a_move(&held_by("one", 1.0))),
            [Some(json!(1.0))]
        );
        assert_eq!(values(at_work.take_a_move(&held_by("two", 1.0))), []);
        assert_eq!(values(at_work.take_the_unplugged(&["one".to_owned()])), []);
        assert_eq!(
            values(at_work.take_the_unplugged(&["two".to_owned()])),
            [Some(json!(0.0))]
        );
        assert_eq!(
            values(at_work.take_a_move(&held_by("one", 1.0))),
            [Some(json!(1.0))]
        );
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
