// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The table's audio playback verbs: playback streams the engine's audio
//! device backend opens in this helper for one node's native code, in the
//! format the module plays, asking the module's callback to fill each device
//! buffer on the backend's own device thread.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use streamlib::sdk::context::{
    AudioBlockRequestedByDevice, AudioDeviceStreamRequest, AudioPlaybackStream, AudioStreamFormat,
    CaptureDeviceAccessPrompting, DeviceStreamLivenessReport, RequestedAudioStreamFormat,
    SharedAudioClock, open_playback_stream_in_requested_format,
    platform_audio_clock_for_one_stream, probe_audio_device_backend,
};
use streamlib::sdk::error::Error;
use streamlib_scope::CallTooSlowForAFrame;
use tatolab_module_sdk::module_host_table_abi::{
    MODULE_HOST_TABLE_STATUS_OK, ModuleHostTableAudioBlockRequestedByDevice,
    ModuleHostTableAudioBlockRequestedByDeviceCallback, ModuleHostTableAudioPlaybackStreamRequest,
    ModuleHostTableAudioStreamHandle, ModuleHostTableErrorMessage,
    ModuleHostTableOpenedAudioPlaybackStream, ModuleHostTableStatus,
};

use super::audio_capture_streams::{
    locked, module_host_table_audio_stream_format_of, requested_audio_stream_format_of,
};
use super::audio_stream_on_a_device::{
    AudioStreamOnADevice, refusal_of_a_project_taken_over, take_the_device_over_from,
    the_liveness_of_an_audio_stream,
};
use super::sound_lost_by_a_device::{SoundLostByADevice, TIMES_THE_SPEAKER_LOST_SOUND};
use super::{node_host_of, refuse, refuse_as_the_engine_refused, refused_while_a_frame_runs};

/// The playback streams one node's native code opened, by handle.
#[derive(Default)]
pub(super) struct AudioPlaybackStreamsOpenedForOneNode {
    /// Slot `n` is handle `n + 1`; a closed slot stays empty, so a stale handle
    /// names nothing rather than a later stream.
    opened_projects: Mutex<Vec<Option<Arc<AudioPlaybackStreamOpenedForAModule>>>>,
}

pub(super) struct AudioPlaybackStreamOpenedForAModule {
    playback_stream: AudioStreamOnADevice<dyn AudioPlaybackStream>,
    liveness_report: DeviceStreamLivenessReport,
    /// Paces the null backend's requests; the stream's own, so closing it
    /// stops a clock nothing else ticks on.
    deviceless_pacing_clock: SharedAudioClock,
}

/// The module's callback and the context it asked to be called with.
#[derive(Clone, Copy)]
struct ModuleAudioBlockRequestedByDeviceCallback {
    fill_callback: ModuleHostTableAudioBlockRequestedByDeviceCallback,
    callback_context: *mut c_void,
}

// SAFETY: the table's contract is that a module's fill callback is called on
// the host's device thread with the context the module handed over.
unsafe impl Send for ModuleAudioBlockRequestedByDeviceCallback {}
unsafe impl Sync for ModuleAudioBlockRequestedByDeviceCallback {}

impl ModuleAudioBlockRequestedByDeviceCallback {
    fn ask_to_fill(&self, requested: AudioBlockRequestedByDevice<'_>) {
        let requested_block = ModuleHostTableAudioBlockRequestedByDevice {
            interleaved_sample_bytes_to_fill: requested
                .interleaved_sample_bytes_to_fill
                .as_mut_ptr(),
            interleaved_sample_byte_count: requested.interleaved_sample_bytes_to_fill.len(),
            sample_count: requested.sample_count,
            reserved: 0,
        };
        // SAFETY: the module installed this callback for this context, and
        // the device's buffer is live and borrowed by nothing else for the call.
        unsafe { (self.fill_callback)(self.callback_context, &requested_block) };
    }
}

