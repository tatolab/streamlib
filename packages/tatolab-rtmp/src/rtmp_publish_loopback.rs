// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The publisher against an RTMP server on this machine.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use rcgen::{CertifiedKey, KeyPair};
use rml_amf0::Amf0Value;
use rml_rtmp::chunk_io::ChunkSerializer;
use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
use rml_rtmp::messages::{MessagePayload, RtmpMessage};
use rml_rtmp::sessions::{
    ServerSession, ServerSessionConfig, ServerSessionEvent, ServerSessionResult, StreamMetadata,
};
use rml_rtmp::time::RtmpTimestamp;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

use crate::flv_tags::tests::a_keyframe;
use crate::live_media_queue::{AacConfiguration, LiveMedia, LiveTracks, StampedLiveMedia};
use crate::live_stream_publisher::LiveStreamPublisher;
use crate::rtmp_ingest_address::RtmpIngestAddress;
use crate::rtmp_publish_connection::{RtmpConnectionFailure, RtmpPublishConnection};

const STREAM_KEY: &str = "stream-12?expire=9&sign=ab";
const REFUSED_CODE: &str = "NetStream.Publish.BadName";
const WAIT_FOR_THE_SERVER: Duration = Duration::from_secs(20);

#[derive(Debug)]
enum HeardByTheServer {
    PublishAsked { app: String, stream_key: String },
    Metadata(StreamMetadata),
    Video { timestamp_ms: u32, tag: Vec<u8> },
    Audio { timestamp_ms: u32, tag: Vec<u8> },
    StreamEnded,
}

/// What the server does with the connections it takes, in turn.
#[derive(Clone, Copy)]
enum ServerBehavior {
    TakeTheStream,
    RefuseTheStreamWithAStatus,
    RefuseTheStreamWithAnUnnumberedError,
    /// Take the stream, and hang up at the first picture of it.
    HangUpAtTheFirstPicture,
    /// Take the stream, then refuse it and hang up with media unread.
    RefuseTheStreamAfterTakingIt,
}

trait ReadWrite: Read + Write + Send {}
impl<Stream: Read + Write + Send> ReadWrite for Stream {}

struct StandInRtmpServer {
    port: u16,
    heard: Receiver<HeardByTheServer>,
}

impl StandInRtmpServer {
    fn start(behaviors: Vec<ServerBehavior>, tls: Option<Arc<ServerConfig>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let port = listener.local_addr().expect("an address").port();
        let (say, heard) = channel();
        std::thread::spawn(move || {
            for behavior in behaviors {
                let Ok((tcp, _)) = listener.accept() else {
                    return;
                };
                tcp.set_nodelay(true).expect("sends at once");
                let stream: Box<dyn ReadWrite> = match &tls {
                    None => Box::new(tcp),
                    Some(config) => Box::new(StreamOwned::new(
                        ServerConnection::new(config.clone()).expect("a TLS connection"),
                        tcp,
                    )),
                };
                serve_one_connection(stream, behavior, &say);
            }
        });
        Self { port, heard }
    }

    fn address(&self, scheme: &str, host: &str) -> RtmpIngestAddress {
        RtmpIngestAddress::parse(
            &format!("{scheme}://{host}:{}/game/", self.port),
            STREAM_KEY,
        )
        .unwrap_or_else(|refusal| panic!("refused: {refusal}"))
    }

    fn hears(&self) -> HeardByTheServer {
        self.heard
            .recv_timeout(WAIT_FOR_THE_SERVER)
            .expect("the server hears from the publisher")
    }
}

