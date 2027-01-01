// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One connection to an RTMP server, from the dial to the last message of the live stream.

use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use rml_amf0::Amf0Value;
use rml_rtmp::chunk_io::{ChunkDeserializer, ChunkSerializer};
use rml_rtmp::handshake::{Handshake, HandshakeProcessResult, PeerType};
use rml_rtmp::messages::{MessagePayload, RtmpMessage, UserControlEventType};
use rml_rtmp::time::RtmpTimestamp;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};

use crate::rtmp_ingest_address::RtmpIngestAddress;

/// How long the server may take over each step of opening, and over taking what is sent to it.
const SERVER_ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
const OUTBOUND_CHUNK_BYTES: u32 = 4096;
/// What encoders name themselves in `connect`; some services refuse a name they do not know.
const FLASH_VERSION: &str = "FMLE/3.0 (compatible; Tato)";
/// The message stream commands about the connection itself travel on.
const CONNECTION_MESSAGE_STREAM: u32 = 0;

/// Why a connection did not open, or ended.
#[derive(Debug, thiserror::Error)]
pub enum RtmpConnectionFailure {
    #[error("the server's address was not found: {0}")]
    ServerNotFound(String),
    #[error("the server could not be reached: {0}")]
    ServerNotReached(io::Error),
    #[error("the secure connection failed: {0}")]
    TlsFailed(String),
    #[error("the server did not answer within {} seconds", SERVER_ANSWER_TIMEOUT.as_secs())]
    ServerDidNotAnswer,
    #[error("the live stream was closed before the server took it")]
    NoLongerWanted,
    #[error("the server closed the connection")]
    ServerClosedTheConnection,
    #[error("the connection was lost: {0}")]
    ConnectionLost(io::Error),
    #[error("the server refused the stream: {0}")]
    ServerRefused(String),
    #[error("the server broke the RTMP protocol: {0}")]
    ProtocolBroken(String),
}

impl RtmpConnectionFailure {
    fn from_io(failure: io::Error) -> Self {
        match failure.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Self::ServerDidNotAnswer,
            ErrorKind::UnexpectedEof => Self::ServerClosedTheConnection,
            ErrorKind::InvalidData => Self::TlsFailed(failure.to_string()),
            _ => Self::ConnectionLost(failure),
        }
    }

    fn protocol(failure: impl std::fmt::Display) -> Self {
        Self::ProtocolBroken(failure.to_string())
    }
}

type Result<T> = std::result::Result<T, RtmpConnectionFailure>;

/// What the server says about the live stream, ahead of its pictures and sound.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveStreamMetadata {
    pub picture_size: Option<(u32, u32)>,
    pub sound: Option<LiveStreamSound>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveStreamSound {
    pub sample_rate: u32,
    pub channel_count: u32,
}

enum ServerByteStream {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl ServerByteStream {
    fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => tls.get_ref(),
        }
    }

    fn as_reader(&mut self) -> &mut dyn Read {
        match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => tls,
        }
    }

    /// All that has arrived and was not read, without writing anything, for a connection that no
    /// longer takes what is written.
    fn read_what_has_arrived(&mut self) -> Vec<u8> {
        let mut arrived = Vec::new();
        // A read that fails ends what arrived, and keeps what was read before it.
        if self.tcp().set_nonblocking(true).is_err() {
            return arrived;
        }
        match self {
            Self::Plain(tcp) => {
                let _ = tcp.read_to_end(&mut arrived);
            }
            Self::Tls(tls) => {
                while let Ok(1..) = tls.conn.read_tls(&mut tls.sock) {
                    let opened = tls.conn.process_new_packets();
                    let _ = tls.conn.reader().read_to_end(&mut arrived);
                    if opened.is_err() {
                        break;
                    }
                }
            }
        }
        arrived
    }

    fn write_all_and_flush(&mut self, bytes: &[u8]) -> io::Result<()> {
        let writer: &mut dyn Write = match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => tls,
        };
        writer.write_all(bytes)?;
        writer.flush()
    }
}

/// What the server sent that a step of opening waits for.
#[derive(Debug, PartialEq)]
enum ServerReply {
    CommandTaken {
        transaction_id: f64,
        values: Vec<Amf0Value>,
    },
    CommandRefused {
        transaction_id: f64,
        why: String,
    },
    PublishStarted,
}

