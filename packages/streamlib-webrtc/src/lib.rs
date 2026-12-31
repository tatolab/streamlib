// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use pyo3::buffer::PyBuffer;
use pyo3::create_exception;
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::Duration;
use tatolab_module_sdk::module_host_tracing::forward_this_modules_tracing_records_to;
use tatolab_module_sdk::{
    ModuleHost, ModuleHostCallTooSlowForAFrame, ModuleHostLogLevel, ModuleHostOutputPort,
    packets_unit_payload_descriptor,
};

pub mod error;
mod figures_of_a_connection;
pub mod h264_rtp_depacketiser;
pub mod h264_sequence_parameter_set;
mod h264_test_bitstreams;
pub mod http_signaling;
mod http_test_responder;
mod lossy_path_for_tests;
pub mod monotonic_clock;
pub mod opus_identification_header;
pub mod opus_packet;
pub mod received_media_assembly;
pub mod session_description;
pub mod transport_stack;
pub mod webrtc_peer_connection;
pub mod whep_player;
pub mod whep_session;
mod whip_publish_loopback;
pub mod whip_session;

use crate::error::WebRtcExtensionError;
use crate::figures_of_a_connection::{
    FiguresOfAPublisher, ReceivedByAPlayer, ShowingWhatAPlayerReceives,
};
use crate::whep_player::{
    ENCODED_AUDIO_OUTPUT_PORT, ENCODED_VIDEO_OUTPUT_PORT, MessageTheWhepPlayerWrites,
    WhepPlayerCommand, WhepPlayerConnectedSession, WhepPlayerLogLevel, WhepPlayerOutputPort,
    WhepPlayerOutputPorts, WhepPlayerPacketsStreamFacts, WhepPlayerSessionDialer,
    WhepPlayerStopSignal, open_an_endpoint, play_until_stopped, wait_for_a_command_unless_stopped,
};
use crate::whep_session::WhepPlayingSession;
use crate::whip_session::{PublishedMediaSet, WhipPublishingSession};

create_exception!(
    _webrtc_native,
    WhipSessionNotOpened,
    PyRuntimeError,
    "A WHIP session did not open; the session already publishing keeps publishing."
);
create_exception!(
    _webrtc_native,
    WhipSignalingFailed,
    WhipSessionNotOpened,
    "The WHIP endpoint refused the offer or did not answer it."
);
create_exception!(
    _webrtc_native,
    WhipPeerConnectionFailed,
    WhipSessionNotOpened,
    "The WHIP endpoint answered, and the peer connection to it did not come up."
);
create_exception!(
    _webrtc_native,
    WhepSessionNotOpened,
    PyRuntimeError,
    "A WHEP session did not open; the endpoint already playing keeps playing."
);
create_exception!(
    _webrtc_native,
    WhepSignalingFailed,
    WhepSessionNotOpened,
    "The WHEP endpoint refused the offer or did not answer it."
);
create_exception!(
    _webrtc_native,
    WhepPeerConnectionFailed,
    WhepSessionNotOpened,
    "The WHEP endpoint answered, and the peer connection to it did not come up."
);
create_exception!(
    _webrtc_native,
    WhepPlayerThreadEnded,
    PyRuntimeError,
    "The WHEP player's reading thread has ended, so no session opens on it."
);

/// Only the first frame of a stream, so that no two frames share a presentation
/// timestamp. Every later one advances by the gap the messages' own stamps state.
const FIRST_FRAME_NOMINAL_DURATION: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// Publishes encoded media to a WHIP endpoint.
///
/// One thread owns a session for its whole life — the helper dispatches
/// `process`, `stop` and `teardown` on one thread — and that, not the lock, is
/// what makes the lifecycle safe. The lock is taken inside `detach` in every
/// method regardless, because taking it with the GIL held while another thread
/// holds it across a detached network call is a deadlock and not a wait: the
/// detached thread cannot re-attach to release it.
#[pyclass]
struct WhipSession {
    endpoint_url: String,
    bearer_token: Option<String>,
    figures: Option<Arc<FiguresOfAPublisher>>,
    publishing: Mutex<PublishingState>,
}