fn serve_one_connection(
    mut stream: Box<dyn ReadWrite>,
    behavior: ServerBehavior,
    say: &Sender<HeardByTheServer>,
) {
    let mut handshake = Handshake::new(PeerType::Server);
    let mut received = [0u8; 4096];
    let mut unread = loop {
        let Ok(length @ 1..) = stream.read(&mut received) else {
            return;
        };
        match handshake
            .process_bytes(&received[..length])
            .expect("a handshake")
        {
            HandshakeProcessResult::InProgress { response_bytes } => {
                stream.write_all(&response_bytes).expect("writes");
            }
            HandshakeProcessResult::Completed {
                response_bytes,
                remaining_bytes,
            } => {
                stream.write_all(&response_bytes).expect("writes");
                break remaining_bytes;
            }
        }
        stream.flush().expect("flushes");
    };
    let (mut session, opening) =
        ServerSession::new(ServerSessionConfig::new()).expect("a server session");
    let mut results = opening;
    let mut app = String::new();
    loop {
        results.extend(session.handle_input(&unread).expect("RTMP chunks"));
        while !results.is_empty() {
            match results.remove(0) {
                ServerSessionResult::OutboundResponse(packet) => {
                    if stream.write_all(&packet.bytes).is_err() {
                        return;
                    }
                }
                ServerSessionResult::RaisedEvent(event) => match event {
                    ServerSessionEvent::ConnectionRequested {
                        request_id,
                        app_name,
                    } => {
                        app = app_name;
                        results.extend(session.accept_request(request_id).expect("accepts"));
                    }
                    ServerSessionEvent::PublishStreamRequested {
                        request_id,
                        stream_key,
                        ..
                    } => {
                        let _ = say.send(HeardByTheServer::PublishAsked {
                            app: app.clone(),
                            stream_key: stream_key.clone(),
                        });
                        stream
                            .write_all(&a_command_that_is_only_a_name())
                            .expect("writes");
                        let why = format!("{stream_key} has expired");
                        match behavior {
                            ServerBehavior::RefuseTheStreamWithAStatus => {
                                let refusal = a_refusing_status(&why);
                                stream.write_all(&refusal).expect("writes");
                            }
                            ServerBehavior::RefuseTheStreamWithAnUnnumberedError => results.extend(
                                session
                                    .reject_request(request_id, REFUSED_CODE, &why)
                                    .expect("refuses"),
                            ),
                            ServerBehavior::TakeTheStream
                            | ServerBehavior::HangUpAtTheFirstPicture => {
                                results
                                    .extend(session.accept_request(request_id).expect("accepts"));
                            }
                            ServerBehavior::RefuseTheStreamAfterTakingIt => {
                                for result in session.accept_request(request_id).expect("accepts") {
                                    if let ServerSessionResult::OutboundResponse(packet) = result {
                                        stream.write_all(&packet.bytes).expect("writes");
                                    }
                                }
                                stream.flush().expect("flushes");
                                // Media piles up unread meanwhile, so hanging up resets the
                                // connection.
                                std::thread::sleep(Duration::from_millis(200));
                                stream.write_all(&a_refusing_status(&why)).expect("writes");
                                stream.flush().expect("flushes");
                                return;
                            }
                        }
                    }
                    ServerSessionEvent::StreamMetadataChanged { metadata, .. } => {
                        let _ = say.send(HeardByTheServer::Metadata(metadata));
                    }
                    ServerSessionEvent::VideoDataReceived {
                        data, timestamp, ..
                    } => {
                        let is_a_picture = data[1] == 1;
                        let _ = say.send(HeardByTheServer::Video {
                            timestamp_ms: timestamp.value,
                            tag: data.to_vec(),
                        });
                        if is_a_picture
                            && matches!(behavior, ServerBehavior::HangUpAtTheFirstPicture)
                        {
                            return;
                        }
                    }
                    ServerSessionEvent::AudioDataReceived {
                        data, timestamp, ..
                    } => {
                        let _ = say.send(HeardByTheServer::Audio {
                            timestamp_ms: timestamp.value,
                            tag: data.to_vec(),
                        });
                    }
                    ServerSessionEvent::PublishStreamFinished { .. } => {
                        let _ = say.send(HeardByTheServer::StreamEnded);
                    }
                    _ => {}
                },
                ServerSessionResult::UnhandleableMessageReceived(_) => {}
            }
        }
        let _ = stream.flush();
        let Ok(length @ 1..) = stream.read(&mut received) else {
            return;
        };
        unread = received[..length].to_vec();
    }
}

/// The `onFCPublish` some servers answer `FCPublish` with, ffmpeg's among them.
fn a_command_that_is_only_a_name() -> Vec<u8> {
    const AMF0_COMMAND: u8 = 20;
    let payload = MessagePayload {
        timestamp: RtmpTimestamp::new(0),
        type_id: AMF0_COMMAND,
        message_stream_id: 0,
        data: rml_amf0::serialize(&vec![Amf0Value::Utf8String("onFCPublish".to_owned())])
            .expect("a name")
            .into(),
    };
    ChunkSerializer::new()
        .serialize(&payload, true, false)
        .expect("chunks")
        .bytes
}

