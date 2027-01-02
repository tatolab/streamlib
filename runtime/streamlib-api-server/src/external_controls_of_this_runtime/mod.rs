// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one service that hears what a person moves or presses outside a project, whichever way it
//! arrives: this machine's MIDI devices, the OSC messages sent to the port a person turned on, the
//! keys and events a program reports over the local API, and the events sent over HTTP by a program
//! that holds a project's token.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use parking_lot::Mutex;
use streamlib::sdk::runtime::OperationsOnTheProjectsLoadedInThisRuntime;
use streamlib_external_control_devices::{
    ExternalControlMove, HeardOfTheMidiDevices, MidiDevicesOpen, MidiDevicesUnavailable,
    MidiMessageBytes,
};
use streamlib_project_repository::{
    ProjectChangeFeedAnnouncement, ProjectRepositoriesOpenInThisRuntime,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    LearnExternalControlToolResult, OscListeningOnTheWire, RemoteEventsOnTheWire,
    SetRemoteEventsToolResult,
};
use tokio::sync::{broadcast, oneshot};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

mod action_a_control_moves;
mod bindings_at_work;
mod bindings_of_the_open_projects;
#[cfg(test)]
mod bindings_tests;
mod control_learned;
mod input_a_control_moves;
mod moves_waiting;
mod osc_listening;
mod remote_events;
mod settings_kept_in_a_file;
#[cfg(test)]
mod tests;
mod what_a_binding_moves;
mod what_a_control_did;

use bindings_of_the_open_projects::{
    BindingsOfTheOpenProjects, HeardByTheBindings, WhatMovesTheBoundInputs,
    WhetherAnEventIsListenedFor,
};
use control_learned::ControlsBeingLearned;
use moves_waiting::MovesWaiting;
pub(crate) use osc_listening::OscListeningAsked;
use osc_listening::{OscListening, OscNotListenedFor};
pub(crate) use remote_events::RemoteEventsAsked;
use remote_events::{RemoteEvents, RemoteEventsNotTaken};

/// The MIDI devices, open only while something wants them heard, since on Windows an open device
/// is kept from every other program.
#[derive(Default)]
struct MidiDevicesHeardWhileWanted {
    open: Option<MidiDevicesOpen>,
    wanted_by: usize,
}

/// Where each move goes, whatever it came from.
#[derive(Clone)]
struct MovesHeard {
    controls_being_learned: Arc<ControlsBeingLearned>,
    tells_the_bindings: mpsc::Sender<HeardByTheBindings>,
    moves_waiting: Arc<MovesWaiting>,
}

impl MovesHeard {
    fn take(&self, moved: ExternalControlMove, in_project: Option<Uuid>) {
        self.controls_being_learned.take_a_move(&moved, in_project);
        if self.moves_waiting.let_one_in(moved.position) {
            self.tell_the_bindings(HeardByTheBindings::Moved { moved, in_project });
        }
    }

    fn tell_the_bindings(&self, heard: HeardByTheBindings) {
        if self.tells_the_bindings.send(heard).is_err() {
            tracing::debug!("a control was heard after the runtime stopped");
        }
    }
}

/// The files that keep what was turned on from one run to the next; absent, it is kept for this run
/// alone.
#[derive(Debug, Default)]
pub struct WhereExternalControlsAreKept {
    /// Whether and where OSC messages are listened for.
    pub osc_listening: Option<PathBuf>,
    /// Which projects take events from other programs, each with its token.
    pub remote_events: Option<PathBuf>,
}

/// What hears every external control for this runtime.
pub(crate) struct ExternalControlsOfThisRuntime {
    midi_devices: Mutex<MidiDevicesHeardWhileWanted>,
    osc: tokio::sync::Mutex<OscListening>,
    remote_events: tokio::sync::Mutex<RemoteEvents>,
    moves_heard: MovesHeard,
    /// Taken by what applies the moves, once.
    heard_by_the_bindings: Mutex<Option<mpsc::Receiver<HeardByTheBindings>>>,
    local_api_stopping_token: CancellationToken,
}