/// What a node shows of every WHIP session it opens, live and in a recording: what each stream
/// sent, what its receiver lost and asked for again, and how long a round trip takes.
#[pyclass(frozen)]
struct WhipFigures {
    figures: Arc<FiguresOfAPublisher>,
}

#[pymethods]
impl WhipFigures {
    /// Show them on the node `module_host_table` belongs to.
    #[new]
    fn shown_on(module_host_table: &Bound<'_, PyAny>) -> PyResult<Self> {
        let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
        Ok(Self {
            figures: Arc::new(FiguresOfAPublisher::shown_on(module_host)),
        })
    }
}

#[derive(Default)]
struct PublishingState {
    session: Option<WhipPublishingSession>,
    previous_video_stamp_ns: Option<i64>,
}

#[pymethods]
impl WhipSession {
    /// Constructs without connecting: opening the session is what the first
    /// media frame does, so a relay round trip never runs inside `setup()`.
    #[new]
    #[pyo3(signature = (endpoint_url, bearer_token=None, figures=None))]
    fn new(
        endpoint_url: String,
        bearer_token: Option<String>,
        figures: Option<&Bound<'_, WhipFigures>>,
    ) -> Self {
        Self {
            endpoint_url,
            bearer_token,
            figures: figures.map(|figures| Arc::clone(&figures.get().figures)),
            publishing: Mutex::new(PublishingState::default()),
        }
    }

    /// Offer the media set the publisher's links settled, and set the answer;
    /// a session that does not open raises `WhipSessionNotOpened`.
    #[pyo3(signature = (*, video, audio, audio_channels=None))]
    fn connect(
        &self,
        python: Python<'_>,
        video: bool,
        audio: bool,
        audio_channels: Option<u32>,
    ) -> PyResult<()> {
        let endpoint_url = self.endpoint_url.clone();
        let bearer_token = self.bearer_token.clone();
        let figures = self.figures.clone();
        let media = PublishedMediaSet {
            video,
            audio,
            audio_channels,
        };

        python
            .detach(|| {
                let mut publishing = self.locked_state()?;
                if publishing.session.is_some() {
                    return Err(WebRtcExtensionError::Refused {
                        what: "this WHIP session is already connected".to_owned(),
                    });
                }
                publishing.session = Some(transport_stack::transport_runtime()?.block_on(
                    WhipPublishingSession::connect(endpoint_url, bearer_token, media, figures),
                )?);
                Ok(())
            })
            .map_err(|refusal| match refusal {
                WebRtcExtensionError::Refused { .. } => PyErr::from(refusal),
                WebRtcExtensionError::Signaling { .. } => {
                    WhipSignalingFailed::new_err(refusal.to_string())
                }
                not_connected => WhipPeerConnectionFailed::new_err(not_connected.to_string()),
            })
    }

    /// Send one Annex-B access unit on the RTP clock `timestamp_ns`, the
    /// envelope's stamp, places it.
    ///
    /// The RTP clock advances by the gap to the *previous* frame, because the
    /// payloader applies a sample's duration to the frame after it and a
    /// publisher cannot see the next frame without delaying this one. The
    /// stream's rate is exact and its RTP numbering trails real time by one
    /// frame, so video presents roughly one frame interval later than audio,
    /// whose duration comes from each packet's own sample count and is exact.
    fn write_video_access_unit(
        &self,
        python: Python<'_>,
        annex_b_access_unit: PyBuffer<u8>,
        timestamp_ns: i64,
    ) -> PyResult<()> {
        // Copied while the GIL is held: the slice borrows Python's buffer.
        let annex_b_access_unit = bytes::Bytes::copy_from_slice(bytes_of_a_contiguous_buffer(
            &annex_b_access_unit,
            "annex_b_access_unit",
        )?);

        python.detach(|| {
            let mut publishing = self.locked_state()?;
            let duration = match publishing.previous_video_stamp_ns {
                Some(previous) => {
                    Duration::from_nanos(timestamp_ns.saturating_sub(previous).max(0) as u64)
                }
                None => FIRST_FRAME_NOMINAL_DURATION,
            };
            let session = connected(publishing.session.as_ref())?;
            transport_stack::transport_runtime()?
                .block_on(session.write_video_access_unit(annex_b_access_unit, duration))?;
            // Only after the write landed: a frame the track never saw must not
            // move the anchor, or the clock stays short by that frame's gap for
            // the rest of the stream.
            publishing.previous_video_stamp_ns = Some(timestamp_ns);
            Ok::<(), WebRtcExtensionError>(())
        })?;
        Ok(())
    }