/// An `onStatus` command that refuses the stream, in chunks a session in progress can carry.
fn a_refusing_status(description: &str) -> Vec<u8> {
    let text = |value: &str| Amf0Value::Utf8String(value.to_owned());
    let payload = RtmpMessage::Amf0Command {
        command_name: "onStatus".to_owned(),
        transaction_id: 0.0,
        command_object: Amf0Value::Null,
        additional_arguments: vec![Amf0Value::Object(HashMap::from([
            ("level".to_owned(), text("error")),
            ("code".to_owned(), text(REFUSED_CODE)),
            ("description".to_owned(), text(description)),
        ]))],
    }
    .into_message_payload(RtmpTimestamp::new(0), 1)
    .expect("a payload");
    let mut serializer = ChunkSerializer::new();
    // Longer chunks than any status, as the session has already agreed on.
    serializer
        .set_max_chunk_size(4096, RtmpTimestamp::new(0))
        .expect("a chunk size");
    serializer
        .serialize(&payload, true, false)
        .expect("chunks")
        .bytes
}

const PICTURE_AND_SOUND: LiveTracks = LiveTracks {
    video: true,
    audio: true,
};
const PICTURE_ALONE: LiveTracks = LiveTracks {
    video: true,
    audio: false,
};

fn picture(at_ms: i64, keyframe: bool) -> StampedLiveMedia {
    StampedLiveMedia {
        media: LiveMedia::Picture {
            access_unit: if keyframe {
                a_keyframe()
            } else {
                vec![0, 0, 0, 1, 0x41, 0x9a, 0x21]
            },
            keyframe,
        },
        timestamp_ns: 7_000_000_000 + at_ms * 1_000_000,
    }
}

fn sound(at_ms: i64) -> StampedLiveMedia {
    StampedLiveMedia {
        media: LiveMedia::Sound {
            // Longer than one chunk, as a picture is.
            access_unit: vec![0x21; 5_000],
            configuration: Arc::new(AacConfiguration {
                audio_specific_config: vec![0x11, 0x90],
                sample_rate: 48_000,
                channel_count: 2,
            }),
        },
        timestamp_ns: 7_000_000_000 + at_ms * 1_000_000,
    }
}

fn start(address: RtmpIngestAddress) -> LiveStreamPublisher {
    LiveStreamPublisher::start(address, PICTURE_AND_SOUND).expect("a thread")
}

