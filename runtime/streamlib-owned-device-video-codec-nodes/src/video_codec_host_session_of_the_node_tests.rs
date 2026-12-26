// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::JoinHandle;

use crate::video_codec_host_protocol::{
    VIDEO_CODEC_HOST_PROTOCOL_VERSION, VideoCodecHostConnection, VideoCodecHostReply,
    VideoCodecHostRequest, VideoEncodeSessionRequest,
};
use crate::video_codec_host_session_of_the_node::{
    VIDEO_CODEC_HOST_REOPEN_INTERVAL, VideoCodecHostSession, VideoCodecHostSessionConnection,
    VideoCodecHostSessionOpening,
};
use crate::video_codec_host_socket::VideoCodecHostListener;
use crate::video_codec_retry_gate::VideoCodecRefusal;
use crate::video_encode_on_a_device::{
    VideoEncodeAnswer, VideoFrameEncodeOutcome, VideoFrameToEncode,
};
use crate::video_encoder_settings::VideoEncoderSettings;
use crate::vulkan_video_encoder::why_the_frame_sent_was_not_encoded;
use crate::{VideoCodecNodeIdentity, VideoFrameNotEncoded};

/// An endpoint no other test listens at, gone with this.
struct EndpointOfOneTest {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    _socket_directory: tempfile::TempDir,
}

impl EndpointOfOneTest {
    #[cfg(target_os = "linux")]
    fn new() -> Self {
        let socket_directory = tempfile::tempdir().unwrap();
        Self {
            path: socket_directory.path().join("video-codec-host.sock"),
            _socket_directory: socket_directory,
        }
    }

    #[cfg(target_os = "windows")]
    fn new() -> Self {
        use streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses;
        Self {
            path: a_pipe_path_no_other_process_guesses("tatolab-video-codec-host-test"),
        }
    }

    /// Run `serve` on a thread of its own over a listener bound there, as the
    /// host binds and accepts on one thread. Returns once it listens.
    fn served_by(
        &self,
        serve: impl FnOnce(VideoCodecHostListener) + Send + 'static,
    ) -> JoinHandle<()> {
        let endpoint = self.path.clone();
        let (bound, is_bound) = mpsc::channel();
        let serving = std::thread::spawn(move || {
            let listener = VideoCodecHostListener::bind(&endpoint).unwrap();
            bound.send(()).unwrap();
            serve(listener);
        });
        is_bound.recv().unwrap();
        serving
    }
}

const NODE: VideoCodecNodeIdentity = VideoCodecNodeIdentity::H264_ENCODER;

fn an_opening() -> VideoCodecHostSessionOpening {
    VideoCodecHostSessionOpening::Encode(VideoEncodeSessionRequest {
        protocol_version: VIDEO_CODEC_HOST_PROTOCOL_VERSION,
        elementary_stream: NODE.elementary_stream.into(),
        settings: VideoEncoderSettings::default(),
        vulkan_device_uuid: [1; 16],
        surface_share_socket_path: "/run/surface-share.sock".to_string(),
    })
}

/// Encode `frame` in `session` the way an encoder node does: as a sync
/// point on a session opened again.
fn encode(
    session: &mut VideoCodecHostSession,
    frame: VideoFrameToEncode,
) -> Result<VideoFrameEncodeOutcome, String> {
    let opened_again = session.connected()? == VideoCodecHostSessionConnection::OpenedAgain;
    let request = VideoCodecHostRequest::EncodeFrame {
        frame,
        as_a_sync_point: opened_again,
    };
    let (reply, _) = session.ask(&request, 0)?;
    reply
        .into_the_encode()?
        .the_frame_sent
        .expect("an encode answers the frame sent")
}

/// The answer to a frame the host came to `outcome` for.
fn answering(outcome: VideoFrameEncodeOutcome) -> VideoEncodeAnswer {
    VideoEncodeAnswer {
        the_frame_sent: Some(Ok(outcome)),
        frames_encoded: Vec::new(),
        frames_not_encoded: Vec::new(),
        frames_in_flight: 0,
    }
}