impl AudioPlaybackStreamsOpenedForOneNode {
    /// Open a playback stream on `device_id`, the default device's being `None`, after taking
    /// the device over from a stream this node has open on it.
    pub(super) fn open(
        &self,
        node_id: &str,
        device_id: Option<String>,
        requested_stream_format: RequestedAudioStreamFormat,
    ) -> Result<
        (
            ModuleHostTableAudioStreamHandle,
            AudioStreamFormat,
            Option<u32>,
        ),
        Error,
    > {
        take_the_device_over_from(
            &self.opened_projects,
            device_id.as_deref(),
            |opened| &opened.playback_stream,
            stop_requesting_and_log_a_failure,
        );
        let audio_device_backend = probe_audio_device_backend();
        let deviceless_pacing_clock = platform_audio_clock_for_one_stream();
        let playback_stream = open_playback_stream_in_requested_format(
            audio_device_backend.as_ref(),
            &AudioDeviceStreamRequest {
                device_id: device_id.clone(),
                deviceless_pacing_clock: Arc::clone(&deviceless_pacing_clock),
                capture_device_access_prompting:
                    CaptureDeviceAccessPrompting::RefuseWhatWasNeverAskedFor,
                requested_format: requested_stream_format,
            },
        )?;
        let stream_format = playback_stream.stream_format();
        let device_period_in_per_channel_samples =
            playback_stream.device_period_in_per_channel_samples();
        tracing::info!(
            node_id,
            audio_backend = audio_device_backend.backend_name(),
            device_id = device_id.as_deref().unwrap_or("<default>"),
            sample_rate = stream_format.sample_rate,
            channels = stream_format.channels,
            sample_format = ?stream_format.sample_format,
            device_period_in_per_channel_samples,
            "a module opened an audio playback stream"
        );
        let opened_project = Arc::new(AudioPlaybackStreamOpenedForAModule {
            liveness_report: playback_stream.liveness_report(),
            playback_stream: AudioStreamOnADevice::opened_on(device_id, playback_stream),
            deviceless_pacing_clock,
        });
        let mut opened_projects = locked(&self.opened_projects);
        opened_projects.push(Some(opened_project));
        Ok((
            ModuleHostTableAudioStreamHandle {
                value: opened_projects.len() as u64,
            },
            stream_format,
            device_period_in_per_channel_samples,
        ))
    }

    pub(super) fn opened_project(
        &self,
        stream: ModuleHostTableAudioStreamHandle,
    ) -> Result<Arc<AudioPlaybackStreamOpenedForAModule>, String> {
        usize::try_from(stream.value)
            .ok()
            .and_then(|value| value.checked_sub(1))
            .and_then(|slot| locked(&self.opened_projects).get(slot).cloned().flatten())
            .ok_or_else(|| {
                format!(
                    "audio stream handle {} names no playback stream this table has open",
                    stream.value
                )
            })
    }

    pub(super) fn close(&self, stream: ModuleHostTableAudioStreamHandle) {
        let closed_project = usize::try_from(stream.value)
            .ok()
            .and_then(|value| value.checked_sub(1))
            .and_then(|slot| {
                locked(&self.opened_projects)
                    .get_mut(slot)
                    .and_then(Option::take)
            });
        if let Some(closed_project) = closed_project {
            closed_project.stop_requesting_and_log_a_failure();
        }
    }
}

