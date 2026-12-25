// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The thread that serves a stream's device, and what it does when that device goes away or
//! stops being the system default.

use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use streamlib_runtime_client_contract::windows_event::{
    create_an_event_signaled_until_reset, reset_the_event, signal_the_event,
};
use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::System::Threading::WaitForMultipleObjects;

use crate::core::context::{
    AudioDeviceStreamRequest, AudioStreamFormat, DeviceStreamFailureReason,
    DeviceStreamFailureRecorder, DeviceStreamLivenessReport,
};
use crate::core::error::WhyTheDeviceRefused;
use crate::core::execution::ThreadPriority;
use crate::core::{Error, Result};
use crate::windows::thread_priority::apply_thread_priority;

use super::audio_endpoint_change_listener::SystemDefaultDeviceListener;
use super::audio_endpoints::{DeviceAStreamOpens, WindowsAudioEndpoints, flow_of};
use super::opened_audio_client::{FormatToOpenIn, OpenedAudioClient};
use super::{WasapiRefusal, WasapiStreamDirection, WhyWasapiRefused};

/// How long the thread waits for a period before it asks whether the device is still there.
const LONGEST_WAIT_FOR_A_PERIOD: Duration = Duration::from_millis(200);

/// A device that let this much time pass without a sample has stopped rather than slowed.
const LONGEST_SILENCE_OF_A_LIVE_DEVICE: Duration = Duration::from_secs(5);

/// How long a stream whose device went away looks for it, or for the next default, before it
/// ends. Windows names the new default a moment after it takes the old one away.
const HOW_LONG_A_LOST_DEVICE_IS_LOOKED_FOR: Duration = Duration::from_secs(3);

const BETWEEN_TWO_LOOKS_FOR_A_LOST_DEVICE: Duration = Duration::from_millis(100);

/// Moves samples between a client and the hand-off a stream's owner installed.
pub(super) trait MovesSamplesThroughAHandOff: Send + 'static {
    /// Move what the device has ready or has room for, and say whether anything moved.
    fn move_what_is_ready(&mut self, client: &OpenedAudioClient) -> windows::core::Result<bool>;
}

/// One stream's device, its thread while it runs, and its report.
pub(super) struct WasapiStream {
    endpoints: Arc<WindowsAudioEndpoints>,
    direction: WasapiStreamDirection,
    device: DeviceAStreamOpens,
    pub(super) stream_format: AudioStreamFormat,
    pub(super) period_sample_count: u32,
    /// Open while the stream is stopped, and gone where its device was lost.
    stopped_client: Option<OpenedAudioClient>,
    running: Option<RunningStreamThread>,
    /// Signaled each time the system default moves, where the stream follows it.
    the_default_moved: Arc<OwnedHandle>,
    _default_device_listener: Option<SystemDefaultDeviceListener>,
    failure_recorder: DeviceStreamFailureRecorder,
    pub(super) liveness_report: DeviceStreamLivenessReport,
}

struct RunningStreamThread {
    stop_requested: Arc<OwnedHandle>,
    thread: JoinHandle<Option<OpenedAudioClient>>,
}

impl WasapiStream {
    pub(super) fn open(
        endpoints: &Arc<WindowsAudioEndpoints>,
        direction: WasapiStreamDirection,
        request: &AudioDeviceStreamRequest,
    ) -> Result<Self> {
        let device = DeviceAStreamOpens::of_the_request(request.device_id.as_deref());
        let the_default_moved = Arc::new(create_an_event_signaled_until_reset()?);
        // Listening before the default is looked up, so no move falls between the two.
        let default_device_listener = match device {
            DeviceAStreamOpens::Named(_) => None,
            DeviceAStreamOpens::TheSystemDefault => SystemDefaultDeviceListener::listen(
                endpoints,
                flow_of(direction),
                Arc::clone(&the_default_moved),
            )
            .inspect_err(|error| {
                tracing::warn!(
                    %error,
                    "WASAPI audio arm: could not listen for the default device; the stream stays \
                     on this device when the default changes"
                );
            })
            .ok(),
        };
        let client = OpenedAudioClient::open(
            endpoints,
            &device,
            direction,
            FormatToOpenIn::Requested(request.requested_format),
        )?;
        let (failure_recorder, liveness_report) =
            DeviceStreamFailureRecorder::recording_into_a_new_report();
        Ok(Self {
            endpoints: Arc::clone(endpoints),
            direction,
            device,
            stream_format: client.stream_format,
            period_sample_count: client.period_sample_count,
            stopped_client: Some(client),
            running: None,
            the_default_moved,
            _default_device_listener: default_device_listener,
            failure_recorder,
            liveness_report,
        })
    }