fn a_frame(timestamp_ns: i64) -> VideoFrameToEncode {
    VideoFrameToEncode {
        surface_id: "pool:0".to_string(),
        width: 64,
        height: 64,
        timestamp_ns,
        color_vui: Default::default(),
        produce_done_value: 0,
    }
}

/// A stand-in video codec host: it opens each session it is asked for, reports
/// every frame's sync-point flag on `frames_seen`, answers it as not checked
/// out, and drops a session's connection after `frames_per_session` frames.
fn a_stand_in_video_codec_host(
    endpoint: &EndpointOfOneTest,
    sessions: usize,
    frames_per_session: usize,
) -> (JoinHandle<()>, mpsc::Receiver<(usize, bool)>) {
    let (frames_seen, frames_seen_here) = mpsc::channel();
    let serving = endpoint.served_by(move |mut listener| {
        for session_number in 0..sessions {
            let socket = listener.accept().unwrap();
            let mut connection = VideoCodecHostConnection::over(socket);
            let Some(VideoCodecHostRequest::OpenEncodeSession(_)) = connection.receive().unwrap()
            else {
                panic!("a session's first message opens it");
            };
            connection
                .send(&VideoCodecHostReply::SessionOpened {
                    device_name: "stand-in".to_string(),
                })
                .unwrap();
            for _ in 0..frames_per_session {
                let Some(VideoCodecHostRequest::EncodeFrame {
                    as_a_sync_point, ..
                }) = connection.receive().unwrap()
                else {
                    panic!("every later message is a frame");
                };
                frames_seen.send((session_number, as_a_sync_point)).unwrap();
                connection
                    .send(&VideoCodecHostReply::Encode(answering(
                        VideoFrameEncodeOutcome::NotCheckedOut,
                    )))
                    .unwrap();
            }
        }
    });
    (serving, frames_seen_here)
}

#[test]
fn a_lost_session_is_opened_again_after_the_interval_and_its_first_frame_is_a_sync_point() {
    let endpoint = EndpointOfOneTest::new();
    let (serving, frames_seen) = a_stand_in_video_codec_host(&endpoint, 2, 1);
    let mut session = VideoCodecHostSession::open(NODE, &endpoint.path, an_opening()).unwrap();

    assert_eq!(
        encode(&mut session, a_frame(1)),
        Ok(VideoFrameEncodeOutcome::NotCheckedOut)
    );
    assert_eq!(frames_seen.recv().unwrap(), (0, false));

    let refusal = encode(&mut session, a_frame(2)).unwrap_err();
    assert!(
        refusal.contains("closed the session's connection")
            || refusal.contains("connection was lost"),
        "{refusal}"
    );
    let refusal = encode(&mut session, a_frame(3)).unwrap_err();
    assert_eq!(
        refusal,
        "H264Encoder: the video codec host's connection was lost, and it is opened again 1s \
         after the last opening",
        "a frame inside the reopen interval is refused without a connect"
    );

    std::thread::sleep(VIDEO_CODEC_HOST_REOPEN_INTERVAL);
    assert_eq!(
        encode(&mut session, a_frame(4)),
        Ok(VideoFrameEncodeOutcome::NotCheckedOut)
    );
    assert_eq!(
        frames_seen.recv().unwrap(),
        (1, true),
        "the first frame of a session opened again is a sync point"
    );
    serving.join().unwrap();
}

#[test]
fn a_refused_session_is_named_with_the_hosts_reason() {
    let endpoint = EndpointOfOneTest::new();
    let refusing = endpoint.served_by(move |mut listener| {
        let socket = listener.accept().unwrap();
        let mut connection = VideoCodecHostConnection::over(socket);
        let _: Option<VideoCodecHostRequest> = connection.receive().unwrap();
        connection
            .send(&VideoCodecHostReply::Refused {
                refusal: "the Vulkan Video encode device was refused".to_string(),
            })
            .unwrap();
    });
    let Some(VideoCodecRefusal::ForGood(refusal)) =
        VideoCodecHostSession::open(NODE, &endpoint.path, an_opening()).err()
    else {
        panic!("a refused session is refused for good");
    };
    assert_eq!(
        refusal,
        "H264Encoder: the video codec host refused the session: the Vulkan Video encode device was \
         refused"
    );
    refusing.join().unwrap();
}