/// A connection a server has agreed to take a live stream over.
pub struct RtmpPublishConnection {
    stream: ServerByteStream,
    serializer: ChunkSerializer,
    deserializer: ChunkDeserializer,
    replies: VecDeque<ServerReply>,
    message_stream: u32,
    /// The server has agreed to take the stream.
    publishing: bool,
    stream_key: String,
    bytes_received: u64,
    bytes_acknowledged: u64,
    acknowledgment_window: Option<u64>,
}

impl RtmpPublishConnection {
    /// Dial `address` and ask to publish live under its stream key.
    ///
    /// `is_still_wanted` is asked once the socket is connected and again before the stream is
    /// published, and is handed the socket so that another thread can shut it down.
    pub fn open(
        address: &RtmpIngestAddress,
        is_still_wanted: impl Fn(&TcpStream) -> bool,
    ) -> Result<Self> {
        let go_on_if_wanted = |tcp: &TcpStream| {
            is_still_wanted(tcp)
                .then_some(())
                .ok_or(RtmpConnectionFailure::NoLongerWanted)
        };
        let tcp = dial(address)?;
        go_on_if_wanted(&tcp)?;
        let stream = if address.over_tls {
            ServerByteStream::Tls(Box::new(over_tls(tcp, &address.host)?))
        } else {
            ServerByteStream::Plain(tcp)
        };
        let mut connection = Self {
            stream,
            serializer: ChunkSerializer::new(),
            deserializer: ChunkDeserializer::new(),
            replies: VecDeque::new(),
            message_stream: CONNECTION_MESSAGE_STREAM,
            publishing: false,
            stream_key: address.stream_key.clone(),
            bytes_received: 0,
            bytes_acknowledged: 0,
            acknowledgment_window: None,
        };
        connection.shake_hands()?;
        connection.connect_to_the_application(address)?;
        go_on_if_wanted(connection.stream.tcp())?;
        connection.publish_under_the_stream_key()?;
        connection.publishing = true;
        Ok(connection)
    }

    pub fn send_metadata(&mut self, metadata: &LiveStreamMetadata) -> Result<()> {
        let mut properties = HashMap::from([(
            "encoder".to_owned(),
            Amf0Value::Utf8String("Tato".to_owned()),
        )]);
        let mut number = |name: &str, value: f64| {
            properties.insert(name.to_owned(), Amf0Value::Number(value));
        };
        if let Some((width, height)) = metadata.picture_size {
            number("width", width.into());
            number("height", height.into());
            number("videocodecid", crate::flv_tags::FLV_VIDEO_CODEC_ID_AVC);
        }
        if let Some(sound) = metadata.sound {
            number("audiocodecid", crate::flv_tags::FLV_AUDIO_CODEC_ID_AAC);
            number("audiosamplerate", sound.sample_rate.into());
            number("audiosamplesize", 16.0);
            number("audiochannels", sound.channel_count.into());
            properties.insert(
                "stereo".to_owned(),
                Amf0Value::Boolean(sound.channel_count == 2),
            );
        }
        self.send(
            RtmpMessage::Amf0Data {
                values: vec![
                    Amf0Value::Utf8String("@setDataFrame".to_owned()),
                    Amf0Value::Utf8String("onMetaData".to_owned()),
                    Amf0Value::Object(properties),
                ],
            },
            0,
            self.message_stream,
        )
    }

    pub fn send_video_tag(&mut self, tag: Bytes, timestamp_ms: u32) -> Result<()> {
        self.send(
            RtmpMessage::VideoData { data: tag },
            timestamp_ms,
            self.message_stream,
        )
    }

    pub fn send_audio_tag(&mut self, tag: Bytes, timestamp_ms: u32) -> Result<()> {
        self.send(
            RtmpMessage::AudioData { data: tag },
            timestamp_ms,
            self.message_stream,
        )
    }