impl ExternalControlsOfThisRuntime {
    /// Listening for nothing yet.
    pub(crate) fn new(
        kept_at: WhereExternalControlsAreKept,
        local_api_stopping_token: CancellationToken,
    ) -> Arc<Self> {
        let (tells_the_bindings, heard_by_the_bindings) = mpsc::channel();
        Arc::new(Self {
            moves_heard: MovesHeard {
                controls_being_learned: Arc::default(),
                tells_the_bindings,
                moves_waiting: Arc::default(),
            },
            heard_by_the_bindings: Mutex::new(Some(heard_by_the_bindings)),
            midi_devices: Mutex::default(),
            osc: tokio::sync::Mutex::new(OscListening::kept_at(kept_at.osc_listening)),
            remote_events: tokio::sync::Mutex::new(RemoteEvents::kept_at(kept_at.remote_events)),
            local_api_stopping_token,
        })
    }

    /// Take `moved`, whatever it came from, to each learn waiting for a control and to what it is
    /// bound to, in the project `in_project` alone or in every open one.
    pub(crate) fn take_a_move(&self, moved: ExternalControlMove, in_project: Option<Uuid>) {
        self.moves_heard.take(moved, in_project);
    }

    /// Move the inputs of every open project as its bindings say, until the runtime stops.
    pub(crate) fn move_the_inputs_bound_in(
        self: &Arc<Self>,
        operations_on_the_loaded_projects: &Arc<dyn OperationsOnTheProjectsLoadedInThisRuntime>,
        project_repositories: &Arc<ProjectRepositoriesOpenInThisRuntime>,
        async_runtime: &tokio::runtime::Handle,
    ) -> std::io::Result<()> {
        let Some(heard) = self.heard_by_the_bindings.lock().take() else {
            return Ok(());
        };
        let moves_the_inputs = WhatMovesTheBoundInputs {
            heard,
            tells: self.moves_heard.tells_the_bindings.clone(),
            moves_waiting: Arc::clone(&self.moves_heard.moves_waiting),
            local_api_stopping_token: self.local_api_stopping_token.clone(),
            external_controls: Arc::downgrade(self),
            bindings: BindingsOfTheOpenProjects::default(),
            operations_on_the_loaded_projects: Arc::downgrade(operations_on_the_loaded_projects),
            project_repositories: Arc::downgrade(project_repositories),
            async_runtime: async_runtime.clone(),
        };
        std::thread::Builder::new()
            .name("external-controls".to_owned())
            .spawn(move || moves_the_inputs.run())?;
        async_runtime.spawn(tell_the_bindings_of_each_project_change(
            self.moves_heard.clone(),
            operations_on_the_loaded_projects.listen_for_each_project_action_change(),
            project_repositories.subscribe_to_the_change_feed(),
            self.local_api_stopping_token.clone(),
        ));
        Ok(())
    }

    /// Take up what the project `project` saves now.
    pub(crate) fn read_the_bindings_of(&self, project: Uuid) {
        self.moves_heard
            .tell_the_bindings(HeardByTheBindings::TheProjectFileChanged(project));
    }

    /// Why the input of each binding of the project `project` does not follow its control, by the
    /// binding's UUID, `None` where it does; empty for a project that is not open.
    pub(crate) async fn why_each_input_does_not_follow(
        &self,
        project: Uuid,
    ) -> HashMap<Uuid, Option<String>> {
        if self.heard_by_the_bindings.lock().is_some() {
            return HashMap::new();
        }
        let (answer, answered) = oneshot::channel();
        self.moves_heard
            .tell_the_bindings(HeardByTheBindings::AskedWhyEachInputDoesNotFollow {
                project,
                answer,
            });
        answered.await.unwrap_or_default()
    }

    fn send_to_a_midi_device(&self, device: &str, message: MidiMessageBytes) {
        if let Some(open) = &self.midi_devices.lock().open {
            open.send(device, message);
        }
    }