fn failure_of(publisher: &LiveStreamPublisher) -> String {
    let deadline = Instant::now() + WAIT_FOR_THE_SERVER;
    loop {
        if let Some(failure) = publisher.not_live_because() {
            return failure;
        }
        assert!(Instant::now() < deadline, "the publisher never failed");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn assert_the_live_stream_arrives(server: &StandInRtmpServer, publisher: &LiveStreamPublisher) {
    for media in [
        sound(-10),
        picture(0, true),
        sound(11),
        picture(33, false),
        sound(32),
        sound(54),
        // Later than the last sound, which lets that sound go.
        picture(66, false),
    ] {
        publisher.publish(media);
    }
    match server.hears() {
        HeardByTheServer::PublishAsked { app, stream_key } => {
            assert_eq!((app.as_str(), stream_key.as_str()), ("game", STREAM_KEY));
        }
        other => panic!("{other:?}"),
    }
    match server.hears() {
        HeardByTheServer::Metadata(metadata) => {
            assert_eq!(
                (metadata.video_width, metadata.video_height),
                (Some(1920), Some(1080))
            );
            assert_eq!(metadata.audio_sample_rate, Some(48_000));
            assert_eq!(metadata.audio_is_stereo, Some(true));
        }
        other => panic!("{other:?}"),
    }
    let heard: Vec<(char, u32, u8)> = (0..7)
        .map(|_| match server.hears() {
            HeardByTheServer::Video { timestamp_ms, tag } => ('v', timestamp_ms, tag[1]),
            HeardByTheServer::Audio { timestamp_ms, tag } => {
                assert!(tag[1] == 0 || tag.len() == 5_002);
                ('a', timestamp_ms, tag[1])
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        heard,
        [
            ('v', 0, 0),
            ('v', 0, 1),
            ('a', 11, 0),
            ('a', 11, 1),
            ('a', 32, 1),
            ('v', 33, 1),
            ('a', 54, 1),
        ],
        "each track's configuration comes first, then its media in the order of its stamps"
    );
}

#[test]
fn a_live_stream_reaches_the_server_with_picture_and_sound_in_step_and_is_ended() {
    let server = StandInRtmpServer::start(vec![ServerBehavior::TakeTheStream], None);
    let publisher = start(server.address("rtmp", "127.0.0.1"));
    assert_the_live_stream_arrives(&server, &publisher);
    publisher.close();
    loop {
        if matches!(server.hears(), HeardByTheServer::StreamEnded) {
            break;
        }
    }
    assert_eq!(publisher.not_live_because(), None);
}

#[test]
fn a_refused_stream_says_why_in_the_servers_words_without_the_stream_key() {
    for behavior in [
        ServerBehavior::RefuseTheStreamWithAStatus,
        ServerBehavior::RefuseTheStreamWithAnUnnumberedError,
    ] {
        let server = StandInRtmpServer::start(vec![behavior], None);
        let publisher = start(server.address("rtmp", "127.0.0.1"));
        publisher.publish(picture(0, true));
        let failure = failure_of(&publisher);
        assert!(
            failure.contains("<hidden> has expired (NetStream.Publish.BadName)"),
            "{failure}"
        );
        assert!(!failure.contains("stream-12"), "{failure}");
        publisher.close();
    }
}

#[test]
fn a_stream_refused_after_it_was_taken_says_why_in_the_servers_words() {
    for (scheme, host, tls) in [
        ("rtmp", "127.0.0.1", None),
        ("rtmps", "localhost", Some(tls_for_localhost())),
    ] {
        for _ in 0..5 {
            let server = StandInRtmpServer::start(
                vec![ServerBehavior::RefuseTheStreamAfterTakingIt],
                tls.clone(),
            );
            let publisher = LiveStreamPublisher::start(server.address(scheme, host), PICTURE_ALONE)
                .expect("a thread");
            let deadline = Instant::now() + WAIT_FOR_THE_SERVER;
            let mut at_ms = 0;
            let failure = loop {
                publisher.publish(picture(at_ms, at_ms == 0));
                at_ms += 2;
                if let Some(failure) = publisher.not_live_because() {
                    break failure;
                }
                assert!(Instant::now() < deadline, "the publisher never failed");
                std::thread::sleep(Duration::from_millis(2));
            };
            assert!(
                failure.contains("<hidden> has expired (NetStream.Publish.BadName)"),
                "{scheme}: {failure}"
            );
            publisher.close();
        }
    }
}

#[test]
fn a_track_that_runs_behind_keeps_its_own_stamps() {
    for (pictures_behind_ms, sounds_behind_ms) in [(700, 0), (0, 700)] {
        let server = StandInRtmpServer::start(vec![ServerBehavior::TakeTheStream], None);
        let publisher = start(server.address("rtmp", "127.0.0.1"));
        let started = Instant::now();
        for now_ms in (0..2_000).step_by(20) {
            let due = Duration::from_millis(now_ms as u64);
            std::thread::sleep(due.saturating_sub(started.elapsed()));
            if now_ms >= pictures_behind_ms {
                let at_ms = now_ms - pictures_behind_ms;
                publisher.publish(picture(at_ms, at_ms == 0));
            }
            if now_ms >= sounds_behind_ms {
                publisher.publish(sound(now_ms - sounds_behind_ms));
            }
        }
        let (mut pictures_ms, mut sounds_ms) = (Vec::new(), Vec::new());
        while let Ok(heard) = server.heard.recv_timeout(Duration::from_millis(300)) {
            match heard {
                HeardByTheServer::Video { timestamp_ms, tag } if tag[1] == 1 => {
                    pictures_ms.push(timestamp_ms);
                }
                HeardByTheServer::Audio { timestamp_ms, tag } if tag[1] == 1 => {
                    sounds_ms.push(timestamp_ms);
                }
                _ => {}
            }
        }
        for stamps_ms in [pictures_ms, sounds_ms] {
            assert!(stamps_ms.len() > 40, "{}", stamps_ms.len());
            assert!(
                stamps_ms.windows(2).all(|pair| pair[1] - pair[0] == 20) && stamps_ms[0] % 20 == 0,
                "{stamps_ms:?}"
            );
        }
        publisher.close();
    }
}

#[test]
fn a_dropped_connection_is_dialed_again_and_starts_at_a_keyframe() {
    let server = StandInRtmpServer::start(
        vec![
            ServerBehavior::HangUpAtTheFirstPicture,
            ServerBehavior::TakeTheStream,
        ],
        None,
    );
    let publisher = LiveStreamPublisher::start(server.address("rtmp", "127.0.0.1"), PICTURE_ALONE)
        .expect("a thread");
    publisher.publish(picture(0, true));
    let failure = failure_of(&publisher);
    assert!(
        failure.contains("Trying 127.0.0.1 again in 1 s"),
        "{failure}"
    );

    publisher.publish(picture(33, false));
    publisher.publish(picture(66, true));
    publisher.publish(picture(99, false));
    let mut asked = 0;
    let mut pictures_after_the_drop = Vec::new();
    while pictures_after_the_drop.len() < 3 {
        match server.hears() {
            HeardByTheServer::PublishAsked { .. } => asked += 1,
            HeardByTheServer::Video { timestamp_ms, tag } if asked == 2 => {
                pictures_after_the_drop.push((timestamp_ms, tag[0], tag[1]));
            }
            _ => {}
        }
    }
    assert_eq!(
        pictures_after_the_drop,
        [(0, 0x17, 0), (0, 0x17, 1), (33, 0x27, 1)]
    );
    publisher.close();
}

#[test]
fn a_stream_closed_while_it_is_dialed_is_never_published() {
    let server = StandInRtmpServer::start(vec![ServerBehavior::TakeTheStream], None);
    let asked = Cell::new(0);
    let opened = RtmpPublishConnection::open(&server.address("rtmp", "127.0.0.1"), |_| {
        asked.set(asked.get() + 1);
        asked.get() == 1
    });
    assert!(matches!(
        opened.err(),
        Some(RtmpConnectionFailure::NoLongerWanted)
    ));
    assert_eq!(asked.get(), 2);
    assert!(
        server
            .heard
            .recv_timeout(Duration::from_millis(300))
            .is_err()
    );
}

#[test]
fn a_server_that_never_answers_does_not_hold_up_closing() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
    let port = listener.local_addr().expect("an address").port();
    let address = RtmpIngestAddress::parse(&format!("rtmp://127.0.0.1:{port}/live"), "key")
        .unwrap_or_else(|refusal| panic!("refused: {refusal}"));
    let publisher = start(address);
    publisher.publish(picture(0, true));
    let held: TcpStream = listener.accept().expect("is dialed").0;
    let closing = Instant::now();
    publisher.close();
    assert!(closing.elapsed() < Duration::from_secs(5));
    drop(held);
}

fn certified_localhost() -> &'static CertifiedKey<KeyPair> {
    static CERTIFIED: OnceLock<CertifiedKey<KeyPair>> = OnceLock::new();
    CERTIFIED.get_or_init(|| {
        rcgen::generate_simple_self_signed(["localhost".to_owned()]).expect("a certificate")
    })
}

/// The certificate the stand-in server shows, which the publisher under test trusts.
pub fn localhost_certificate() -> CertificateDer<'static> {
    certified_localhost().cert.der().clone()
}

fn tls_for_localhost() -> Arc<ServerConfig> {
    Arc::new(
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .with_no_client_auth()
            .with_single_cert(
                vec![localhost_certificate()],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                    certified_localhost().signing_key.serialize_der(),
                )),
            )
            .expect("the certificate serves"),
    )
}

#[test]
fn a_live_stream_goes_over_tls_and_only_to_the_server_the_certificate_names() {
    let tls = tls_for_localhost();
    let server = StandInRtmpServer::start(vec![ServerBehavior::TakeTheStream], Some(tls.clone()));
    let publisher = start(server.address("rtmps", "localhost"));
    assert_the_live_stream_arrives(&server, &publisher);
    publisher.close();

    let server = StandInRtmpServer::start(vec![ServerBehavior::TakeTheStream], Some(tls));
    let publisher = start(server.address("rtmps", "127.0.0.1"));
    publisher.publish(picture(0, true));
    let failure = failure_of(&publisher);
    assert!(failure.contains("secure connection failed"), "{failure}");
    publisher.close();
}