#[test]
fn no_host_listening_is_refused_for_now_naming_the_socket() {
    let endpoint = EndpointOfOneTest::new();
    let Some(VideoCodecRefusal::ForNow(refusal)) =
        VideoCodecHostSession::open(NODE, &endpoint.path, an_opening()).err()
    else {
        panic!("a host not listening yet may listen at a later try");
    };
    assert!(
        refusal.starts_with(&format!(
            "H264Encoder: the video codec host at {} refused a connection",
            endpoint.path.display()
        )),
        "{refusal}"
    );
}

#[test]
fn a_session_the_host_refuses_for_now_is_refused_for_now() {
    let endpoint = EndpointOfOneTest::new();
    let refusing = endpoint.served_by(move |mut listener| {
        let socket = listener.accept().unwrap();
        let mut connection = VideoCodecHostConnection::over(socket);
        let _: Option<VideoCodecHostRequest> = connection.receive().unwrap();
        connection
            .send(&VideoCodecHostReply::RefusedForNow {
                refusal: "BAR1 is full".to_string(),
            })
            .unwrap();
    });
    let Some(VideoCodecRefusal::ForNow(refusal)) =
        VideoCodecHostSession::open(NODE, &endpoint.path, an_opening()).err()
    else {
        panic!("a refusal for now stays one");
    };
    assert_eq!(
        refusal,
        "H264Encoder: the video codec host refused the session for now: BAR1 is full"
    );
    refusing.join().unwrap();
}

/// A frame the host refuses for its format reaches the encoder node as the refusal that fails
/// it, naming the format; a frame only not checked out stays a skip that fails nothing.
///
/// Mental-revert: with the host answering the format as a plain `Refused`, the node takes it
/// for this frame only and the node keeps showing healthy.
#[test]
fn a_frame_refused_for_its_format_fails_the_node_and_a_skipped_frame_does_not() {
    let endpoint = EndpointOfOneTest::new();
    let refusal = "H264Encoder: surface \"pool:0\" is a rgba16_float texture; the encoder reads \
                   only rgba8_unorm, rgba8_unorm_srgb, bgra8_unorm, bgra8_unorm_srgb";
    let serving = endpoint.served_by(move |mut listener| {
        let socket = listener.accept().unwrap();
        let mut connection = VideoCodecHostConnection::over(socket);
        let _: Option<VideoCodecHostRequest> = connection.receive().unwrap();
        connection
            .send(&VideoCodecHostReply::SessionOpened {
                device_name: "stand-in".to_string(),
            })
            .unwrap();
        for outcome in [
            VideoFrameEncodeOutcome::NotCheckedOut,
            VideoFrameEncodeOutcome::RefusedForItsFormat {
                refusal: refusal.to_string(),
            },
        ] {
            let _: Option<VideoCodecHostRequest> = connection.receive().unwrap();
            connection
                .send(&VideoCodecHostReply::Encode(answering(outcome)))
                .unwrap();
        }
    });
    let mut session = VideoCodecHostSession::open(NODE, &endpoint.path, an_opening()).unwrap();

    let skipped = encode(&mut session, a_frame(1)).unwrap();
    assert_eq!(why_the_frame_sent_was_not_encoded(skipped), Ok(()));
    let refused = encode(&mut session, a_frame(2)).unwrap();
    assert_eq!(
        why_the_frame_sent_was_not_encoded(refused),
        Err(VideoFrameNotEncoded::EveryFrameOfItsProducer(
            refusal.to_string()
        ))
    );
    serving.join().unwrap();
}