    /// Listen for OSC messages if the runtime was left doing so.
    pub(crate) async fn listen_for_osc_as_it_was_left(self: &Arc<Self>) {
        let mut osc = self.osc.lock().await;
        osc.listen_as_it_was_left(self).await;
    }

    /// Whether and where OSC messages are listened for now.
    pub(crate) async fn osc_listening(&self) -> OscListeningOnTheWire {
        self.osc.lock().await.on_the_wire()
    }

    /// Listen for OSC messages as `asked`, from now on and when the runtime starts again. Refused,
    /// it is left as it was.
    pub(crate) async fn set_osc_listening(
        self: &Arc<Self>,
        asked: OscListeningAsked,
    ) -> Result<OscListeningOnTheWire, OscNotListenedFor> {
        let mut osc = self.osc.lock().await;
        osc.change_to(asked, self).await?;
        Ok(osc.on_the_wire())
    }

    /// Take the events of each project left taking them.
    pub(crate) async fn take_remote_events_as_it_was_left(self: &Arc<Self>) {
        let mut remote_events = self.remote_events.lock().await;
        remote_events.take_them_as_it_was_left(self).await;
    }

    /// Whether and where the events of `project` are taken from other programs now.
    pub(crate) async fn remote_events_of(&self, project: Uuid) -> RemoteEventsOnTheWire {
        self.remote_events.lock().await.on_the_wire(project)
    }

    /// Take the events of `project`, at `project_directory`, as `asked`, from now on and when the
    /// runtime starts again. Refused, everything is left as it was.
    pub(crate) async fn turn_remote_events_on(
        self: &Arc<Self>,
        project: Uuid,
        project_directory: PathBuf,
        asked: RemoteEventsAsked,
    ) -> Result<SetRemoteEventsToolResult, RemoteEventsNotTaken> {
        let mut remote_events = self.remote_events.lock().await;
        remote_events
            .turn_on(project, project_directory, asked, self)
            .await
    }

    /// Take no event of `project` from now on. Refused, it is off for this run alone.
    pub(crate) async fn turn_remote_events_off(
        self: &Arc<Self>,
        project: Uuid,
    ) -> Result<SetRemoteEventsToolResult, RemoteEventsNotTaken> {
        self.remote_events
            .lock()
            .await
            .turn_off(project, self)
            .await
    }

    /// The project that takes remote events and was at `project_directory` as it was turned on.
    pub(crate) async fn the_project_of_remote_events_at(
        &self,
        project_directory: &Path,
    ) -> Option<Uuid> {
        self.remote_events
            .lock()
            .await
            .the_project_last_at(project_directory)
    }

    /// Whether the project `project` joins the event `name` to anything, as all heard before
    /// leaves it, or a learn of that project waits for a control, which an event is too.
    async fn whether_an_event_is_listened_for(
        &self,
        project: Uuid,
        name: String,
    ) -> WhetherAnEventIsListenedFor {
        if self.heard_by_the_bindings.lock().is_some() {
            return WhetherAnEventIsListenedFor::TheProjectIsNotOpen;
        }
        let (answer, answered) = oneshot::channel();
        self.moves_heard
            .tell_the_bindings(HeardByTheBindings::AskedWhetherAnEventIsListenedFor {
                project,
                name,
                answer,
            });
        match answered.await {
            Ok(WhetherAnEventIsListenedFor::No)
                if self
                    .moves_heard
                    .controls_being_learned
                    .is_one_waiting_in(project) =>
            {
                WhetherAnEventIsListenedFor::Yes
            }
            Ok(whether) => whether,
            Err(_) => WhetherAnEventIsListenedFor::TheProjectIsNotOpen,
        }
    }

