// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Playing encoded media back from a WHEP endpoint.

use crate::error::{Result, WebRtcExtensionError};
use crate::figures_of_a_connection::{
    ReceivedByAPlayer, ReceivedOnATrack, SequenceNumbersOfATrack,
};
use crate::http_signaling::WhipWhepSignalingClient;
use crate::received_media_assembly::{
    OpusPacketAssembler, ReceivedOpusPacket, ReceivedVideoAccessUnit, VideoAccessUnitAssembler,
};
use crate::session_description::opus_sender_stereo_hint_in_answer;
use crate::webrtc_peer_connection::{
    H264_PAYLOAD_TYPE, NegotiatedCodec, OPUS_PAYLOAD_TYPE, OPUS_RECEIVE_FORMAT_PARAMETERS,
    TrackMedium, apply_the_relays_answer, build_peer_connection, close_the_session,
    create_offer_once_ice_has_gathered, opus_codec_capability, report_state_changes,
    video_codec_capability, video_rtcp_feedback,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::mpsc;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::rtp_transceiver::RTCRtpTransceiverInit;
use webrtc::rtp_transceiver::rtp_codec::RTPCodecType;
use webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection;
use webrtc::track::track_remote::TrackRemote;

const PROTOCOL: &str = "WHEP";

const RECEIVED_MEDIA_QUEUE_DEPTH: usize = 256;

/// One media frame's worth of media, assembled and ready to be written.
#[derive(Debug, Clone)]
pub(crate) enum ReceivedMedia {
    Video(ReceivedVideoAccessUnit),
    Audio(ReceivedOpusPacket),
}

/// Which mediums already have a reader, so a second track of one kind is
/// refused rather than interleaved into the first one's ordering.
#[derive(Default)]
struct TrackMediumsAlreadyTaken {
    video: AtomicBool,
    audio: AtomicBool,
}

impl TrackMediumsAlreadyTaken {
    /// `true` if this medium was already claimed by an earlier track.
    fn claim(&self, medium: TrackMedium) -> bool {
        match medium {
            TrackMedium::Video => &self.video,
            TrackMedium::Audio => &self.audio,
        }
        .swap(true, Ordering::SeqCst)
    }
}

/// One connected WHEP session, draining into an assembled-media queue.
pub(crate) struct WhepPlayingSession {
    signaling: WhipWhepSignalingClient,
    peer_connection: Arc<RTCPeerConnection>,
    session_url: String,
    received_media: mpsc::Receiver<ReceivedMedia>,
}

impl WhepPlayingSession {
    /// Offer two receive-only transceivers and start draining what arrives, counting it in
    /// `received`.
    pub(crate) async fn connect(
        endpoint_url: String,
        bearer_token: Option<String>,
        received: Arc<ReceivedByAPlayer>,
    ) -> Result<Self> {
        let signaling = WhipWhepSignalingClient::new(endpoint_url, bearer_token, PROTOCOL)?;
        let peer_connection = Arc::new(build_peer_connection(played_codecs()).await?);

        let (received_media_sender, received_media) = mpsc::channel(RECEIVED_MEDIA_QUEUE_DEPTH);
        let sender_declared_stereo = Arc::new(OnceLock::new());
        report_state_changes(&peer_connection, PROTOCOL);
        drain_every_arriving_track(
            &peer_connection,
            received_media_sender,
            Arc::clone(&sender_declared_stereo),
            received,
        );
        add_receive_only_transceivers(&peer_connection).await?;

        let sdp_offer = create_offer_once_ice_has_gathered(&peer_connection, PROTOCOL).await?;
        let opened = signaling.post_offer(&sdp_offer).await?;

        // Before the answer is applied, because applying it is what fires the
        // track handlers that read this.
        let _ = sender_declared_stereo.set(opus_sender_stereo_hint_in_answer(&opened.sdp_answer));
        apply_the_relays_answer(&peer_connection, opened.sdp_answer, PROTOCOL).await?;

        tracing::info!(session_url = opened.session_url, "WHEP session connected");
        Ok(Self {
            signaling,
            peer_connection,
            session_url: opened.session_url,
            received_media,
        })
    }

    /// The next assembled access unit or Opus packet, `None` if none arrived
    /// within `timeout`, refused once the session has ended: its peer
    /// connection failed or closed, or every track it received has ended.
    pub(crate) async fn next_media_unless_the_session_ended(
        &mut self,
        timeout: Duration,
    ) -> Result<Option<ReceivedMedia>> {
        let peer_connection_state = self.peer_connection.connection_state();
        if matches!(
            peer_connection_state,
            RTCPeerConnectionState::Failed | RTCPeerConnectionState::Closed
        ) {
            return Err(WebRtcExtensionError::Transport {
                what: format!("the WHEP session's peer connection is {peer_connection_state}"),
            });
        }
        match tokio::time::timeout(timeout, self.received_media.recv()).await {
            Err(_no_media_within_the_timeout) => Ok(None),
            Ok(Some(received_media)) => Ok(Some(received_media)),
            Ok(None) => Err(WebRtcExtensionError::Transport {
                what: "every track the WHEP session received has ended".to_owned(),
            }),
        }
    }

    /// Close the peer connection and DELETE the session, bounded as a whole so
    /// the helper's five-second teardown budget cannot be overrun.
    pub(crate) async fn close(&self) {
        close_the_session(
            &self.peer_connection,
            &self.signaling,
            &self.session_url,
            PROTOCOL,
        )
        .await;
    }
}

fn played_codecs() -> Vec<NegotiatedCodec> {
    vec![
        NegotiatedCodec {
            capability: video_codec_capability(),
            payload_type: H264_PAYLOAD_TYPE,
            medium: TrackMedium::Video,
            rtcp_feedback: video_rtcp_feedback(),
        },
        NegotiatedCodec {
            capability: opus_codec_capability(OPUS_RECEIVE_FORMAT_PARAMETERS.to_owned()),
            payload_type: OPUS_PAYLOAD_TYPE,
            medium: TrackMedium::Audio,
            rtcp_feedback: vec![],
        },
    ]
}

async fn add_receive_only_transceivers(peer_connection: &Arc<RTCPeerConnection>) -> Result<()> {
    for codec_type in [RTPCodecType::Video, RTPCodecType::Audio] {
        peer_connection
            .add_transceiver_from_kind(
                codec_type,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .map_err(|failure| WebRtcExtensionError::Transport {
                what: format!("the {codec_type} transceiver could not be added: {failure}"),
            })?;
    }
    Ok(())
}

/// Each arriving track gets its own reader task and its own assembler, because
/// each is a separate producer with its own RTP clock and its own ordering.
pub(crate) fn drain_every_arriving_track(
    peer_connection: &Arc<RTCPeerConnection>,
    received_media: mpsc::Sender<ReceivedMedia>,
    sender_declared_stereo: Arc<OnceLock<Option<bool>>>,
    received: Arc<ReceivedByAPlayer>,
) {
    let already_taken = Arc::new(TrackMediumsAlreadyTaken::default());

    peer_connection.on_track(Box::new(move |track, receiver, _transceiver| {
        let mime_type = track.codec().capability.mime_type;
        let medium = TrackMedium::from_mime_type(&mime_type);
        let received_media = received_media.clone();
        let sender_declared_stereo = Arc::clone(&sender_declared_stereo);
        let already_taken = Arc::clone(&already_taken);
        let received = Arc::clone(&received);

        Box::pin(async move {
            let Some(medium) = medium else {
                tracing::warn!(
                    mime_type,
                    "a track arrived carrying a codec this session never negotiated; \
                     it is not being read"
                );
                return;
            };
            // Two tracks of one medium would interleave into one output port
            // with two independent ordering counters, which reads downstream
            // as loss rather than as a second stream.
            if already_taken.claim(medium) {
                tracing::warn!(
                    mime_type,
                    "a second {} track arrived and is not being read",
                    medium.as_str()
                );
                return;
            }
            tracing::info!(mime_type, "reading a WHEP track");

            // Read for the interceptors alone: the reports this session sends back tell the far
            // end how long a round trip takes only once its own sender reports are read. The
            // read ends when the receiver stops, which ends this task.
            tokio::spawn(async move { while receiver.read_rtcp().await.is_ok() {} });

            tokio::spawn(async move {
                let received = received.track(medium);
                received.a_track_arrived();
                match medium {
                    TrackMedium::Video => read_video_track(track, received_media, received).await,
                    TrackMedium::Audio => {
                        let declared = sender_declared_stereo.get().copied().flatten();
                        read_audio_track(track, received_media, declared, received).await
                    }
                }
            });
        })
    }));
}

async fn read_video_track(
    track: Arc<TrackRemote>,
    received_media: mpsc::Sender<ReceivedMedia>,
    received: &ReceivedOnATrack,
) {
    let mut assembler = VideoAccessUnitAssembler::new();
    let mut sequence_numbers = SequenceNumbersOfATrack::default();
    'reading: while let Ok((packet, _attributes)) = track.read_rtp().await {
        received.a_packet_arrived(
            &mut sequence_numbers,
            packet.header.sequence_number,
            packet.payload.len(),
        );
        for access_unit in assembler.accept_rtp_packet(
            packet.payload,
            packet.header.timestamp,
            packet.header.sequence_number,
            packet.header.marker,
        ) {
            if try_forward_to_the_reading_thread(
                &received_media,
                ReceivedMedia::Video(access_unit),
                received,
            )
            .is_err()
            {
                break 'reading;
            }
        }
    }
    tracing::debug!("the WHEP video track ended");
}

async fn read_audio_track(
    track: Arc<TrackRemote>,
    received_media: mpsc::Sender<ReceivedMedia>,
    sender_declared_stereo: Option<bool>,
    received: &ReceivedOnATrack,
) {
    let mut assembler = OpusPacketAssembler::new(sender_declared_stereo);
    let mut sequence_numbers = SequenceNumbersOfATrack::default();
    while let Ok((packet, _attributes)) = track.read_rtp().await {
        received.a_packet_arrived(
            &mut sequence_numbers,
            packet.header.sequence_number,
            packet.payload.len(),
        );
        match assembler.accept_rtp_packet(packet.payload, packet.header.timestamp) {
            Ok(opus_packet) => {
                if try_forward_to_the_reading_thread(
                    &received_media,
                    ReceivedMedia::Audio(opus_packet),
                    received,
                )
                .is_err()
                {
                    break;
                }
            }
            Err(refusal) => tracing::warn!(%refusal, "an Opus packet was dropped"),
        }
    }
    tracing::debug!("the WHEP audio track ended");
}

/// A full queue drops rather than blocks. `Err` means the reader is gone, which
/// is the only condition that ends a track's task.
pub(crate) fn try_forward_to_the_reading_thread(
    received_media: &mpsc::Sender<ReceivedMedia>,
    media: ReceivedMedia,
    received: &ReceivedOnATrack,
) -> Result<()> {
    match received_media.try_send(media) {
        Ok(()) => Ok(()),
        Err(mpsc::error::TrySendError::Full(_)) => {
            received.dropped_one();
            tracing::debug!(
                "the received-media queue is full; an access unit or packet was dropped"
            );
            Ok(())
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            Err(WebRtcExtensionError::NotConnected { protocol: PROTOCOL })
        }
    }
}
