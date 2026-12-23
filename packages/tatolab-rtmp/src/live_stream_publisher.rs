// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The thread that keeps one live stream going: it dials, sends, and dials again when the
//! connection drops.

use std::net::{Shutdown, TcpStream};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::flv_tags::{
    FlvTagRefusal, H264ParameterSets, audio_configuration_tag, audio_tag, video_tag,
};
use crate::live_media_queue::{
    AacConfiguration, LiveMedia, LiveMediaQueue, LiveTracks, StampedLiveMedia,
};
use crate::rtmp_ingest_address::RtmpIngestAddress;
use crate::rtmp_publish_connection::{
    LiveStreamMetadata, LiveStreamSound, RtmpConnectionFailure, RtmpPublishConnection,
};

/// How often the server is listened to while there is nothing to send.
const LISTEN_TO_THE_SERVER_EVERY: Duration = Duration::from_millis(250);
const FIRST_WAIT_BEFORE_DIALING_AGAIN: Duration = Duration::from_secs(1);
const LONGEST_WAIT_BEFORE_DIALING_AGAIN: Duration = Duration::from_secs(15);
/// A live stream that lasted this long starts the waits over.
const A_LIVE_STREAM_THAT_HELD: Duration = Duration::from_secs(20);
/// How long closing waits for what is being sent, and then for the thread to see the socket shut.
const CLOSING_WAITS: Duration = Duration::from_secs(2);

/// Something the thread did that an operator reads, by the `tatolab.sdk.log` function to log it
/// through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveStreamNotice {
    Info(String),
    Warn(String),
}

#[derive(Debug, thiserror::Error)]
enum LiveStreamEnded {
    #[error(transparent)]
    ConnectionFailed(#[from] RtmpConnectionFailure),
    #[error(transparent)]
    MediaRefused(#[from] FlvTagRefusal),
    #[error("the publisher failed in a way it does not account for")]
    PublisherPanicked,
}

struct State {
    queue: LiveMediaQueue,
    /// Set when waiting media was dropped, until the sending side has seen it.
    media_was_dropped: bool,
    closing: bool,
    thread_ended: bool,
    /// The dialed socket, for closing to shut down when the server is not taking what is sent.
    socket: Option<TcpStream>,
    /// Why the server is not taking the stream, from a failure until it takes it again.
    not_live_because: Option<String>,
    notices: Vec<LiveStreamNotice>,
    pictures_sent: u64,
    sounds_sent: u64,
    live_since: Option<Instant>,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait until `ready`, the publisher closes, or `timeout`.
    fn wait_until(
        &self,
        timeout: Duration,
        ready: impl Fn(&State) -> bool,
    ) -> MutexGuard<'_, State> {
        self.changed
            .wait_timeout_while(self.state(), timeout, |state| {
                !state.closing && !ready(state)
            })
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    fn say(&self, notice: LiveStreamNotice) {
        self.state().notices.push(notice);
    }
}

/// One live stream, kept going by a thread of its own until it is closed.
pub struct LiveStreamPublisher {
    shared: Arc<Shared>,
}

impl LiveStreamPublisher {
    /// Start publishing `tracks` to `address`. The server is dialed once a keyframe has come, or
    /// sound for a stream with no picture.
    pub fn start(address: RtmpIngestAddress, tracks: LiveTracks) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                queue: LiveMediaQueue::new(tracks),
                media_was_dropped: false,
                closing: false,
                thread_ended: false,
                socket: None,
                not_live_because: None,
                notices: Vec::new(),
                pictures_sent: 0,
                sounds_sent: 0,
                live_since: None,
            }),
            changed: Condvar::new(),
        });
        let shared_with_the_thread = shared.clone();
        std::thread::Builder::new()
            .name("rtmp-publisher".to_owned())
            .spawn(move || {
                keep_the_live_stream_going(&shared_with_the_thread, &address, tracks);
                let mut state = shared_with_the_thread.state();
                state.thread_ended = true;
                state.socket = None;
                shared_with_the_thread.changed.notify_all();
            })?;
        Ok(Self { shared })
    }

    /// Queue `media` to be sent, without waiting for the network.
    pub fn publish(&self, media: StampedLiveMedia) {
        let mut state = self.shared.state();
        if state.queue.push(media, Instant::now()) {
            state.media_was_dropped = true;
        }
        self.shared.changed.notify_all();
    }

    /// Why the live stream failed to open or was cut, until the server takes it again.
    pub fn not_live_because(&self) -> Option<String> {
        self.shared.state().not_live_because.clone()
    }

    pub fn take_notices(&self) -> Vec<LiveStreamNotice> {
        std::mem::take(&mut self.shared.state().notices)
    }

    /// Whether the server is taking the stream now.
    pub fn is_live(&self) -> bool {
        self.shared.state().live_since.is_some()
    }

    /// The pictures and the sounds sent so far.
    pub fn media_sent(&self) -> (u64, u64) {
        let state = self.shared.state();
        (state.pictures_sent, state.sounds_sent)
    }

    /// End the live stream and the thread.
    pub fn close(&self) {
        self.shared.state().closing = true;
        self.shared.changed.notify_all();
        if self.thread_ended_within(CLOSING_WAITS) {
            return;
        }
        if let Some(socket) = &self.shared.state().socket {
            // Shut already when the server hung up first.
            let _ = socket.shutdown(Shutdown::Both);
        }
        self.thread_ended_within(CLOSING_WAITS);
    }

    fn thread_ended_within(&self, timeout: Duration) -> bool {
        self.shared
            .changed
            .wait_timeout_while(self.shared.state(), timeout, |state| !state.thread_ended)
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .thread_ended
    }
}

