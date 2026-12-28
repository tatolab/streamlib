// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The protocol between a `BrowserSource` node and the machine's browser host.
//!
//! Each node opens one connection to the host per tab, over a Unix socket or a
//! Windows named pipe. Every message is a little-endian `u32` byte length, then
//! that many bytes of one msgpack-encoded message. A descriptor a message
//! carries over a Unix socket rides as `SCM_RIGHTS` on the write that sends the
//! message's first byte; a named pipe carries none, so the host opens a handle
//! in the node's process and the message names its value there. The node's first
//! message is [`TabProtocolMessageFromNode::OpenTab`]; a host that speaks
//! another [`TAB_PROTOCOL_VERSION`] refuses it by name.

mod browser_host_tab_frame_slots;
mod d3d11_texture_opened_in_the_node;
#[cfg(target_os = "macos")]
mod painted_iosurface_mach_channel;
mod shared_memory_of_the_frame_slots;
mod tab_connection;
mod tab_protocol_socket;

pub use browser_host_tab_frame_slots::{
    BrowserHostTabFrameSlots, FRAME_SLOT_BYTES_PER_PIXEL, frame_slot_byte_size,
};
pub use d3d11_texture_opened_in_the_node::D3D11TextureOpenedInTheNode;
#[cfg(target_os = "macos")]
pub use painted_iosurface_mach_channel::{
    PaintedIOSurfaceReceiverOfTheNode, PaintedIOSurfaceSenderOfTheBrowserHost,
    RetainedPaintedIOSurface,
};
pub use shared_memory_of_the_frame_slots::SharedMemoryHandedOver;
#[cfg(any(test, feature = "test-support"))]
pub use tab_connection::a_pair_of_tab_connections;
pub use tab_connection::{
    DescriptorAMessageBrought, DescriptorLentToAMessage, TabConnection, TabConnectionListener,
    connect_to_the_browser_host,
};
pub use tab_protocol_socket::{
    MOST_TAB_PROTOCOL_MESSAGE_BYTES, TabProtocolMessageReader, TabProtocolMessageWriter,
    TabProtocolSocketFailure,
};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The protocol version this build speaks; a peer speaking another is refused.
pub const TAB_PROTOCOL_VERSION: u32 = 7;

/// The shared service name a node leases the browser host by.
pub const BROWSER_HOST_SHARED_NATIVE_SERVICE_NAME: &str = "browser-host";

/// What kind of `MediaStreamTrack` a page input becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageInputTrackKind {
    Video,
    Audio,
}

/// One wired input: element `index` of the node's input array `group`, its
/// port `group.index.member`, which the page reaches as
/// `window.tatolab.inputTrack(group, index)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageInputTrack {
    pub input_port_name: String,
    pub kind: PageInputTrackKind,
}

impl PageInputTrack {
    /// The array and the index of the element this input is, `("audio_in", 0)`
    /// for `audio_in.0.audio`; `None` for a port no element of an array names.
    pub fn array_element(&self) -> Option<(&str, usize)> {
        let mut parts = self.input_port_name.splitn(3, '.');
        let group = parts.next()?;
        let index = parts.next()?.parse().ok()?;
        parts.next()?;
        Some((group, index))
    }
}

/// The most inputs one page may be handed.
pub const MOST_PAGE_INPUT_TRACKS_PER_TAB: usize = 16;

/// The most elements one array of page inputs may hold, wired or not, as a pin group holds.
pub const MOST_PAGE_INPUT_ELEMENTS_PER_ARRAY: u32 = 64;

/// What a node asks the host for a page with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowserHostTabRequest {
    /// The project the node belongs to; its tabs share one CEF profile.
    pub tenant_project_id: String,
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
    pub transparent_background: bool,
    pub audio_sample_rate: u32,
    /// How many painted frames the host may hand the node before it is
    /// given one back.
    pub frame_slot_count: u32,
    /// Paint into GPU textures handed over as DMA-BUFs on Linux, IOSurfaces on
    /// macOS or shared Direct3D 11 textures on Windows, each answered with
    /// [`TabProtocolMessageFromNode::PaintedTextureCopied`], rather than into
    /// the frame slots.
    pub paint_into_shared_textures: bool,
    /// The bootstrap name of the Mach port the node receives painted
    /// IOSurfaces on, macOS only.
    pub painted_iosurface_mach_service_name: Option<String>,
    /// The node's wired page inputs; an input not listed has no track.
    pub page_input_tracks: Vec<PageInputTrack>,
    /// How many elements each array of page inputs holds, wired or not, by the array's name;
    /// `window.tatolab.inputTracks(array)` gives one track or `null` for each.
    #[serde(default)]
    pub page_input_element_counts: BTreeMap<String, u32>,
}