    /// Read what the server has sent, without waiting, and answer it; an error once it has
    /// refused the stream or gone.
    pub fn answer_the_server(&mut self) -> Result<()> {
        let mut received = [0u8; 4096];
        loop {
            self.stream
                .tcp()
                .set_nonblocking(true)
                .map_err(RtmpConnectionFailure::from_io)?;
            let read = self.stream.as_reader().read(&mut received);
            self.stream
                .tcp()
                .set_nonblocking(false)
                .map_err(RtmpConnectionFailure::from_io)?;
            match read {
                Ok(0) => return Err(RtmpConnectionFailure::ServerClosedTheConnection),
                Ok(length) => self.take_in(&received[..length])?,
                Err(failure) if failure.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(failure) if failure.kind() == ErrorKind::Interrupted => {}
                Err(failure) => return Err(RtmpConnectionFailure::from_io(failure)),
            }
            self.replies.clear();
        }
    }

    /// Tell the server the live stream is over.
    pub fn end_the_live_stream(mut self) -> Result<()> {
        let stream_key = Amf0Value::Utf8String(self.stream_key.clone());
        self.send_command("FCUnpublish", 0.0, Amf0Value::Null, vec![stream_key])?;
        self.send_command(
            "deleteStream",
            0.0,
            Amf0Value::Null,
            vec![Amf0Value::Number(self.message_stream.into())],
        )?;
        if let ServerByteStream::Tls(tls) = &mut self.stream {
            tls.conn.send_close_notify();
            tls.flush().map_err(RtmpConnectionFailure::from_io)?;
        }
        Ok(())
    }

    fn shake_hands(&mut self) -> Result<()> {
        let mut handshake = Handshake::new(PeerType::Client);
        let opening = handshake
            .generate_outbound_p0_and_p1()
            .map_err(RtmpConnectionFailure::protocol)?;
        self.write(&opening)?;
        let deadline = Instant::now() + SERVER_ANSWER_TIMEOUT;
        let mut received = [0u8; 4096];
        loop {
            let length = self.read_before(deadline, &mut received)?;
            match handshake
                .process_bytes(&received[..length])
                .map_err(RtmpConnectionFailure::protocol)?
            {
                HandshakeProcessResult::InProgress { response_bytes } => {
                    self.write(&response_bytes)?;
                }
                HandshakeProcessResult::Completed {
                    response_bytes,
                    remaining_bytes,
                } => {
                    self.write(&response_bytes)?;
                    return self.take_in(&remaining_bytes);
                }
            }
        }
    }

    fn connect_to_the_application(&mut self, address: &RtmpIngestAddress) -> Result<()> {
        const CONNECT: f64 = 1.0;
        let text = |value: &str| Amf0Value::Utf8String(value.to_owned());
        let properties = HashMap::from([
            ("app".to_owned(), text(&address.app)),
            ("type".to_owned(), text("nonprivate")),
            ("flashVer".to_owned(), text(FLASH_VERSION)),
            ("tcUrl".to_owned(), text(&address.tc_url)),
        ]);
        self.send_command("connect", CONNECT, Amf0Value::Object(properties), vec![])?;
        self.wait_until_taken(CONNECT)?;
        let packet = self
            .serializer
            .set_max_chunk_size(OUTBOUND_CHUNK_BYTES, RtmpTimestamp::new(0))
            .map_err(RtmpConnectionFailure::protocol)?;
        self.write(&packet.bytes)
    }

    fn publish_under_the_stream_key(&mut self) -> Result<()> {
        const RELEASE_STREAM: f64 = 2.0;
        const FC_PUBLISH: f64 = 3.0;
        const CREATE_STREAM: f64 = 4.0;
        const PUBLISH: f64 = 5.0;
        let stream_key = Amf0Value::Utf8String(self.stream_key.clone());
        // Neither answer is waited for: some services want both sent, and others know neither.
        self.send_command(
            "releaseStream",
            RELEASE_STREAM,
            Amf0Value::Null,
            vec![stream_key.clone()],
        )?;
        self.send_command(
            "FCPublish",
            FC_PUBLISH,
            Amf0Value::Null,
            vec![stream_key.clone()],
        )?;
        self.send_command("createStream", CREATE_STREAM, Amf0Value::Null, vec![])?;
        self.message_stream = match self.wait_until_taken(CREATE_STREAM)?.first() {
            Some(Amf0Value::Number(message_stream)) => *message_stream as u32,
            other => {
                return Err(RtmpConnectionFailure::ProtocolBroken(format!(
                    "it answered createStream with {other:?}, which is no stream number"
                )));
            }
        };
        let message_stream = self.message_stream;
        self.send(
            RtmpMessage::Amf0Command {
                command_name: "publish".to_owned(),
                transaction_id: PUBLISH,
                command_object: Amf0Value::Null,
                additional_arguments: vec![stream_key, Amf0Value::Utf8String("live".to_owned())],
            },
            0,
            message_stream,
        )?;
        self.wait_for(|reply| match reply {
            ServerReply::PublishStarted => Some(Ok(())),
            // Some servers refuse `publish` without saying which command they refuse.
            ServerReply::CommandRefused {
                transaction_id,
                why,
            } if transaction_id == PUBLISH || transaction_id == 0.0 => {
                Some(Err(RtmpConnectionFailure::ServerRefused(why)))
            }
            _ => None,
        })
    }