    /// Send one Opus packet, its RTP advance taken from the packet's own TOC rather than
    /// from an assumed 20 ms frame.
    fn write_audio_opus_packet(
        &self,
        python: Python<'_>,
        opus_packet: PyBuffer<u8>,
    ) -> PyResult<()> {
        // Copied while the GIL is held: the slice borrows Python's buffer.
        let opus_packet = bytes::Bytes::copy_from_slice(bytes_of_a_contiguous_buffer(
            &opus_packet,
            "opus_packet",
        )?);

        python.detach(|| {
            let publishing = self.locked_state()?;
            let session = connected(publishing.session.as_ref())?;
            transport_stack::transport_runtime()?
                .block_on(session.write_audio_opus_packet(opus_packet))
        })?;
        Ok(())
    }

    /// Close the peer connection and DELETE the session.
    fn close(&self, python: Python<'_>) -> PyResult<()> {
        python.detach(|| {
            let taken = self.locked_state()?.session.take();
            if let Some(session) = taken
                && let Ok(runtime) = transport_stack::transport_runtime()
            {
                runtime.block_on(session.close());
            }
            Ok::<(), WebRtcExtensionError>(())
        })?;
        Ok(())
    }

    #[getter]
    fn is_connected(&self, python: Python<'_>) -> PyResult<bool> {
        Ok(python.detach(|| self.locked_state().map(|state| state.session.is_some()))?)
    }
}

impl WhipSession {
    fn locked_state(&self) -> Result<MutexGuard<'_, PublishingState>, WebRtcExtensionError> {
        self.publishing
            .lock()
            .map_err(|_| WebRtcExtensionError::Transport {
                what: "the WHIP session's state was left poisoned by an earlier panic".to_owned(),
            })
    }
}

fn connected(
    session: Option<&WhipPublishingSession>,
) -> Result<&WhipPublishingSession, WebRtcExtensionError> {
    session.ok_or(WebRtcExtensionError::NotConnected { protocol: "WHIP" })
}

/// How long letting go of a `WhepPlayerThread` waits for its reading thread to
/// end; a thread still inside a connect outlives it and closes its session
/// itself when the connect returns.
const READING_THREAD_END_WAIT: Duration = Duration::from_secs(2);

/// `WhepPlayer`'s reading thread, started over the module host table its
/// node lent the two output ports through, and playing the newest endpoint
/// opened on it.
///
/// Every frame it receives is written from that thread with no Python
/// attached, and its log records reach the node's log through the table.
#[pyclass(frozen)]
struct WhepPlayerThread {
    module_host: ModuleHost,
    commands: mpsc::Sender<WhepPlayerCommand<WhepSessionDialer>>,
    endpoints_opened: AtomicU64,
    /// Whether the endpoint the thread plays has a session connected, which the thread says.
    playing: Arc<AtomicBool>,
    received: Arc<ReceivedByAPlayer>,
    _showing_what_it_receives: ShowingWhatAPlayerReceives,
    stop_signal: Arc<WhepPlayerStopSignal>,
    reading_thread: Mutex<Option<ReadingThreadEnding>>,
}

struct ReadingThreadEnding {
    join_handle: std::thread::JoinHandle<()>,
    ended: mpsc::Receiver<()>,
}