    pub(super) fn start(&mut self, moves_samples: impl MovesSamplesThroughAHandOff) -> Result<()> {
        self.stop()?;
        let client = match self.stopped_client.take() {
            Some(client) => client,
            None => OpenedAudioClient::open(
                &self.endpoints,
                &self.device,
                self.direction,
                FormatToOpenIn::TheStreamsOwn(self.stream_format),
            )?,
        };
        let stop_requested = Arc::new(create_an_event_signaled_until_reset()?);
        let serving = ServingADevice {
            endpoints: Arc::clone(&self.endpoints),
            direction: self.direction,
            device: self.device.clone(),
            stream_format: self.stream_format,
            stop_requested: Arc::clone(&stop_requested),
            the_default_moved: Arc::clone(&self.the_default_moved),
        };
        let failure_recorder = self.failure_recorder.clone();
        let thread = std::thread::Builder::new()
            .name(format!("streamlib-wasapi-{}", self.direction.as_word()))
            .spawn(
                crate::core::logging::carrying_this_threads_project_log_route_entry(move || {
                    serve_until_the_stream_ends(serving, client, moves_samples, &failure_recorder)
                }),
            )?;
        self.running = Some(RunningStreamThread {
            stop_requested,
            thread,
        });
        Ok(())
    }

    /// Stop the thread, which drops the hand-off before this returns.
    pub(super) fn stop(&mut self) -> Result<()> {
        let Some(running) = self.running.take() else {
            return Ok(());
        };
        signal_the_event(&running.stop_requested)?;
        self.stopped_client = running.thread.join().map_err(|_| {
            Error::Runtime(format!(
                "the WASAPI {} thread panicked",
                self.direction.as_word()
            ))
        })?;
        Ok(())
    }
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        if let Err(refusal) = self.stop() {
            tracing::warn!(
                direction = self.direction.as_word(),
                %refusal,
                "WASAPI stream did not stop cleanly on drop"
            );
        }
    }
}

/// What the thread needs to serve a stream's device and to find another.
struct ServingADevice {
    endpoints: Arc<WindowsAudioEndpoints>,
    direction: WasapiStreamDirection,
    device: DeviceAStreamOpens,
    stream_format: AudioStreamFormat,
    stop_requested: Arc<OwnedHandle>,
    the_default_moved: Arc<OwnedHandle>,
}

/// Why a client stopped being served.
enum WhyAClientIsLeft {
    TheStreamWasStopped,
    TheDefaultMoved,
    /// Windows refused a call, as it does once a device is unplugged or changes format.
    WindowsRefused(windows::core::Error),
    TheDeviceWentQuiet,
}

/// Serve the stream's device, moving to another where it follows the default, until it is stopped
/// or no device is left. Gives back the client a restart may go on with.
fn serve_until_the_stream_ends(
    serving: ServingADevice,
    client: OpenedAudioClient,
    mut moves_samples: impl MovesSamplesThroughAHandOff,
    failure_recorder: &DeviceStreamFailureRecorder,
) -> Option<OpenedAudioClient> {
    if let Err(refusal) = apply_thread_priority(ThreadPriority::RealTime) {
        tracing::debug!(%refusal, "the WASAPI thread runs at normal priority");
    }
    let served = std::panic::catch_unwind(AssertUnwindSafe(|| {
        serving.serve(client, &mut moves_samples)
    }));
    match served {
        Ok(Ok(client)) => Some(client),
        Ok(Err(reason)) => {
            tracing::warn!(
                direction = serving.direction.as_word(),
                %reason,
                "the WASAPI stream stopped serving its device"
            );
            failure_recorder.record_the_failure_that_ended_the_stream(reason);
            None
        }
        Err(panic) => {
            failure_recorder.record_the_failure_that_ended_the_stream(
                DeviceStreamFailureReason::of_a_failure_of_the_arm(format!(
                    "the WASAPI {} hand-off panicked",
                    serving.direction.as_word()
                )),
            );
            std::panic::resume_unwind(panic)
        }
    }
}