    fn wait_until_taken(&mut self, awaited: f64) -> Result<Vec<Amf0Value>> {
        self.wait_for(|reply| match reply {
            ServerReply::CommandTaken {
                transaction_id,
                values,
            } if transaction_id == awaited => Some(Ok(values)),
            ServerReply::CommandRefused {
                transaction_id,
                why,
            } if transaction_id == awaited => Some(Err(RtmpConnectionFailure::ServerRefused(why))),
            _ => None,
        })
    }

    fn wait_for<T>(
        &mut self,
        mut answer_in: impl FnMut(ServerReply) -> Option<Result<T>>,
    ) -> Result<T> {
        let deadline = Instant::now() + SERVER_ANSWER_TIMEOUT;
        let mut received = [0u8; 4096];
        loop {
            while let Some(reply) = self.replies.pop_front() {
                if let Some(answer) = answer_in(reply) {
                    return answer;
                }
            }
            let length = self.read_before(deadline, &mut received)?;
            self.take_in(&received[..length])?;
        }
    }

    /// Bytes from the server, at least one, unless `deadline` comes first.
    fn read_before(&mut self, deadline: Instant, received: &mut [u8]) -> Result<usize> {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(RtmpConnectionFailure::ServerDidNotAnswer);
            }
            self.stream
                .tcp()
                .set_read_timeout(Some(remaining))
                .map_err(RtmpConnectionFailure::from_io)?;
            match self.stream.as_reader().read(received) {
                Ok(0) => return Err(RtmpConnectionFailure::ServerClosedTheConnection),
                Ok(length) => return Ok(length),
                Err(failure) if failure.kind() == ErrorKind::Interrupted => {}
                Err(failure) => return Err(RtmpConnectionFailure::from_io(failure)),
            }
        }
    }

    /// Take in bytes of the server's chunks: answer what is about the connection, and keep the
    /// replies a step of opening waits for.
    fn take_in(&mut self, received: &[u8]) -> Result<()> {
        self.bytes_received += received.len() as u64;
        let mut unread = received;
        while let Some(payload) = self
            .deserializer
            .get_next_message(unread)
            .map_err(RtmpConnectionFailure::protocol)?
        {
            unread = &[];
            if ServerCommand::is_carried_by(&payload) {
                match ServerCommand::read(&payload) {
                    Ok(command) => self.take_in_command(command)?,
                    // No command is waited for by then, so one that does not read ends nothing.
                    Err(_) if self.publishing => {}
                    Err(failure) => return Err(failure),
                }
            } else if let Ok(message) = payload.to_rtmp_message() {
                // One that does not read is an event this publisher has no use for.
                self.take_in_message(message)?;
            }
        }
        self.acknowledge_what_was_received()
    }

    fn take_in_message(&mut self, message: RtmpMessage) -> Result<()> {
        match message {
            RtmpMessage::SetChunkSize { size } => self
                .deserializer
                .set_max_chunk_size(size as usize)
                .map_err(RtmpConnectionFailure::protocol),
            RtmpMessage::WindowAcknowledgement { size } => {
                self.acknowledgment_window = Some(u64::from(size));
                Ok(())
            }
            RtmpMessage::UserControl {
                event_type: UserControlEventType::PingRequest,
                timestamp,
                ..
            } => self.send(
                RtmpMessage::UserControl {
                    event_type: UserControlEventType::PingResponse,
                    stream_id: None,
                    buffer_length: None,
                    timestamp,
                },
                0,
                CONNECTION_MESSAGE_STREAM,
            ),
            _ => Ok(()),
        }
    }

    fn take_in_command(&mut self, command: ServerCommand) -> Result<()> {
        let ServerCommand {
            name,
            transaction_id,
            values,
        } = command;
        match name.as_str() {
            "_result" => self.replies.push_back(ServerReply::CommandTaken {
                transaction_id,
                // The first value is the command's own object.
                values: values.into_iter().skip(1).collect(),
            }),
            "_error" => {
                let why = values.iter().find_map(ServerStatus::read).map_or_else(
                    || "it gave no reason".to_owned(),
                    |status| status.to_string(),
                );
                self.replies.push_back(ServerReply::CommandRefused {
                    transaction_id,
                    why,
                });
            }
            "onStatus" => match values.iter().find_map(ServerStatus::read) {
                Some(status) if status.is_a_refusal() => {
                    return Err(RtmpConnectionFailure::ServerRefused(status.to_string()));
                }
                Some(status) if status.code == "NetStream.Publish.Start" => {
                    self.replies.push_back(ServerReply::PublishStarted);
                }
                _ => {}
            },
            "close" => return Err(RtmpConnectionFailure::ServerClosedTheConnection),
            _ => {}
        }
        Ok(())
    }

    fn acknowledge_what_was_received(&mut self) -> Result<()> {
        let owed = self.bytes_received - self.bytes_acknowledged;
        if self
            .acknowledgment_window
            .is_none_or(|window| owed < window)
        {
            return Ok(());
        }
        self.bytes_acknowledged = self.bytes_received;
        self.send(
            RtmpMessage::Acknowledgement {
                // The count wraps, as RTMP defines it to.
                sequence_number: self.bytes_received as u32,
            },
            0,
            CONNECTION_MESSAGE_STREAM,
        )
    }

    fn send_command(
        &mut self,
        command_name: &str,
        transaction_id: f64,
        command_object: Amf0Value,
        additional_arguments: Vec<Amf0Value>,
    ) -> Result<()> {
        self.send(
            RtmpMessage::Amf0Command {
                command_name: command_name.to_owned(),
                transaction_id,
                command_object,
                additional_arguments,
            },
            0,
            CONNECTION_MESSAGE_STREAM,
        )
    }

    fn send(&mut self, message: RtmpMessage, timestamp_ms: u32, message_stream: u32) -> Result<()> {
        let payload = message
            .into_message_payload(RtmpTimestamp::new(timestamp_ms), message_stream)
            .map_err(RtmpConnectionFailure::protocol)?;
        let packet = self
            .serializer
            .serialize(&payload, false, false)
            .map_err(RtmpConnectionFailure::protocol)?;
        self.write(&packet.bytes)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.stream.write_all_and_flush(bytes).map_err(|failure| {
            self.refusal_that_has_arrived()
                .unwrap_or_else(|| RtmpConnectionFailure::from_io(failure))
        })
    }

    /// The refusal a server sent before it hung up on what was being written.
    fn refusal_that_has_arrived(&mut self) -> Option<RtmpConnectionFailure> {
        let arrived = self.stream.read_what_has_arrived();
        match self.take_in(&arrived) {
            Err(refusal @ RtmpConnectionFailure::ServerRefused(_)) => Some(refusal),
            _ => None,
        }
    }
}