#[pymethods]
impl WhepPlayerThread {
    /// Start the thread on the ports `module_host_table` lends:
    /// `encoded_video` and `encoded_audio`. It writes nothing until an
    /// endpoint opens on it.
    #[new]
    fn start(module_host_table: &Bound<'_, PyAny>) -> PyResult<Self> {
        let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
        module_host.refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::StartsASession,
            "WhepPlayerThread",
        )?;
        let output_ports = WhepPlayerOutputPortsLentByTheModuleHost::open(&module_host)?;
        forward_this_modules_tracing_records_to(&module_host);
        let received = Arc::new(ReceivedByAPlayer::default());
        let showing_what_it_receives = ShowingWhatAPlayerReceives::begin(
            transport_stack::transport_runtime()?,
            Arc::clone(&received),
            module_host.clone(),
        );
        let module_host_for_the_stop_flag = module_host.clone();
        let stop_signal = Arc::new(WhepPlayerStopSignal::also_set_when(Box::new(move || {
            module_host_for_the_stop_flag.stop_requested()
        })));
        let (commands, received_commands) = mpsc::channel();
        let (thread_ended, ended) = mpsc::channel();
        let stop_signal_of_the_thread = Arc::clone(&stop_signal);
        let playing = Arc::new(AtomicBool::new(false));
        let playing_on_the_thread = Arc::clone(&playing);
        let join_handle = std::thread::Builder::new()
            .name("whep-player".to_owned())
            .spawn(move || {
                play_until_stopped(
                    &received_commands,
                    &output_ports,
                    &stop_signal_of_the_thread,
                    &playing_on_the_thread,
                    &mut |delay| {
                        wait_for_a_command_unless_stopped(
                            &received_commands,
                            &stop_signal_of_the_thread,
                            delay,
                        )
                    },
                );
                playing_on_the_thread.store(false, Ordering::Release);
                let _ = thread_ended.send(());
            })
            .map_err(|spawn_failure| {
                WhepPlayerThreadEnded::new_err(format!(
                    "WhepPlayer: the reading thread did not start: {spawn_failure}"
                ))
            })?;
        Ok(Self {
            module_host,
            commands,
            endpoints_opened: AtomicU64::new(0),
            playing,
            received,
            _showing_what_it_receives: showing_what_it_receives,
            stop_signal,
            reading_thread: Mutex::new(Some(ReadingThreadEnding { join_handle, ended })),
        })
    }

    /// Play `endpoint_url` from then on, in place of the endpoint playing.
    /// While another endpoint plays it is dialled here, and a failure raises a
    /// `WhepSessionNotOpened` of its kind while the one playing keeps playing;
    /// with none playing, the thread dials it and redials it with backoff.
    #[pyo3(signature = (endpoint_url, bearer_token=None))]
    fn open_session(
        &self,
        python: Python<'_>,
        endpoint_url: String,
        bearer_token: Option<String>,
    ) -> PyResult<WhepPlayerSession> {
        self.module_host.refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::StartsASession,
            "WhepPlayerThread.open_session",
        )?;
        let number = self.endpoints_opened.fetch_add(1, Ordering::Relaxed) + 1;
        let dialer = WhepSessionDialer {
            endpoint_url,
            bearer_token,
            received: Arc::clone(&self.received),
        };
        let another_plays = self.playing.load(Ordering::Acquire);
        let command = python
            .detach(|| open_an_endpoint(number, dialer, another_plays))
            .map_err(whep_session_not_opened)?;
        if let Err(mpsc::SendError(command)) = self.commands.send(command) {
            // Dialled here with no thread left to play it, so it is closed here.
            if let WhepPlayerCommand::Play {
                connected: Some(mut connected),
                ..
            } = command
            {
                python.detach(|| connected.close());
            }
            return Err(WhepPlayerThreadEnded::new_err(
                "WhepPlayer: the reading thread has ended, so no session opens on it",
            ));
        }
        Ok(WhepPlayerSession {
            number,
            commands: self.commands.clone(),
            closed: AtomicBool::new(false),
        })
    }
}