/// One message a node sends the host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TabProtocolMessageFromNode {
    /// The first message on a connection: the page to open.
    OpenTab {
        tab_protocol_version: u32,
        tab_request: BrowserHostTabRequest,
    },
    /// One `data` message's detail, as JSON text, for the page's
    /// `tatolab:data` listeners.
    DeliverPageData { detail_json: String },
    /// The node has published the frame in `slot` and may be handed it again.
    ReleaseFrameSlot { slot: u32 },
    /// The node is done reading the texture of
    /// [`TabProtocolMessageFromBrowserHost::TexturePainted`]
    /// `painted_texture_number`, so the page may paint into it again.
    PaintedTextureCopied { painted_texture_number: u64 },
    /// One frame of the page input `input_port_name`: RGBA rows, top first,
    /// `width × 4` bytes apart.
    DeliverPageInputVideoFrame {
        input_port_name: String,
        width: u32,
        height: u32,
        timestamp_ns: i64,
        #[serde(with = "serde_bytes_as_bin")]
        rgba_pixels: Vec<u8>,
    },
    /// One block of the page input `input_port_name`: interleaved
    /// little-endian `f32` samples.
    DeliverPageInputAudioBlock {
        input_port_name: String,
        sample_rate: u32,
        channel_count: u32,
        first_sample_timestamp_ns: i64,
        #[serde(with = "serde_bytes_as_bin")]
        interleaved_samples_le_f32: Vec<u8>,
    },
    /// Close the page; the host closes it as well when the connection ends.
    CloseTab,
}

/// How loud a line the host logs under a tab is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserHostTabLogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

/// One message the host sends a node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TabProtocolMessageFromBrowserHost {
    /// The page is open. The tab's frame slots, [`BrowserHostTabFrameSlots`]
    /// of the request's extent, ride on this message as one descriptor over a
    /// Unix socket and are named by it over a named pipe.
    TabOpened {
        tab_protocol_version: u32,
        browser_host_process_id: u32,
        /// Whether the page is painted into GPU textures as the request asked;
        /// `false` where this host shares none, and the page is then painted
        /// into the frame slots.
        paints_into_shared_textures: bool,
        /// The name the node maps the frame slots by, Windows only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frame_slots_shared_memory_name: Option<String>,
    },
    /// The host did not open the page, and why.
    TabRefused { reason: String },
    /// The page painted into `slot`: BGRA rows, top first.
    FramePainted {
        slot: u32,
        width: u32,
        height: u32,
        row_stride_bytes: u32,
    },
    /// The page painted into a GPU texture: on Linux one DMA-BUF descriptor
    /// per plane rides on the message, on macOS the IOSurface crossed first on
    /// the request's Mach port, and on Windows the message names the shared
    /// Direct3D 11 texture the host copied the paint into; neither of the two
    /// lists a plane here. The texture is painted into again only once the node
    /// answers [`TabProtocolMessageFromNode::PaintedTextureCopied`] or, but for
    /// Windows, the host stops waiting.
    TexturePainted {
        painted_texture_number: u64,
        width: u32,
        height: u32,
        /// A pixel format wire name: `bgra32` or `rgba32`.
        pixel_format: String,
        allocation_byte_size: u64,
        plane_offsets_bytes: Vec<u64>,
        plane_strides_bytes: Vec<u64>,
        drm_format_modifier: u64,
        /// Windows only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        d3d11_texture: Option<D3D11TextureOpenedInTheNode>,
    },
    /// The page opened an audio stream.
    AudioStreamStarted { sample_rate: u32, channels: u32 },
    /// One packet of the open stream: `sample_count` frames of interleaved
    /// little-endian `f32` samples.
    AudioPacket {
        sample_count: u32,
        #[serde(with = "serde_bytes_as_bin")]
        interleaved_samples_le_f32: Vec<u8>,
    },
    /// The page's audio stream ended.
    AudioStreamStopped,
    /// One `window.tatolab.publish(object)` call's object, as JSON text.
    PagePublished { published_json: String },
    /// A line the host logs about this tab, for the node's log.
    TabLog {
        level: BrowserHostTabLogLevel,
        message: String,
    },
    /// The host stopped rendering the page for good, and why; the node fails.
    PageRenderingGaveUp { reason: String },
}