/// A command from the server, which may carry as little as its name.
///
/// Read here, because `rml_rtmp` panics on a command of fewer than three values.
struct ServerCommand {
    name: String,
    transaction_id: f64,
    values: Vec<Amf0Value>,
}

impl ServerCommand {
    const AMF0_COMMAND: u8 = 20;
    const AMF3_COMMAND: u8 = 17;

    fn is_carried_by(payload: &MessagePayload) -> bool {
        matches!(payload.type_id, Self::AMF0_COMMAND | Self::AMF3_COMMAND)
    }

    fn read(payload: &MessagePayload) -> Result<Self> {
        let mut bytes: &[u8] = match (payload.type_id, payload.data.first()) {
            // AMF0 behind a zero, whatever its type says.
            (Self::AMF3_COMMAND, Some(0)) => &payload.data[1..],
            _ => &payload.data,
        };
        let mut values = rml_amf0::deserialize(&mut bytes)
            .map_err(RtmpConnectionFailure::protocol)?
            .into_iter();
        let Some(Amf0Value::Utf8String(name)) = values.next() else {
            return Err(RtmpConnectionFailure::ProtocolBroken(
                "it sent a command with no name".to_owned(),
            ));
        };
        let transaction_id = match values.next() {
            Some(Amf0Value::Number(transaction_id)) => transaction_id,
            _ => 0.0,
        };
        Ok(Self {
            name,
            transaction_id,
            values: values.collect(),
        })
    }
}