impl Drop for WhepPlayerThread {
    fn drop(&mut self) {
        self.stop_signal.set();
        let Some(ending) = self.reading_thread.get_mut().ok().and_then(Option::take) else {
            return;
        };
        // Waited out with the GIL released, so other Python threads run meanwhile.
        let ended = Python::attach(|python| {
            python.detach(
                move || match ending.ended.recv_timeout(READING_THREAD_END_WAIT) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        let _ = ending.join_handle.join();
                        true
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => false,
                },
            )
        });
        if !ended {
            self.module_host.log(
                ModuleHostLogLevel::Warn,
                "tatolab_webrtc::whep_player",
                "WhepPlayer: the reading thread is still connecting; the session will close \
                 when that connect returns",
            );
        }
    }
}

/// An endpoint open on a `WhepPlayerThread`, closed by `close()` or when let go.
#[pyclass(frozen)]
struct WhepPlayerSession {
    number: u64,
    commands: mpsc::Sender<WhepPlayerCommand<WhepSessionDialer>>,
    closed: AtomicBool,
}

#[pymethods]
impl WhepPlayerSession {
    /// Close the endpoint: the thread closes its session, and plays the
    /// endpoint opened before it if that one is still open.
    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.commands.send(WhepPlayerCommand::Close {
            number: self.number,
        });
    }
}

impl Drop for WhepPlayerSession {
    fn drop(&mut self) {
        self.close();
    }
}

/// The two output ports and the log the node host lent this wheel.
struct WhepPlayerOutputPortsLentByTheModuleHost {
    module_host: ModuleHost,
    encoded_video: ModuleHostOutputPort,
    encoded_audio: ModuleHostOutputPort,
}

impl WhepPlayerOutputPortsLentByTheModuleHost {
    fn open(module_host: &ModuleHost) -> Result<Self, tatolab_module_sdk::ModuleHostError> {
        Ok(Self {
            module_host: module_host.clone(),
            encoded_video: module_host.open_output_port(ENCODED_VIDEO_OUTPUT_PORT)?,
            encoded_audio: module_host.open_output_port(ENCODED_AUDIO_OUTPUT_PORT)?,
        })
    }

    fn output_port(&self, port: WhepPlayerOutputPort) -> &ModuleHostOutputPort {
        match port {
            WhepPlayerOutputPort::EncodedVideo => &self.encoded_video,
            WhepPlayerOutputPort::EncodedAudio => &self.encoded_audio,
        }
    }
}

impl WhepPlayerOutputPorts for WhepPlayerOutputPortsLentByTheModuleHost {
    fn write(
        &self,
        port: WhepPlayerOutputPort,
        packets_unit_bytes: &[u8],
        timestamp_ns: i64,
        starts_group: bool,
    ) -> Result<(), String> {
        let packets_unit = packets_unit_payload_descriptor(port.packets_unit_codec_name())
            .map_err(|refusal| refusal.to_string())?;
        self.output_port(port)
            .write_described(
                packets_unit_bytes,
                Some(timestamp_ns),
                starts_group,
                &packets_unit,
            )
            .map_err(|refusal| refusal.to_string())
    }

    fn set_stream_facts(
        &self,
        port: WhepPlayerOutputPort,
        stream_facts: &WhepPlayerPacketsStreamFacts,
    ) -> Result<(), String> {
        self.output_port(port)
            .set_stream_facts("packets", &stream_facts.stream_facts_json())
            .map_err(|refusal| refusal.to_string())
    }

    fn log(&self, level: WhepPlayerLogLevel, message: &str) {
        let level = match level {
            WhepPlayerLogLevel::Error => ModuleHostLogLevel::Error,
            WhepPlayerLogLevel::Warn => ModuleHostLogLevel::Warn,
            WhepPlayerLogLevel::Info => ModuleHostLogLevel::Info,
        };
        self.module_host
            .log(level, "tatolab_webrtc::whep_player", message);
    }
}

/// One WHEP endpoint, dialled for a fresh session per attempt.
struct WhepSessionDialer {
    endpoint_url: String,
    bearer_token: Option<String>,
    received: Arc<ReceivedByAPlayer>,
}

impl WhepPlayerSessionDialer for WhepSessionDialer {
    type Session = ConnectedWhepPlayingSession;