impl TabProtocolMessageFromBrowserHost {
    /// How many descriptors ride on this message.
    pub fn attached_descriptor_count(&self) -> usize {
        match self {
            Self::TabOpened {
                frame_slots_shared_memory_name,
                ..
            } => usize::from(frame_slots_shared_memory_name.is_none()),
            Self::TexturePainted {
                plane_offsets_bytes,
                ..
            } => plane_offsets_bytes.len(),
            _ => 0,
        }
    }
}

/// Encode a byte vector as msgpack `bin`, never as an array of integers.
mod serde_bytes_as_bin {
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        struct ByteBufferVisitor;
        impl<'de> serde::de::Visitor<'de> for ByteBufferVisitor {
            type Value = Vec<u8>;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("msgpack bin")
            }
            fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
                Ok(bytes.to_vec())
            }
            fn visit_byte_buf<E: serde::de::Error>(self, bytes: Vec<u8>) -> Result<Vec<u8>, E> {
                Ok(bytes)
            }
        }
        deserializer.deserialize_byte_buf(ByteBufferVisitor)
    }
}

/// The most frame slots one tab may ask for.
pub const MOST_FRAME_SLOTS_PER_TAB: u32 = 8;

impl BrowserHostTabRequest {
    /// Refuse what CEF's windowless renderer cannot paint, before CEF is touched.
    pub fn refuse_what_cef_cannot_render(&self) -> Result<(), String> {
        if self.url.trim().is_empty() {
            return Err("a browser source needs a url".to_string());
        }
        if self.tenant_project_id.is_empty() {
            return Err("a tab names the project it belongs to".to_string());
        }
        if self.width == 0 || self.height == 0 || self.width > 8192 || self.height > 8192 {
            return Err(format!(
                "a page renders at 1x1 to 8192x8192, not {}x{}",
                self.width, self.height
            ));
        }
        if !(1..=60).contains(&self.frame_rate) {
            return Err(format!(
                "CEF paints a windowless page at 1 to 60 frames a second, not {}",
                self.frame_rate
            ));
        }
        if !(8_000..=192_000).contains(&self.audio_sample_rate) {
            return Err(format!(
                "audio_sample_rate is 8000 to 192000 Hz, not {}",
                self.audio_sample_rate
            ));
        }
        if !(1..=MOST_FRAME_SLOTS_PER_TAB).contains(&self.frame_slot_count) {
            return Err(format!(
                "a tab hands its node 1 to {MOST_FRAME_SLOTS_PER_TAB} frames at once, not {}",
                self.frame_slot_count
            ));
        }
        if self.page_input_tracks.len() > MOST_PAGE_INPUT_TRACKS_PER_TAB {
            return Err(format!(
                "a page is handed at most {MOST_PAGE_INPUT_TRACKS_PER_TAB} inputs, not {}",
                self.page_input_tracks.len()
            ));
        }
        for (index, track) in self.page_input_tracks.iter().enumerate() {
            if track.input_port_name.is_empty() {
                return Err("a page input names its input port".to_string());
            }
            if self.page_input_tracks[..index]
                .iter()
                .any(|earlier| earlier.input_port_name == track.input_port_name)
            {
                return Err(format!(
                    "the page input {:?} is listed twice",
                    track.input_port_name
                ));
            }
            if let Some((array, index)) = track.array_element()
                && self
                    .page_input_element_counts
                    .get(array)
                    .is_none_or(|count| index >= *count as usize)
            {
                return Err(format!(
                    "the page input {:?} is past the elements its array `{array}` holds",
                    track.input_port_name
                ));
            }
        }
        if let Some((array, count)) = self
            .page_input_element_counts
            .iter()
            .find(|(_, count)| **count > MOST_PAGE_INPUT_ELEMENTS_PER_ARRAY)
        {
            return Err(format!(
                "an array of page inputs holds at most {MOST_PAGE_INPUT_ELEMENTS_PER_ARRAY} \
                 elements, not {count} in `{array}`"
            ));
        }
        Ok(())
    }
}