/// The status object a server answers with: a level, a code and its own words.
struct ServerStatus {
    level: String,
    code: String,
    description: String,
}

impl ServerStatus {
    fn read(value: &Amf0Value) -> Option<Self> {
        let Amf0Value::Object(properties) = value else {
            return None;
        };
        let text = |name: &str| match properties.get(name) {
            Some(Amf0Value::Utf8String(text)) => text.clone(),
            _ => String::new(),
        };
        let status = Self {
            level: text("level"),
            code: text("code"),
            description: text("description"),
        };
        (!status.code.is_empty() || !status.description.is_empty()).then_some(status)
    }

    fn is_a_refusal(&self) -> bool {
        self.level == "error"
    }
}

impl std::fmt::Display for ServerStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.description.as_str(), self.code.as_str()) {
            ("", code) => formatter.write_str(code),
            (description, "") => formatter.write_str(description),
            (description, code) => write!(formatter, "{description} ({code})"),
        }
    }
}

fn dial(address: &RtmpIngestAddress) -> Result<TcpStream> {
    let socket_addresses = (address.host.as_str(), address.port)
        .to_socket_addrs()
        .map_err(|failure| RtmpConnectionFailure::ServerNotFound(failure.to_string()))?;
    let mut last_failure = None;
    for socket_address in socket_addresses {
        match TcpStream::connect_timeout(&socket_address, SERVER_ANSWER_TIMEOUT) {
            Ok(tcp) => {
                tcp.set_nodelay(true)
                    .and_then(|()| tcp.set_read_timeout(Some(SERVER_ANSWER_TIMEOUT)))
                    .and_then(|()| tcp.set_write_timeout(Some(SERVER_ANSWER_TIMEOUT)))
                    .map_err(RtmpConnectionFailure::from_io)?;
                return Ok(tcp);
            }
            Err(failure) => last_failure = Some(failure),
        }
    }
    Err(last_failure.map_or_else(
        || RtmpConnectionFailure::ServerNotFound("it has no address".to_owned()),
        RtmpConnectionFailure::ServerNotReached,
    ))
}

fn over_tls(tcp: TcpStream, host: &str) -> Result<StreamOwned<ClientConnection, TcpStream>> {
    let tls_failed =
        |failure: &dyn std::fmt::Display| RtmpConnectionFailure::TlsFailed(failure.to_string());
    let roots = this_computers_certificate_authorities();
    if roots.is_empty() {
        return Err(RtmpConnectionFailure::TlsFailed(
            "this computer has no certificate authorities to check the server against".to_owned(),
        ));
    }
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|failure| tls_failed(&failure))?
            .with_root_certificates(roots)
            .with_no_client_auth();
    let server_name =
        ServerName::try_from(host.to_owned()).map_err(|failure| tls_failed(&failure))?;
    let connection = ClientConnection::new(Arc::new(config), server_name)
        .map_err(|failure| tls_failed(&failure))?;
    let mut tls = StreamOwned::new(connection, tcp);
    // Handshaken here, so a certificate that does not check out is named as such.
    while tls.conn.is_handshaking() {
        tls.conn
            .complete_io(&mut tls.sock)
            .map_err(RtmpConnectionFailure::from_io)?;
    }
    Ok(tls)
}

fn this_computers_certificate_authorities() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    #[cfg(test)]
    roots.add_parsable_certificates([crate::rtmp_publish_loopback::localhost_certificate()]);
    roots
}