impl ServingADevice {
    fn serve(
        &self,
        mut client: OpenedAudioClient,
        moves_samples: &mut impl MovesSamplesThroughAHandOff,
    ) -> std::result::Result<OpenedAudioClient, DeviceStreamFailureReason> {
        loop {
            let why_left = self.serve_one_client(&client, moves_samples);
            client.stop();
            let what_happened = match why_left {
                WhyAClientIsLeft::TheStreamWasStopped => return Ok(client),
                WhyAClientIsLeft::TheDefaultMoved => "the default device moved".to_owned(),
                WhyAClientIsLeft::WindowsRefused(error) => error.to_string(),
                WhyAClientIsLeft::TheDeviceWentQuiet => {
                    return Err(DeviceStreamFailureReason::of_its_device(
                        WhyTheDeviceRefused::Missing,
                        format!(
                            "the audio {} device '{}' moved no sample for {} s",
                            self.direction.as_word(),
                            client.endpoint_name,
                            LONGEST_SILENCE_OF_A_LIVE_DEVICE.as_secs()
                        ),
                    ));
                }
            };
            let left_device_name = client.endpoint_name.clone();
            // Closed first, because a device may refuse a second client.
            drop(client);
            client = match self.find_the_device_again()? {
                Some(found) => found,
                None => {
                    return Err(DeviceStreamFailureReason::of_its_device(
                        WhyTheDeviceRefused::Missing,
                        format!("'{left_device_name}' went away as the stream was stopped"),
                    ));
                }
            };
            tracing::info!(
                direction = self.direction.as_word(),
                from = %left_device_name,
                to = %client.endpoint_name,
                %what_happened,
                "the WASAPI stream opened its device again"
            );
        }
    }

    fn serve_one_client(
        &self,
        client: &OpenedAudioClient,
        moves_samples: &mut impl MovesSamplesThroughAHandOff,
    ) -> WhyAClientIsLeft {
        // Playback fills its buffer before it starts, so the device never begins on nothing.
        if self.direction == WasapiStreamDirection::Playback
            && let Err(error) = moves_samples.move_what_is_ready(client)
        {
            return WhyAClientIsLeft::WindowsRefused(error);
        }
        if let Err(error) = client.start() {
            return WhyAClientIsLeft::WindowsRefused(error);
        }
        let mut last_sample_moved_at = Instant::now();
        loop {
            match self.wait_for_the_next_wake(client) {
                Ok(Wake::TheStreamWasStopped) => return WhyAClientIsLeft::TheStreamWasStopped,
                Ok(Wake::TheDefaultMoved) => {
                    if self.another_device_is_the_default(&client.endpoint_id) {
                        return WhyAClientIsLeft::TheDefaultMoved;
                    }
                }
                Ok(Wake::APeriodPassedOrTimeRanOut) => {}
                Err(error) => return WhyAClientIsLeft::WindowsRefused(error),
            }
            let moved = client
                .keep_the_captured_output_awake()
                .and_then(|()| client.buffered_sample_count())
                .and_then(|_| moves_samples.move_what_is_ready(client));
            match moved {
                Ok(true) => last_sample_moved_at = Instant::now(),
                // A quiet output may leave its monitor nothing to deliver.
                Ok(false) if client.captures_an_output => {}
                Ok(false) if last_sample_moved_at.elapsed() >= LONGEST_SILENCE_OF_A_LIVE_DEVICE => {
                    return WhyAClientIsLeft::TheDeviceWentQuiet;
                }
                Ok(false) => {}
                Err(error) => return WhyAClientIsLeft::WindowsRefused(error),
            }
        }
    }