    fn dial(&self) -> Result<ConnectedWhepPlayingSession, WebRtcExtensionError> {
        let session =
            transport_stack::transport_runtime()?.block_on(WhepPlayingSession::connect(
                self.endpoint_url.clone(),
                self.bearer_token.clone(),
                Arc::clone(&self.received),
            ))?;
        Ok(ConnectedWhepPlayingSession {
            session,
            closed: false,
        })
    }
}

/// A dialled session, closed when it is let go if nothing closed it first, so a session
/// dialled for a thread that ended before playing it is still DELETEd.
struct ConnectedWhepPlayingSession {
    session: WhepPlayingSession,
    closed: bool,
}

impl Drop for ConnectedWhepPlayingSession {
    fn drop(&mut self) {
        self.close();
    }
}

impl WhepPlayerConnectedSession for ConnectedWhepPlayingSession {
    fn next_message(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<MessageTheWhepPlayerWrites>, WebRtcExtensionError> {
        transport_stack::transport_runtime()?
            .block_on(self.session.next_media_unless_the_session_ended(timeout))?
            .map(MessageTheWhepPlayerWrites::of_received_media)
            .transpose()
    }

    fn close(&mut self) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        if let Ok(runtime) = transport_stack::transport_runtime() {
            runtime.block_on(self.session.close());
        }
    }
}

/// A WHEP dial's failure, raised by its kind; the endpoint playing keeps playing.
fn whep_session_not_opened(refusal: WebRtcExtensionError) -> PyErr {
    let words = format!(
        "WhepPlayer: the session did not open, and the one playing keeps playing: {refusal}"
    );
    match refusal {
        WebRtcExtensionError::Signaling { .. } => WhepSignalingFailed::new_err(words),
        _ => WhepPeerConnectionFailed::new_err(words),
    }
}

/// Nanoseconds on the clock this wheel stamps media frames with, which is the
/// engine's — so a reading compares with `tatolab.sdk.monotonic_now_ns()`.
#[pyfunction(name = "monotonic_now_ns")]
fn this_wheels_monotonic_now_ns() -> i64 {
    monotonic_clock::monotonic_now_ns()
}

#[pymodule]
fn _webrtc_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(this_wheels_monotonic_now_ns, module)?)?;
    module.add_class::<WhipFigures>()?;
    module.add_class::<WhipSession>()?;
    module.add_class::<WhepPlayerThread>()?;
    module.add_class::<WhepPlayerSession>()?;
    let python = module.py();
    module.add(
        "WhipSessionNotOpened",
        python.get_type::<WhipSessionNotOpened>(),
    )?;
    module.add(
        "WhipSignalingFailed",
        python.get_type::<WhipSignalingFailed>(),
    )?;
    module.add(
        "WhipPeerConnectionFailed",
        python.get_type::<WhipPeerConnectionFailed>(),
    )?;
    module.add(
        "WhepSessionNotOpened",
        python.get_type::<WhepSessionNotOpened>(),
    )?;
    module.add(
        "WhepSignalingFailed",
        python.get_type::<WhepSignalingFailed>(),
    )?;
    module.add(
        "WhepPeerConnectionFailed",
        python.get_type::<WhepPeerConnectionFailed>(),
    )?;
    module.add(
        "WhepPlayerThreadEnded",
        python.get_type::<WhepPlayerThreadEnded>(),
    )?;
    Ok(())
}

/// The bytes of a C-contiguous buffer — `bytes`, a read's `PortPayloadBorrow`,
/// a `memoryview` — borrowed while `buffer` lives.
fn bytes_of_a_contiguous_buffer<'buffer>(
    buffer: &'buffer PyBuffer<u8>,
    argument_name: &str,
) -> PyResult<&'buffer [u8]> {
    if !buffer.is_c_contiguous() {
        return Err(PyValueError::new_err(format!(
            "{argument_name} must be a C-contiguous buffer"
        )));
    }
    // SAFETY: a C-contiguous buffer spans `len_bytes` bytes from `buf_ptr`,
    // and its exporter keeps them alive and unmoved while `buffer` lives.
    Ok(unsafe { std::slice::from_raw_parts(buffer.buf_ptr() as *const u8, buffer.len_bytes()) })
}