    /// The first control moved or pressed on purpose within `at_most`, whichever way it arrives, a
    /// key or an event only from `in_project` when it names one.
    pub(crate) async fn learn_a_control(
        self: &Arc<Self>,
        in_project: Option<Uuid>,
        at_most: Duration,
    ) -> LearnExternalControlToolResult {
        let mut learned = self
            .moves_heard
            .controls_being_learned
            .learn_one(in_project);
        let opens_the_devices = Arc::clone(self);
        let _midi_wanted = tokio::task::spawn_blocking(move || opens_the_devices.want_midi_heard())
            .await
            .unwrap_or_else(|panicked| std::panic::resume_unwind(panicked.into_panic()))
            .inspect_err(|no_midi| tracing::debug!("No MIDI control can be learned: {no_midi}"));
        let learned = tokio::select! {
            learned = learned.learned() => learned,
            () = tokio::time::sleep(at_most) => None,
            () = self.local_api_stopping_token.cancelled() => None,
        };
        learned.unwrap_or(LearnExternalControlToolResult {
            control: None,
            acted_as_a_button: false,
            sent: None,
        })
    }

    /// Hear the MIDI devices until the answer is dropped, which closes them once nothing else
    /// wants them. It waits on the system to open them.
    fn want_midi_heard(self: Arc<Self>) -> Result<MidiDevicesWantedHeard, MidiDevicesUnavailable> {
        let mut midi_devices = self.midi_devices.lock();
        if midi_devices.open.is_none() {
            // Not this service itself, which would then wait on its own thread to close.
            let moves_heard = self.moves_heard.clone();
            midi_devices.open = Some(MidiDevicesOpen::open(move |heard| match heard {
                HeardOfTheMidiDevices::Moved(moved) => moves_heard.take(moved, None),
                HeardOfTheMidiDevices::TheDevicesChanged { unplugged } => {
                    moves_heard
                        .tell_the_bindings(HeardByTheBindings::TheMidiDevicesChanged { unplugged });
                }
            })?);
        }
        midi_devices.wanted_by += 1;
        drop(midi_devices);
        Ok(MidiDevicesWantedHeard(Some(self)))
    }

    fn want_midi_heard_no_longer(&self) {
        let mut midi_devices = self.midi_devices.lock();
        midi_devices.wanted_by -= 1;
        if midi_devices.wanted_by == 0 {
            // Under the lock, so nothing opens a device this has yet to let go.
            drop(midi_devices.open.take());
        }
    }
}

/// Tell the bindings of each project opened, closed or changed on disk or by an edit.
async fn tell_the_bindings_of_each_project_change(
    moves_heard: MovesHeard,
    mut project_actions: broadcast::Receiver<String>,
    mut project_changes: broadcast::Receiver<ProjectChangeFeedAnnouncement>,
    local_api_stopping_token: CancellationToken,
) {
    moves_heard.tell_the_bindings(HeardByTheBindings::TheOpenProjectsChanged);
    loop {
        let heard = tokio::select! {
            () = local_api_stopping_token.cancelled() => break,
            action = project_actions.recv() => match action {
                Err(broadcast::error::RecvError::Closed) => break,
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {
                    HeardByTheBindings::TheOpenProjectsChanged
                }
            },
            change = project_changes.recv() => match change {
                Err(broadcast::error::RecvError::Closed) => break,
                Ok(change) => HeardByTheBindings::TheProjectFileChanged(change.project),
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    HeardByTheBindings::EveryProjectFileMayHaveChanged
                }
            },
        };
        moves_heard.tell_the_bindings(heard);
    }
    moves_heard.tell_the_bindings(HeardByTheBindings::TheRuntimeStops);
}

/// The MIDI devices heard for as long as this is held.
struct MidiDevicesWantedHeard(Option<Arc<ExternalControlsOfThisRuntime>>);

impl Drop for MidiDevicesWantedHeard {
    fn drop(&mut self) {
        if let Some(external_controls) = self.0.take() {
            // Closing waits on the system.
            let close = move || external_controls.want_midi_heard_no_longer();
            match tokio::runtime::Handle::try_current() {
                Ok(async_runtime) => {
                    async_runtime.spawn_blocking(close);
                }
                Err(_) => close(),
            }
        }
    }
}