    fn another_device_is_the_default(&self, bound_endpoint_id: &str) -> bool {
        self.device == DeviceAStreamOpens::TheSystemDefault
            && self
                .endpoints
                .default_device_id(flow_of(self.direction))
                .is_some_and(|default_id| default_id != bound_endpoint_id)
    }

    /// Open the stream's device again in the stream's own format, or `None` once the stream is
    /// stopped.
    fn find_the_device_again(
        &self,
    ) -> std::result::Result<Option<OpenedAudioClient>, DeviceStreamFailureReason> {
        let looking_since = Instant::now();
        loop {
            let refusal = match OpenedAudioClient::open(
                &self.endpoints,
                &self.device,
                self.direction,
                FormatToOpenIn::TheStreamsOwn(self.stream_format),
            ) {
                Ok(client) => return Ok(Some(client)),
                Err(refusal) => refusal,
            };
            if a_longer_look_changes_nothing(&refusal)
                || looking_since.elapsed() >= HOW_LONG_A_LOST_DEVICE_IS_LOOKED_FOR
            {
                return Err(the_reason_a_stream_ends_for(refusal));
            }
            if wait_for_any_of(&[&self.stop_requested], BETWEEN_TWO_LOOKS_FOR_A_LOST_DEVICE)
                .is_ok_and(|signaled| signaled.is_some())
            {
                return Ok(None);
            }
        }
    }

    fn wait_for_the_next_wake(&self, client: &OpenedAudioClient) -> windows::core::Result<Wake> {
        let signaled = wait_for_any_of(
            &[
                &self.stop_requested,
                &self.the_default_moved,
                &client.a_period_passed,
            ],
            LONGEST_WAIT_FOR_A_PERIOD,
        )?;
        Ok(match signaled {
            Some(0) => Wake::TheStreamWasStopped,
            // Each is reset before the state behind it is read, so no later signal is lost.
            Some(1) => {
                reset_the_event(&self.the_default_moved)?;
                Wake::TheDefaultMoved
            }
            Some(_) => {
                reset_the_event(&client.a_period_passed)?;
                Wake::APeriodPassedOrTimeRanOut
            }
            None => Wake::APeriodPassedOrTimeRanOut,
        })
    }
}

enum Wake {
    TheStreamWasStopped,
    TheDefaultMoved,
    APeriodPassedOrTimeRanOut,
}

/// Access a person took back does not return by waiting for it.
pub(super) fn a_longer_look_changes_nothing(refusal: &WasapiRefusal) -> bool {
    refusal.why == WhyWasapiRefused::TheDevice(WhyTheDeviceRefused::NotPermitted)
}

pub(super) fn the_reason_a_stream_ends_for(refusal: WasapiRefusal) -> DeviceStreamFailureReason {
    match refusal.why {
        WhyWasapiRefused::TheDevice(why) => {
            DeviceStreamFailureReason::of_its_device(why, refusal.words)
        }
        WhyWasapiRefused::TheRequest | WhyWasapiRefused::AnotherReason => {
            DeviceStreamFailureReason::of_its_device(WhyTheDeviceRefused::Missing, refusal.words)
        }
    }
}

/// Wait until one of `events` is signaled, and say which: the first in the list where several
/// are, `None` where `timeout` passed.
fn wait_for_any_of(
    events: &[&OwnedHandle],
    timeout: Duration,
) -> windows::core::Result<Option<usize>> {
    const ANY_ONE_OF_THEM: i32 = 0;
    let handles: Vec<_> = events.iter().map(|event| event.as_raw_handle()).collect();
    // SAFETY: the array and the events it names outlive the call.
    let waited = unsafe {
        WaitForMultipleObjects(
            handles.len() as u32,
            handles.as_ptr(),
            ANY_ONE_OF_THEM,
            timeout.as_millis() as u32,
        )
    };
    match waited {
        WAIT_TIMEOUT => Ok(None),
        WAIT_FAILED => Err(windows::core::Error::from_thread()),
        signaled => Ok(Some((signaled - WAIT_OBJECT_0) as usize)),
    }
}