impl Drop for LiveStreamPublisher {
    fn drop(&mut self) {
        self.shared.state().closing = true;
        self.shared.changed.notify_all();
    }
}

fn keep_the_live_stream_going(shared: &Shared, address: &RtmpIngestAddress, tracks: LiveTracks) {
    let mut wait_before_dialing_again = FIRST_WAIT_BEFORE_DIALING_AGAIN;
    loop {
        let closing = shared
            .changed
            .wait_while(shared.state(), |state| {
                !state.closing && !state.queue.can_start_a_live_stream()
            })
            .unwrap_or_else(PoisonError::into_inner)
            .closing;
        if closing {
            return;
        }
        // A panic ends this live stream and is said, rather than ending the thread in silence.
        let ended = catch_unwind(AssertUnwindSafe(|| {
            publish_one_live_stream(shared, address, tracks)
        }))
        .unwrap_or(Err(LiveStreamEnded::PublisherPanicked));
        {
            let mut state = shared.state();
            let live_since = state.live_since.take();
            state.socket = None;
            if state.closing {
                return;
            }
            let Err(why) = ended else { return };
            if live_since.is_some_and(|since| since.elapsed() >= A_LIVE_STREAM_THAT_HELD) {
                wait_before_dialing_again = FIRST_WAIT_BEFORE_DIALING_AGAIN;
            }
            state.not_live_because = Some(format!(
                "{}. Trying {} again in {} s",
                address.without_credentials(&why.to_string()),
                address.host,
                wait_before_dialing_again.as_secs()
            ));
        }
        if shared
            .wait_until(wait_before_dialing_again, |_| false)
            .closing
        {
            return;
        }
        wait_before_dialing_again =
            (wait_before_dialing_again * 2).min(LONGEST_WAIT_BEFORE_DIALING_AGAIN);
    }
}

/// Open a connection and send over it until the publisher closes, or say why it ended.
fn publish_one_live_stream(
    shared: &Shared,
    address: &RtmpIngestAddress,
    tracks: LiveTracks,
) -> Result<(), LiveStreamEnded> {
    let mut connection = RtmpPublishConnection::open(address, |socket| {
        let mut state = shared.state();
        state.socket = socket.try_clone().ok();
        !state.closing
    })?;
    {
        let mut state = shared.state();
        state.live_since = Some(Instant::now());
        state.not_live_because = None;
        state.media_was_dropped = false;
        state.queue.drop_what_is_older_than_the_newest_keyframe();
        state.notices.push(LiveStreamNotice::Info(format!(
            "{} is taking the live stream",
            address.host
        )));
    }

    let mut sending = LiveStreamSending::new(tracks);
    loop {
        let (media, sound_configuration) = {
            let mut state = shared.wait_until(LISTEN_TO_THE_SERVER_EVERY, |state| {
                state.queue.has_next(Instant::now())
            });
            if state.closing {
                break;
            }
            if std::mem::take(&mut state.media_was_dropped) {
                sending.wait_for_a_keyframe();
                state.notices.push(LiveStreamNotice::Warn(
                    "the network is not keeping up with the live stream, so some of it was \
                     dropped; a lower bitrate would fit"
                        .to_owned(),
                ));
            }
            (
                state.queue.pop_next(Instant::now()),
                state.queue.sound_configuration(),
            )
        };
        if let Some(media) = media {
            match sending.send(&mut connection, media, sound_configuration)? {
                Sent::Picture => shared.state().pictures_sent += 1,
                Sent::Sound => shared.state().sounds_sent += 1,
                Sent::Nothing => {}
            }
        }
        connection.answer_the_server()?;
    }
    // The stream is over either way, so a server already gone is no failure.
    if let Err(failure) = connection.end_the_live_stream() {
        shared.say(LiveStreamNotice::Info(address.without_credentials(
            &format!("the server was not told the live stream ended: {failure}"),
        )));
    }
    Ok(())
}