fn stop_requesting_and_log_a_failure(playback_stream: &mut (dyn AudioPlaybackStream + 'static)) {
    if let Err(stop_failure) = playback_stream.stop_requesting() {
        tracing::warn!(error = %stop_failure, "a module's audio playback stream failed to stop");
    }
}

impl AudioPlaybackStreamOpenedForAModule {
    fn stop_requesting_and_log_a_failure(&self) {
        self.playback_stream
            .while_it_holds_its_device(stop_requesting_and_log_a_failure);
    }
}

impl Drop for AudioPlaybackStreamOpenedForAModule {
    fn drop(&mut self) {
        self.stop_requesting_and_log_a_failure();
        if let Err(clock_stop_failure) = self.deviceless_pacing_clock.stop() {
            tracing::warn!(
                error = %clock_stop_failure,
                "a module's audio playback stream could not stop its pacing clock"
            );
        }
    }
}

pub(super) unsafe extern "C" fn audio_playback_stream_open(
    node_host: *mut c_void,
    request: *const ModuleHostTableAudioPlaybackStreamRequest,
    opened_project: *mut ModuleHostTableAudioStreamHandle,
    opened_playback_stream: *mut ModuleHostTableOpenedAudioPlaybackStream,
    error_message: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    // SAFETY: the SDK hands an error message live for the call, or null.
    if let Some(refused) = unsafe {
        refused_while_a_frame_runs(
            error_message,
            CallTooSlowForAFrame::OpensADevice,
            "open_audio_playback_stream",
        )
    } {
        return refused;
    }
    let node_host = unsafe { node_host_of(node_host) };
    // SAFETY: the SDK hands a request and slots live for the call, or null.
    let (Some(request), Some(opened_project), Some(opened_playback_stream)) = (unsafe {
        (
            request.as_ref(),
            opened_project.as_mut(),
            opened_playback_stream.as_mut(),
        )
    }) else {
        return unsafe {
            refuse(
                error_message,
                "an audio playback open is handed a request and slots for the stream and what it \
                 opened with",
            )
        };
    };
    // SAFETY: the SDK hands a view live for the call.
    let device_id = match unsafe { request.device_id.as_str() } {
        Ok("") => None,
        Ok(device_id) => Some(device_id.to_string()),
        Err(not_utf8) => {
            return unsafe { refuse(error_message, &format!("a device id is UTF-8: {not_utf8}")) };
        }
    };
    let requested_stream_format = match requested_audio_stream_format_of(request.requested_format) {
        Ok(requested_stream_format) => requested_stream_format,
        Err(refusal) => return unsafe { refuse(error_message, &refusal) },
    };
    match node_host.audio_playback_streams.open(
        &node_host.node_id,
        device_id,
        requested_stream_format,
    ) {
        Ok((handle, stream_format, device_period_in_per_channel_samples)) => {
            *opened_project = handle;
            *opened_playback_stream = ModuleHostTableOpenedAudioPlaybackStream {
                stream_format: module_host_table_audio_stream_format_of(stream_format),
                device_period_in_per_channel_samples: device_period_in_per_channel_samples
                    .unwrap_or(0),
            };
            MODULE_HOST_TABLE_STATUS_OK
        }
        Err(refusal) => unsafe { refuse_as_the_engine_refused(error_message, &refusal) },
    }
}

pub(super) unsafe extern "C" fn audio_playback_stream_start(
    node_host: *mut c_void,
    stream: ModuleHostTableAudioStreamHandle,
    fill_callback: ModuleHostTableAudioBlockRequestedByDeviceCallback,
    callback_context: *mut c_void,
    error_message: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    let node_host = unsafe { node_host_of(node_host) };
    let opened_project = match node_host.audio_playback_streams.opened_project(stream) {
        Ok(opened_project) => opened_project,
        Err(refusal) => return unsafe { refuse(error_message, &refusal) },
    };
    let module_callback = ModuleAudioBlockRequestedByDeviceCallback {
        fill_callback,
        callback_context,
    };
    let sound_lost_by_the_device = SoundLostByADevice::told_as(
        TIMES_THE_SPEAKER_LOST_SOUND,
        opened_project.liveness_report.clone(),
        node_host.loss_count_board_writer.clone(),
    );
    let started = opened_project
        .playback_stream
        .while_it_holds_its_device(|playback_stream| {
            // Stopped first, so the callback being replaced is never called once this
            // returns, whatever a backend does with a hand-off it replaces.
            playback_stream.stop_requesting().and_then(|()| {
                playback_stream.start_requesting_from(Box::new(move |requested| {
                    module_callback.ask_to_fill(requested);
                    sound_lost_by_the_device.tell_a_new_count();
                }))
            })
        });
    match started {
        Some(Ok(())) => MODULE_HOST_TABLE_STATUS_OK,
        Some(Err(start_failure)) => unsafe { refuse(error_message, &start_failure.to_string()) },
        None => unsafe { refuse(error_message, &refusal_of_a_project_taken_over("playback")) },
    }
}

pub(super) unsafe extern "C" fn audio_playback_stream_stop(
    node_host: *mut c_void,
    stream: ModuleHostTableAudioStreamHandle,
    error_message: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    let node_host = unsafe { node_host_of(node_host) };
    let stopped = node_host
        .audio_playback_streams
        .opened_project(stream)
        .and_then(|opened_project| {
            opened_project
                .playback_stream
                .while_it_holds_its_device(|playback_stream| playback_stream.stop_requesting())
                // A stream taken over is stopped already.
                .unwrap_or(Ok(()))
                .map_err(|stop_failure| stop_failure.to_string())
        });
    match stopped {
        Ok(()) => MODULE_HOST_TABLE_STATUS_OK,
        Err(refusal) => unsafe { refuse(error_message, &refusal) },
    }
}

pub(super) unsafe extern "C" fn audio_playback_stream_liveness(
    node_host: *mut c_void,
    stream: ModuleHostTableAudioStreamHandle,
    error_message: *mut ModuleHostTableErrorMessage,
) -> ModuleHostTableStatus {
    let node_host = unsafe { node_host_of(node_host) };
    match node_host.audio_playback_streams.opened_project(stream) {
        // SAFETY: the SDK hands a buffer live for the call, or null.
        Ok(opened_project) => unsafe {
            the_liveness_of_an_audio_stream(
                "playback",
                opened_project.playback_stream.is_taken_over(),
                opened_project
                    .liveness_report
                    .failure_that_ended_the_stream(),
                error_message,
            )
        },
        Err(refusal) => unsafe { refuse(error_message, &refusal) },
    }
}

pub(super) unsafe extern "C" fn audio_playback_stream_close(
    node_host: *mut c_void,
    stream: ModuleHostTableAudioStreamHandle,
) {
    let node_host = unsafe { node_host_of(node_host) };
    node_host.audio_playback_streams.close(stream);
}