/// The refusal a host gives an `OpenTab` of another protocol version.
pub fn refusal_of_another_tab_protocol_version(node_tab_protocol_version: u32) -> String {
    format!(
        "this browser host speaks tab protocol {TAB_PROTOCOL_VERSION} and the node speaks \
         {node_tab_protocol_version}; the runtime and tatolab-browser must come from matching \
         releases"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_input_names_the_array_element_its_port_is() {
        let track = |input_port_name: &str| PageInputTrack {
            input_port_name: input_port_name.to_string(),
            kind: PageInputTrackKind::Audio,
        };
        assert_eq!(
            track("audio_in.2.audio").array_element(),
            Some(("audio_in", 2))
        );
        assert_eq!(track("audio_in_2").array_element(), None);
        assert_eq!(track("audio_in.two.audio").array_element(), None);
        assert_eq!(track("audio_in.2").array_element(), None);
    }

    fn tab_request() -> BrowserHostTabRequest {
        BrowserHostTabRequest {
            tenant_project_id: "lower-third".to_string(),
            url: "https://example.com".to_string(),
            width: 1920,
            height: 1080,
            frame_rate: 60,
            transparent_background: true,
            audio_sample_rate: 48_000,
            frame_slot_count: 3,
            paint_into_shared_textures: true,
            painted_iosurface_mach_service_name: Some("com.tatolab.browser.paint.1.1".into()),
            page_input_tracks: vec![
                PageInputTrack {
                    input_port_name: "video_in.0.video".into(),
                    kind: PageInputTrackKind::Video,
                },
                PageInputTrack {
                    input_port_name: "audio_in.0.audio".into(),
                    kind: PageInputTrackKind::Audio,
                },
            ],
            page_input_element_counts: BTreeMap::from([
                ("video_in".to_string(), 2),
                ("audio_in".to_string(), 1),
            ]),
        }
    }

    #[test]
    fn every_message_a_node_sends_survives_the_wire() {
        for message in [
            TabProtocolMessageFromNode::OpenTab {
                tab_protocol_version: TAB_PROTOCOL_VERSION,
                tab_request: tab_request(),
            },
            TabProtocolMessageFromNode::DeliverPageData {
                detail_json: "{\"title\":\"Ada\"}".to_string(),
            },
            TabProtocolMessageFromNode::ReleaseFrameSlot { slot: 2 },
            TabProtocolMessageFromNode::PaintedTextureCopied {
                painted_texture_number: 7,
            },
            TabProtocolMessageFromNode::DeliverPageInputVideoFrame {
                input_port_name: "video_in.0.video".to_string(),
                width: 2,
                height: 1,
                timestamp_ns: 9,
                rgba_pixels: vec![1, 2, 3, 4, 5, 6, 7, 8],
            },
            TabProtocolMessageFromNode::DeliverPageInputAudioBlock {
                input_port_name: "audio_in.0.audio".to_string(),
                sample_rate: 48_000,
                channel_count: 1,
                first_sample_timestamp_ns: 10,
                interleaved_samples_le_f32: 0.5f32.to_le_bytes().to_vec(),
            },
            TabProtocolMessageFromNode::CloseTab,
        ] {
            let encoded = rmp_serde::to_vec_named(&message).unwrap();
            let decoded: TabProtocolMessageFromNode = rmp_serde::from_slice(&encoded).unwrap();
            assert_eq!(decoded, message);
        }
    }

    #[test]
    fn every_message_the_host_sends_survives_the_wire() {
        for message in [
            TabProtocolMessageFromBrowserHost::TabOpened {
                tab_protocol_version: TAB_PROTOCOL_VERSION,
                browser_host_process_id: 41,
                paints_into_shared_textures: true,
                frame_slots_shared_memory_name: None,
            },
            TabProtocolMessageFromBrowserHost::TabOpened {
                tab_protocol_version: TAB_PROTOCOL_VERSION,
                browser_host_process_id: 41,
                paints_into_shared_textures: false,
                frame_slots_shared_memory_name: Some(r"Local\tatolab-slots-41".to_string()),
            },
            TabProtocolMessageFromBrowserHost::TabRefused {
                reason: "no".to_string(),
            },
            TabProtocolMessageFromBrowserHost::FramePainted {
                slot: 1,
                width: 1920,
                height: 1080,
                row_stride_bytes: 7680,
            },
            TabProtocolMessageFromBrowserHost::TexturePainted {
                painted_texture_number: 7,
                width: 1920,
                height: 1080,
                pixel_format: "bgra32".to_string(),
                allocation_byte_size: 8_294_400,
                plane_offsets_bytes: vec![0],
                plane_strides_bytes: vec![7680],
                drm_format_modifier: 0,
                d3d11_texture: None,
            },
            TabProtocolMessageFromBrowserHost::TexturePainted {
                painted_texture_number: 8,
                width: 1920,
                height: 1080,
                pixel_format: "bgra32".to_string(),
                allocation_byte_size: 0,
                plane_offsets_bytes: Vec::new(),
                plane_strides_bytes: Vec::new(),
                drm_format_modifier: 0,
                d3d11_texture: Some(D3D11TextureOpenedInTheNode {
                    shared_texture_number: 2,
                    handle_value_in_the_node: 0x2a4,
                }),
            },
            TabProtocolMessageFromBrowserHost::AudioStreamStarted {
                sample_rate: 48_000,
                channels: 2,
            },
            TabProtocolMessageFromBrowserHost::AudioPacket {
                sample_count: 2,
                interleaved_samples_le_f32: [0.5f32, -0.5, 0.25, -0.25]
                    .iter()
                    .flat_map(|sample| sample.to_le_bytes())
                    .collect(),
            },
            TabProtocolMessageFromBrowserHost::AudioStreamStopped,
            TabProtocolMessageFromBrowserHost::PagePublished {
                published_json: "{\"clicked\":true}".to_string(),
            },
            TabProtocolMessageFromBrowserHost::TabLog {
                level: BrowserHostTabLogLevel::Warn,
                message: "renderer gone".to_string(),
            },
            TabProtocolMessageFromBrowserHost::PageRenderingGaveUp {
                reason: "the renderer ended 6 times".to_string(),
            },
        ] {
            let encoded = rmp_serde::to_vec_named(&message).unwrap();
            let decoded: TabProtocolMessageFromBrowserHost =
                rmp_serde::from_slice(&encoded).unwrap();
            assert_eq!(decoded, message);
        }
    }

    #[test]
    fn audio_samples_travel_as_one_bin_not_an_array_of_integers() {
        let message = TabProtocolMessageFromBrowserHost::AudioPacket {
            sample_count: 1,
            interleaved_samples_le_f32: vec![0xAB; 8],
        };
        let encoded = rmp_serde::to_vec_named(&message).unwrap();
        let bin8_header_then_length = [0xC4, 8];
        assert!(
            encoded
                .windows(bin8_header_then_length.len())
                .any(|window| window == bin8_header_then_length),
            "{encoded:02x?}"
        );
    }

    #[test]
    fn the_message_tag_is_the_wire_spelling() {
        let encoded = rmp_serde::to_vec_named(&TabProtocolMessageFromNode::CloseTab).unwrap();
        let as_value: rmpv::Value = rmpv::decode::read_value(&mut encoded.as_slice()).unwrap();
        assert_eq!(as_value["kind"].as_str(), Some("close_tab"));
    }

    #[test]
    fn a_painted_texture_carries_one_descriptor_per_plane() {
        let painted_two_plane_texture = TabProtocolMessageFromBrowserHost::TexturePainted {
            painted_texture_number: 1,
            width: 2,
            height: 2,
            pixel_format: "bgra32".to_string(),
            allocation_byte_size: 32,
            plane_offsets_bytes: vec![0, 16],
            plane_strides_bytes: vec![8, 8],
            drm_format_modifier: 0,
            d3d11_texture: None,
        };
        assert_eq!(painted_two_plane_texture.attached_descriptor_count(), 2);
    }

    #[test]
    fn a_tab_opened_that_names_its_frame_slots_carries_no_descriptor() {
        assert_eq!(
            TabProtocolMessageFromBrowserHost::TabOpened {
                tab_protocol_version: 1,
                browser_host_process_id: 1,
                paints_into_shared_textures: false,
                frame_slots_shared_memory_name: Some(r"Local\tatolab-slots-1".to_string()),
            }
            .attached_descriptor_count(),
            0
        );
    }

    #[test]
    fn of_the_other_messages_only_tab_opened_carries_a_descriptor() {
        assert_eq!(
            TabProtocolMessageFromBrowserHost::TabOpened {
                tab_protocol_version: 1,
                browser_host_process_id: 1,
                paints_into_shared_textures: false,
                frame_slots_shared_memory_name: None,
            }
            .attached_descriptor_count(),
            1
        );
        assert_eq!(
            TabProtocolMessageFromBrowserHost::AudioStreamStopped.attached_descriptor_count(),
            0
        );
    }

    #[test]
    fn a_request_cef_can_render_passes() {
        tab_request()
            .refuse_what_cef_cannot_render()
            .expect("1080p60 renders");
    }

    #[test]
    fn what_cef_cannot_render_is_refused_by_name() {
        for (broken, named) in [
            (
                BrowserHostTabRequest {
                    url: " ".into(),
                    ..tab_request()
                },
                "needs a url",
            ),
            (
                BrowserHostTabRequest {
                    tenant_project_id: String::new(),
                    ..tab_request()
                },
                "names the project",
            ),
            (
                BrowserHostTabRequest {
                    width: 0,
                    ..tab_request()
                },
                "0x1080",
            ),
            (
                BrowserHostTabRequest {
                    frame_rate: 120,
                    ..tab_request()
                },
                "not 120",
            ),
            (
                BrowserHostTabRequest {
                    audio_sample_rate: 4_000,
                    ..tab_request()
                },
                "not 4000",
            ),
            (
                BrowserHostTabRequest {
                    frame_slot_count: 0,
                    ..tab_request()
                },
                "not 0",
            ),
            (
                BrowserHostTabRequest {
                    frame_slot_count: MOST_FRAME_SLOTS_PER_TAB + 1,
                    ..tab_request()
                },
                "1 to 8",
            ),
            (
                BrowserHostTabRequest {
                    page_input_tracks: vec![
                        PageInputTrack {
                            input_port_name: "video_in.0.video".into(),
                            kind: PageInputTrackKind::Video,
                        };
                        2
                    ],
                    ..tab_request()
                },
                "listed twice",
            ),
            (
                BrowserHostTabRequest {
                    page_input_tracks: vec![PageInputTrack {
                        input_port_name: String::new(),
                        kind: PageInputTrackKind::Audio,
                    }],
                    ..tab_request()
                },
                "names its input port",
            ),
            (
                BrowserHostTabRequest {
                    page_input_tracks: vec![PageInputTrack {
                        input_port_name: "video_in.2.video".into(),
                        kind: PageInputTrackKind::Video,
                    }],
                    ..tab_request()
                },
                "past the elements its array `video_in` holds",
            ),
            (
                BrowserHostTabRequest {
                    page_input_element_counts: BTreeMap::from([(
                        "video_in".to_string(),
                        MOST_PAGE_INPUT_ELEMENTS_PER_ARRAY + 1,
                    )]),
                    page_input_tracks: Vec::new(),
                    ..tab_request()
                },
                "at most 64 elements",
            ),
        ] {
            let refusal = broken.refuse_what_cef_cannot_render().expect_err(named);
            assert!(refusal.contains(named), "{refusal}");
        }
    }

    #[test]
    fn a_version_mismatch_names_both_versions() {
        let refusal = refusal_of_another_tab_protocol_version(8);
        assert!(refusal.contains(&format!("protocol {TAB_PROTOCOL_VERSION}")));
        assert!(refusal.contains("speaks 8"));
    }
}
