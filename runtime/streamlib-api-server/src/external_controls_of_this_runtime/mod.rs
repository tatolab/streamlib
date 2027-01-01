// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one service that hears what a person moves or presses outside a project, whichever way it
//! arrives: this machine's MIDI devices, and the OSC messages sent to the port a person turned on.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use streamlib_external_control_devices::{
    ExternalControlMove, HeardOfTheMidiDevices, MidiDevicesOpen, MidiDevicesUnavailable,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    LearnExternalControlToolResult, OscListeningOnTheWire,
};
use tokio_util::sync::CancellationToken;

mod control_learned;
mod osc_listening;
#[cfg(test)]
mod tests;

use control_learned::ControlsBeingLearned;
pub(crate) use osc_listening::OscListeningAsked;
use osc_listening::{OscListening, OscNotListenedFor};

/// Why no control can be learned.
#[derive(Debug, thiserror::Error)]
#[error(
    "no control can be heard: OSC messages are not listened for, and no MIDI device can be read: {0}"
)]
pub(crate) struct NoControlCanBeHeard(MidiDevicesUnavailable);

/// The MIDI devices, open only while something wants them heard, since on Windows an open device
/// is kept from every other program.
#[derive(Default)]
struct MidiDevicesHeardWhileWanted {
    open: Option<MidiDevicesOpen>,
    wanted_by: usize,
}

/// What hears every external control for this runtime.
pub(crate) struct ExternalControlsOfThisRuntime {
    controls_being_learned: Arc<ControlsBeingLearned>,
    midi_devices: Mutex<MidiDevicesHeardWhileWanted>,
    osc: tokio::sync::Mutex<OscListening>,
    local_api_stopping_token: CancellationToken,
}

impl ExternalControlsOfThisRuntime {
    /// Listening for nothing yet. Whether OSC is listened for is kept in the file at
    /// `osc_listening_kept_at`, or for this run alone when there is none.
    pub(crate) fn new(
        osc_listening_kept_at: Option<PathBuf>,
        local_api_stopping_token: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            controls_being_learned: Arc::default(),
            midi_devices: Mutex::default(),
            osc: tokio::sync::Mutex::new(OscListening::kept_at(osc_listening_kept_at)),
            local_api_stopping_token,
        })
    }

    /// Take `moved`, whatever it came from, to all that waits for a control.
    pub(crate) fn take_a_move(&self, moved: &ExternalControlMove) {
        self.controls_being_learned.take_a_move(moved);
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

    /// The first control moved or pressed on purpose within `at_most`.
    pub(crate) async fn learn_a_control(
        self: &Arc<Self>,
        at_most: Duration,
    ) -> Result<LearnExternalControlToolResult, NoControlCanBeHeard> {
        let mut learned = self.controls_being_learned.learn_one();
        let opens_the_devices = Arc::clone(self);
        let midi_wanted = tokio::task::spawn_blocking(move || opens_the_devices.want_midi_heard())
            .await
            .unwrap_or_else(|panicked| std::panic::resume_unwind(panicked.into_panic()));
        if let Err(no_midi) = &midi_wanted
            && !self.osc.lock().await.is_listening()
        {
            return Err(NoControlCanBeHeard(no_midi.clone()));
        }
        let learned = tokio::select! {
            learned = learned.learned() => learned,
            () = tokio::time::sleep(at_most) => None,
            () = self.local_api_stopping_token.cancelled() => None,
        };
        Ok(learned.unwrap_or(LearnExternalControlToolResult {
            control: None,
            acted_as_a_button: false,
            sent: None,
        }))
    }

    /// Hear the MIDI devices until the answer is dropped, which closes them once nothing else
    /// wants them. It waits on the system to open them.
    fn want_midi_heard(self: Arc<Self>) -> Result<MidiDevicesWantedHeard, MidiDevicesUnavailable> {
        let mut midi_devices = self.midi_devices.lock();
        if midi_devices.open.is_none() {
            // Not this service itself, which would then wait on its own thread to close.
            let controls_being_learned = Arc::clone(&self.controls_being_learned);
            midi_devices.open = Some(MidiDevicesOpen::open(move |heard| match heard {
                HeardOfTheMidiDevices::Moved(moved) => controls_being_learned.take_a_move(&moved),
                HeardOfTheMidiDevices::TheDevicesChanged => {}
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

/// The MIDI devices heard for as long as this is held.
struct MidiDevicesWantedHeard(Option<Arc<ExternalControlsOfThisRuntime>>);

impl Drop for MidiDevicesWantedHeard {
    fn drop(&mut self) {
        if let Some(external_controls) = self.0.take() {
            // Closing waits on the system.
            tokio::task::spawn_blocking(move || external_controls.want_midi_heard_no_longer());
        }
    }
}