enum Sent {
    Picture,
    Sound,
    Nothing,
}

/// What a server has been told of one live stream so far.
struct LiveStreamSending {
    tracks: LiveTracks,
    waiting_for_a_keyframe: bool,
    metadata_sent: bool,
    parameter_sets: Option<H264ParameterSets>,
    sound_configuration: Option<Arc<AacConfiguration>>,
    /// The stamp of the first media sent, the live stream's zero.
    first_timestamp_ns: Option<i64>,
    last_picture_ns: i64,
    last_sound_ns: i64,
}

impl LiveStreamSending {
    fn new(tracks: LiveTracks) -> Self {
        Self {
            tracks,
            waiting_for_a_keyframe: tracks.video,
            metadata_sent: false,
            parameter_sets: None,
            sound_configuration: None,
            first_timestamp_ns: None,
            last_picture_ns: 0,
            last_sound_ns: 0,
        }
    }

    fn wait_for_a_keyframe(&mut self) {
        self.waiting_for_a_keyframe = self.tracks.video;
    }

    /// Send `media`, with whatever the server needs ahead of it. `sound_to_come` is the
    /// configuration of the sound waiting behind it.
    fn send(
        &mut self,
        connection: &mut RtmpPublishConnection,
        media: StampedLiveMedia,
        sound_to_come: Option<Arc<AacConfiguration>>,
    ) -> Result<Sent, LiveStreamEnded> {
        match media.media {
            LiveMedia::Picture {
                access_unit,
                keyframe,
            } => {
                if self.waiting_for_a_keyframe && !keyframe {
                    return Ok(Sent::Nothing);
                }
                self.waiting_for_a_keyframe = false;
                let start_ns = *self.first_timestamp_ns.get_or_insert(media.timestamp_ns);
                let timestamp_ms =
                    timestamp_ms_of(media.timestamp_ns - start_ns, &mut self.last_picture_ns);
                if keyframe {
                    let parameter_sets = H264ParameterSets::read_from_keyframe(&access_unit)?;
                    if self.parameter_sets.as_ref() != Some(&parameter_sets) {
                        self.send_metadata(
                            connection,
                            Some(parameter_sets.picture_size()?),
                            sound_to_come.as_deref(),
                        )?;
                        connection
                            .send_video_tag(parameter_sets.to_configuration_tag(), timestamp_ms)?;
                        self.parameter_sets = Some(parameter_sets);
                    }
                }
                connection.send_video_tag(video_tag(&access_unit, keyframe)?, timestamp_ms)?;
                Ok(Sent::Picture)
            }
            LiveMedia::Sound {
                access_unit,
                configuration,
            } => {
                // The live stream's zero is its first picture.
                if self.tracks.video
                    && self
                        .first_timestamp_ns
                        .is_none_or(|start_ns| media.timestamp_ns < start_ns)
                {
                    return Ok(Sent::Nothing);
                }
                let start_ns = *self.first_timestamp_ns.get_or_insert(media.timestamp_ns);
                let timestamp_ms =
                    timestamp_ms_of(media.timestamp_ns - start_ns, &mut self.last_sound_ns);
                if self.sound_configuration.as_ref() != Some(&configuration) {
                    if !self.metadata_sent {
                        self.send_metadata(connection, None, Some(&configuration))?;
                    }
                    connection.send_audio_tag(
                        audio_configuration_tag(&configuration.audio_specific_config),
                        timestamp_ms,
                    )?;
                    self.sound_configuration = Some(configuration);
                }
                connection.send_audio_tag(audio_tag(&access_unit), timestamp_ms)?;
                Ok(Sent::Sound)
            }
        }
    }

    fn send_metadata(
        &mut self,
        connection: &mut RtmpPublishConnection,
        picture_size: Option<(u32, u32)>,
        sound: Option<&AacConfiguration>,
    ) -> Result<(), RtmpConnectionFailure> {
        self.metadata_sent = true;
        connection.send_metadata(&LiveStreamMetadata {
            picture_size,
            sound: sound.map(|configuration| LiveStreamSound {
                sample_rate: configuration.sample_rate,
                channel_count: configuration.channel_count,
            }),
        })
    }
}

/// Milliseconds into the live stream, which never run backward within the track `last_ns` is of.
fn timestamp_ms_of(since_the_start_ns: i64, last_ns: &mut i64) -> u32 {
    *last_ns = since_the_start_ns.max(*last_ns);
    // RTMP's clock wraps after 49 days, as this does.
    (*last_ns / 1_000_000) as u32
}
