// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The module host table's binary layout, as the lent `tatolab.runtime` builds
//! it and a module's native half reads it.
//!
//! Append-only: a minor release adds fields at the end and raises
//! [`ModuleHostTable::abi_minor`] and [`ModuleHostTable::table_size_bytes`];
//! no field is ever moved, retyped or removed within a major. Only plain data
//! and opaque handles cross — never an engine or RHI object; `cargo xtask
//! check-module-host-table-surface` holds every field here to that.
//!
//! Every verb is callable from any thread the module owns and never takes
//! Python's GIL, except [`ModuleHostTable::output_port_set_stream_facts`],
//! which attaches to the interpreter for its round trip to the parent. The
//! surface verbs minor 2 adds reach the parent over the helper's native escalate
//! channel, with no interpreter on either end, as do the IOSurface import
//! minor 4 adds, the host-memory write minor 5 adds, the lend by surface
//! id minor 6 adds and the shared native service leases and node failure
//! minor 7 adds and the host-memory read minor 9 adds. The virtual camera
//! verbs minor 8 adds, the project-time conversion minor 10 adds and the
//! described reads and writes minor 11 adds act in the helper itself; its lend
//! of a message's pooled frame and its slot of a pool texture reach the
//! surface-share service the helper already holds. The given-up groups minor
//! 12 adds act in the helper itself, as do the ends of computed values minor
//! 16 adds, and the device frame write of minor 18 asks the parent for its tick.
//! The import of memory behind an opaque Windows handle minor 19 adds reaches the
//! surface-share service, as the DMA-BUF import does, and so does the import of a
//! Direct3D 11 texture minor 20 adds. The marks of a recording minor 21 adds never
//! lock, allocate or wait, so a device's callback makes them too.

use std::ffi::{CStr, c_void};

mod values_that_cross_the_table;

/// The table major this SDK reads; a table of any other major is refused.
pub const MODULE_HOST_TABLE_ABI_MAJOR: u32 = 1;

/// The table minor this SDK was built against; a runtime lending an older
/// minor is refused, a newer one accepted.
pub const MODULE_HOST_TABLE_ABI_MINOR: u32 = 21;

/// The name of the capsule a node's context hands its Python half the table in.
pub const MODULE_HOST_TABLE_PYTHON_CAPSULE_NAME: &CStr = c"tatolab.runtime.module_host_table";

/// A verb's outcome; negative is a refusal whose message the verb wrote.
pub type ModuleHostTableStatus = i32;

/// A function node's evaluate entry, called inside its reader's read: it reads
/// its input and config values, reads and rewrites its state values, and writes
/// its output values at project time `now_ns`.
///
/// Every value is an f64 in its node's signature order: an int as its value, a
/// bool as 0 or 1. Answers [`MODULE_HOST_TABLE_STATUS_OK`], or a refusal that
/// leaves the outputs and the state unwritten.
pub type ModuleHostTableFunctionNodeEvaluateEntry = unsafe extern "C" fn(
    input_values: *const f64,
    config_values: *const f64,
    state_values: *mut f64,
    output_values: *mut f64,
    now_ns: i64,
) -> ModuleHostTableStatus;

/// The verb did what it was asked.
pub const MODULE_HOST_TABLE_STATUS_OK: ModuleHostTableStatus = 0;
/// A read found the port's mailbox empty.
pub const MODULE_HOST_TABLE_STATUS_EMPTY: ModuleHostTableStatus = 1;
/// A wait elapsed with no input port holding a message.
pub const MODULE_HOST_TABLE_STATUS_TIMED_OUT: ModuleHostTableStatus = 2;
/// The project the verb asked about has ended; the error message says why.
pub const MODULE_HOST_TABLE_STATUS_ENDED: ModuleHostTableStatus = 3;
/// The verb was refused; the error message says why.
pub const MODULE_HOST_TABLE_STATUS_REFUSED: ModuleHostTableStatus = -1;
/// The verb's device refused it, being not attached; the error message names it. Minor 14; a
/// module of an earlier minor reads it as any refusal.
pub const MODULE_HOST_TABLE_STATUS_DEVICE_MISSING: ModuleHostTableStatus = -2;
/// The verb's device refused it, another holder having it open; the error message names it.
/// Minor 14; a module of an earlier minor reads it as any refusal.
pub const MODULE_HOST_TABLE_STATUS_DEVICE_BUSY: ModuleHostTableStatus = -3;
/// The verb's device refused it, this runtime not being permitted to open it; the error message
/// names it and what grants it. Minor 14; a module of an earlier minor reads it as any refusal.
pub const MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED: ModuleHostTableStatus = -4;
/// The verb's device could not be looked up, the system having failed a read of its device list;
/// the error message names the system's failure. Minor 15; a module of an earlier minor reads it
/// as any refusal.
pub const MODULE_HOST_TABLE_STATUS_DEVICE_LIST_NOT_READ: ModuleHostTableStatus = -5;

/// The timestamp a write passes to be stamped with its project's clock now.
pub const MODULE_HOST_TABLE_TIMESTAMP_NOW: i64 = i64::MIN;

/// The [`ModuleHostTable::log`] level of a failure.
pub const MODULE_HOST_TABLE_LOG_LEVEL_ERROR: u32 = 1;
/// The [`ModuleHostTable::log`] level of a condition the node recovers from.
pub const MODULE_HOST_TABLE_LOG_LEVEL_WARN: u32 = 2;
/// The [`ModuleHostTable::log`] level of normal progress.
pub const MODULE_HOST_TABLE_LOG_LEVEL_INFO: u32 = 3;
/// The [`ModuleHostTable::log`] level of a diagnostic.
pub const MODULE_HOST_TABLE_LOG_LEVEL_DEBUG: u32 = 4;
/// The [`ModuleHostTable::log`] level of a per-step trace.
pub const MODULE_HOST_TABLE_LOG_LEVEL_TRACE: u32 = 5;

/// A requested [`ModuleHostTableAudioStreamFormat::sample_format`] that takes
/// whatever the device opened in; never the format of an opened stream.
pub const MODULE_HOST_TABLE_AUDIO_SAMPLE_FORMAT_ANY: u32 = 0;
/// 32-bit little-endian float scalars.
pub const MODULE_HOST_TABLE_AUDIO_SAMPLE_FORMAT_F32: u32 = 1;
/// 16-bit little-endian signed integer scalars.
pub const MODULE_HOST_TABLE_AUDIO_SAMPLE_FORMAT_I16: u32 = 2;

/// A [`ModuleHostTable::virtual_camera_stream_write_yuyv_frame`] that put the
/// frame on its way to a consumer.
pub const MODULE_HOST_TABLE_VIRTUAL_CAMERA_FRAME_PUBLISHED: u32 = 0;
/// A frame dropped because no application has the camera open.
pub const MODULE_HOST_TABLE_VIRTUAL_CAMERA_FRAME_NO_CONSUMER_IS_WATCHING: u32 = 1;
/// A frame dropped because every buffer is still with the consumer.
pub const MODULE_HOST_TABLE_VIRTUAL_CAMERA_FRAME_EVERY_BUFFER_IS_HELD_BY_THE_CONSUMER: u32 = 2;

/// A call refused while a frame runs because it creates a kernel. Minor 13.
pub const MODULE_HOST_TABLE_CALL_CREATES_A_KERNEL: u32 = 0;
/// A call refused while a frame runs because it opens a device. Minor 13.
pub const MODULE_HOST_TABLE_CALL_OPENS_A_DEVICE: u32 = 1;
/// A call refused while a frame runs because it starts a session. Minor 13.
pub const MODULE_HOST_TABLE_CALL_STARTS_A_SESSION: u32 = 2;

/// Bytes in a payload descriptor's body. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES: usize = 60;
/// A payload that is plain bytes. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_BYTES: u32 = 0;
/// A payload whose frame lives in a GPU pool slot. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_GPU_POOL_SLOT_FRAME: u32 = 1;
/// An Image frame. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_IMAGE_FRAME: u32 = 2;
/// A Channels block. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_CHANNELS_BLOCK: u32 = 3;
/// A Packets unit. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_PACKETS_UNIT: u32 = 4;
/// A Records message. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_RECORDS_MESSAGE: u32 = 5;
/// An Array frame. Minor 11.
pub const MODULE_HOST_TABLE_PAYLOAD_KIND_ARRAY_FRAME: u32 = 6;

/// How many bytes of a refusal's message the caller's buffer holds; a longer
/// message is cut at a UTF-8 boundary.
pub const MODULE_HOST_TABLE_ERROR_MESSAGE_CAPACITY_BYTES: usize = 1024;

/// UTF-8 text the caller owns for the length of the call: not NUL-terminated.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableUtf8 {
    /// The first byte of the text.
    pub bytes: *const u8,
    /// The text's length in bytes.
    pub length: usize,
}

/// A message payload the caller owns for the length of the call.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableBytes {
    /// The first byte of the payload.
    pub bytes: *const u8,
    /// The payload's length in bytes.
    pub length: usize,
}

/// Memory the caller owns and the host writes into for the length of the call.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableMutableBytes {
    /// The first byte of the memory.
    pub bytes: *mut u8,
    /// The memory's length in bytes.
    pub length: usize,
}

/// A port lent to native code, valid for as long as the node host is retained;
/// `0` names no port.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTablePortHandle {
    pub value: u64,
}

/// A surface lent to native code, valid until
/// [`ModuleHostTable::surface_release`]; `0` names no surface.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableSurfaceHandle {
    pub value: u64,
}

/// A lease on one of the runtime's shared native services, valid until
/// [`ModuleHostTable::shared_native_service_lease_release`]; `0` names none.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableSharedNativeServiceLeaseHandle {
    pub value: u64,
}

/// What a granted lease names. Its text is the host's, alive until the lease
/// is released.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableSharedNativeServiceLease {
    pub lease: ModuleHostTableSharedNativeServiceLeaseHandle,
    /// The Unix socket the service accepts this node's connections on.
    pub endpoint_socket_path: ModuleHostTableUtf8,
    /// The project the lease was granted to, which the service keys the
    /// node's state by.
    pub tenant_project_id: ModuleHostTableUtf8,
}

/// The most planes one [`ModuleHostTableDmaBufImport`] or
/// [`ModuleHostTableOpaqueWin32HandleImport`] describes.
pub const MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES: usize = 4;

/// One foreign DMA-BUF and where the pixels of `pixel_format` sit inside it.
///
/// `fd` stays the caller's: the host dups it. Offsets and strides past
/// `plane_count` are ignored. A `drm_format_modifier` other than linear (`0`)
/// is taken for one plane of `rgba32` or `bgra32` only, which the host imports
/// as a texture laid out by that modifier.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableDmaBufImport {
    pub fd: i32,
    pub width: u32,
    pub height: u32,
    pub plane_count: u32,
    /// A pixel format wire name, such as `nv12_video_range` or `yuyv`.
    pub pixel_format: ModuleHostTableUtf8,
    pub allocation_byte_size: u64,
    pub drm_format_modifier: u64,
    pub plane_offsets_bytes: [u64; MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES],
    pub plane_strides_bytes: [u64; MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES],
}

/// The memory of one Vulkan buffer behind an opaque Windows handle, and where
/// the pixels of `pixel_format` sit inside it.
///
/// `memory_handle` is an opaque NT handle that stays the caller's: the host
/// duplicates it. The buffer was made for transfers and storage, on the
/// runtime's GPU, out of memory a CPU maps coherently. Offsets and strides
/// past `plane_count` are ignored.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableOpaqueWin32HandleImport {
    pub memory_handle: *const c_void,
    /// A pixel format wire name, such as `nv12_video_range`.
    pub pixel_format: ModuleHostTableUtf8,
    pub allocation_byte_size: u64,
    /// The memory type the exporter allocated from.
    pub memory_type_index: u32,
    pub width: u32,
    pub height: u32,
    pub plane_count: u32,
    pub plane_offsets_bytes: [u64; MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES],
    pub plane_strides_bytes: [u64; MODULE_HOST_TABLE_DMA_BUF_IMPORT_MAX_PLANES],
}

/// One Direct3D 11 texture another device shares by an NT handle, and the pixel
/// format it holds.
///
/// `texture_handle` is the handle `IDXGIResource1::CreateSharedHandle` made; it
/// stays the caller's: the host duplicates it. The texture lives on the
/// runtime's GPU, with one mip level, one array layer and no keyed mutex, so
/// whoever writes it waits for its writes before a reader is told of them.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableD3D11TextureImport {
    pub texture_handle: *const c_void,
    /// A pixel format wire name, `bgra32` or `rgba32`.
    pub pixel_format: ModuleHostTableUtf8,
    pub width: u32,
    pub height: u32,
}

/// One foreign IOSurface and the pixel format its planes hold.
///
/// `iosurface` is an `IOSurfaceRef` that stays the caller's: the host takes
/// its own reference and its own Mach port for as long as the import lives.
/// The planes' offsets and strides are the surface's own.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableIOSurfaceImport {
    pub iosurface: *const c_void,
    /// A pixel format wire name, such as `nv12_video_range`.
    pub pixel_format: ModuleHostTableUtf8,
    pub width: u32,
    pub height: u32,
}

/// One texture out of a node output pool: a new `<slot>#<generation>` per
/// call, never a slot a consumer still holds.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableNodeOutputTextureRequest {
    /// The pool's key, unique within the node.
    pub pool_key: ModuleHostTableUtf8,
    /// A texture format wire name, such as `rgba8_unorm`.
    pub texture_format: ModuleHostTableUtf8,
    /// Usage names joined by commas, such as `storage_binding,texture_binding`.
    pub usage: ModuleHostTableUtf8,
    pub width: u32,
    pub height: u32,
    pub rotation_depth: u32,
    /// Always zero; keeps the struct 8-aligned on every target.
    pub reserved: u32,
}

/// A surface's H.273 color description by axis name, as `VideoFrame`'s
/// `ColorInfo` spells it; an empty name leaves that axis to its default.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableColorInfo {
    pub primaries: ModuleHostTableUtf8,
    pub transfer: ModuleHostTableUtf8,
    pub matrix: ModuleHostTableUtf8,
    pub range: ModuleHostTableUtf8,
}

/// Pixels in the caller's memory, `height` rows of `width` pixels each,
/// `row_stride_bytes` apart; the bytes stay the caller's for the length of
/// the call.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableHostMemoryPixels {
    /// The first byte of the first row; at least
    /// `row_stride_bytes × (height − 1) + width × 4` bytes long.
    pub pixels: ModuleHostTableBytes,
    /// A pixel format wire name: `bgra32` or `rgba32`.
    pub pixel_format: ModuleHostTableUtf8,
    pub width: u32,
    pub height: u32,
    pub row_stride_bytes: u64,
}

/// The caller's memory a host-memory read fills: `height` rows of `width`
/// four-byte pixels each, `row_stride_bytes` apart.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableHostMemoryPixelsToFill {
    /// The first byte of the first row; at least
    /// `row_stride_bytes × (height − 1) + width × 4` bytes long.
    pub pixels: ModuleHostTableMutableBytes,
    /// A pixel format wire name: `bgra32` or `rgba32`.
    pub pixel_format: ModuleHostTableUtf8,
    pub width: u32,
    pub height: u32,
    pub row_stride_bytes: u64,
}

/// The caller's buffer a refused verb writes its message into.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableErrorMessage {
    pub bytes: [u8; MODULE_HOST_TABLE_ERROR_MESSAGE_CAPACITY_BYTES],
    pub length: u32,
}

/// One message read off an input port. The payload is the host's until the
/// caller hands the message back through
/// [`ModuleHostTable::input_message_release`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableReadMessage {
    pub payload: *const u8,
    pub payload_length: usize,
    pub timestamp_ns: i64,
    /// Non-zero when the message opens a group.
    pub starts_group: u32,
    /// Always zero; keeps the next field 8-aligned on every target.
    pub reserved: u32,
    pub lost_since_last_read: u64,
    pub host_owned_message: *mut c_void,
}

/// What a message's payload is, as its channel sample's header carries it:
/// one of the `MODULE_HOST_TABLE_PAYLOAD_KIND_*` kinds and that kind's
/// little-endian body, laid out as the engine's `DataChannelPayloadDescriptor`
/// is. Minor 11.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTablePayloadDescriptor {
    pub kind: u32,
    pub body: [u8; MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES],
}

/// An audio stream's rate, channel count and scalar encoding. In a request,
/// a zero field takes whatever the device opened in.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableAudioStreamFormat {
    pub sample_rate: u32,
    pub channels: u32,
    /// One of the `MODULE_HOST_TABLE_AUDIO_SAMPLE_FORMAT_*` values.
    pub sample_format: u32,
}

/// What a module asks the host to open a capture stream on.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableAudioCaptureStreamRequest {
    /// The backend-named device; empty takes the backend's default.
    pub device_id: ModuleHostTableUtf8,
    /// The format the stream must open in; a device that opens in another is
    /// refused, never converted.
    pub requested_format: ModuleHostTableAudioStreamFormat,
    /// Always zero; keeps the struct's size a multiple of 8 on every target.
    pub reserved: u32,
}

/// An audio stream the host opened for the module, valid until it is closed;
/// `0` names no stream.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableAudioStreamHandle {
    pub value: u64,
}

/// One block a capture device delivered, borrowed for the length of the
/// callback it is handed to.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableCapturedAudioBlock {
    /// Interleaved little-endian scalars in the stream's format.
    pub interleaved_sample_bytes: ModuleHostTableBytes,
    /// Per-channel samples: the bytes hold `sample_count × channels` scalars.
    pub sample_count: u32,
    /// Always zero; keeps the next field 8-aligned on every target.
    pub reserved: u32,
    /// The monotonic instant of the block's first sample as the device timed
    /// it, never the instant of delivery.
    pub first_sample_timestamp_ns: i64,
}

/// What a capture stream calls with each block, on the host's device thread.
/// It must not block, and must not call a verb on the stream delivering it.
pub type ModuleHostTableCapturedAudioBlockCallback = unsafe extern "C" fn(
    callback_context: *mut c_void,
    captured_block: *const ModuleHostTableCapturedAudioBlock,
);

/// Called once, on the verb's thread, to write the frame; not `OK`, no tick is published. Minor 18.
pub type ModuleHostTableDeviceFrameWrite =
    unsafe extern "C" fn(write_context: *mut c_void) -> ModuleHostTableStatus;

/// What a module asks the host to open a playback stream on. Minor 3.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableAudioPlaybackStreamRequest {
    /// The backend-named device; empty takes the backend's default.
    pub device_id: ModuleHostTableUtf8,
    /// The format every block handed to the stream is in; the host converts it
    /// to the device's, and refuses the open where it cannot.
    pub requested_format: ModuleHostTableAudioStreamFormat,
    /// Always zero; keeps the struct's size a multiple of 8 on every target.
    pub reserved: u32,
}

/// What a playback stream opened in. Minor 3.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableOpenedAudioPlaybackStream {
    /// The format every block handed to the stream must be in.
    pub stream_format: ModuleHostTableAudioStreamFormat,
    /// Per-channel samples the device asks for in one cycle; `0` where the
    /// backend does not report its device's period.
    pub device_period_in_per_channel_samples: u32,
}

/// One block a playback device asks for, borrowed for the length of the
/// callback it is handed to.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTableAudioBlockRequestedByDevice {
    /// The device's buffer, to be filled whole with interleaved little-endian
    /// scalars in the stream's format; whatever is left unwritten plays as
    /// whatever was there.
    pub interleaved_sample_bytes_to_fill: *mut u8,
    /// The buffer's length in bytes.
    pub interleaved_sample_byte_count: usize,
    /// Per-channel samples the buffer has room for.
    pub sample_count: u32,
    /// Always zero; keeps the struct's size a multiple of 8 on every target.
    pub reserved: u32,
}

/// What a playback stream calls each time its device needs samples, on the
/// host's device thread. It must not block, and must not call a verb on the
/// stream asking.
pub type ModuleHostTableAudioBlockRequestedByDeviceCallback = unsafe extern "C" fn(
    callback_context: *mut c_void,
    requested_block: *const ModuleHostTableAudioBlockRequestedByDevice,
);

/// A virtual camera the host opened for the module, valid until it is closed;
/// `0` names no camera. Minor 8.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableVirtualCameraStreamHandle {
    pub value: u64,
}

/// The end of the value a build of a node's computed value returned, valid
/// until it is released; `0` names none. Minor 16.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableComputedValueEndHandle {
    pub value: u64,
}

/// A block of the node's native code under way, until
/// [`ModuleHostTable::block_end`]; `0` names none. Minor 21.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModuleHostTableTimedBlockHandle {
    pub value: u64,
}

/// The verbs a node's native code reaches its node through, and the node host
/// they act on. Every verb's first argument is [`ModuleHostTable::node_host`].
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ModuleHostTable {
    /// The table's ABI major; a module refuses any other than its own.
    pub abi_major: u32,
    /// The table's ABI minor; a module refuses one older than its own.
    pub abi_minor: u32,
    /// The size of the table the runtime built, which is at least the size of
    /// the fields its minor states.
    pub table_size_bytes: u64,
    /// Opaque; kept alive by [`ModuleHostTable::node_host_retain`] and
    /// [`ModuleHostTable::node_host_release`], counted from one the capsule holds.
    pub node_host: *mut c_void,
    /// Add one count to `node_host`.
    pub node_host_retain: unsafe extern "C" fn(node_host: *mut c_void),
    /// Drop one count from `node_host`, freeing it at zero.
    pub node_host_release: unsafe extern "C" fn(node_host: *mut c_void),
    /// Open an output port Python lent to native code, by its declared name.
    pub output_port_open: unsafe extern "C" fn(
        node_host: *mut c_void,
        port_name: ModuleHostTableUtf8,
        opened_port: *mut ModuleHostTablePortHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Publish one message to every downstream link of the port. A port no
    /// link has reached drops it; an over-ceiling message is counted and
    /// dropped, never refused.
    pub output_port_write: unsafe extern "C" fn(
        node_host: *mut c_void,
        port: ModuleHostTablePortHandle,
        payload: ModuleHostTableBytes,
        timestamp_ns: i64,
        starts_group: u32,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Replace the port's stream facts: `family` is `image` or `packets`, the
    /// port's own, and `stream_facts_json` the facts' fields as one JSON
    /// object, named as `PortStreamFacts` names them.
    pub output_port_set_stream_facts: unsafe extern "C" fn(
        node_host: *mut c_void,
        port: ModuleHostTablePortHandle,
        family: ModuleHostTableUtf8,
        stream_facts_json: ModuleHostTableUtf8,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Open an input port Python lent to native code, by its declared name.
    pub input_port_open: unsafe extern "C" fn(
        node_host: *mut c_void,
        port_name: ModuleHostTableUtf8,
        opened_port: *mut ModuleHostTablePortHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Take the port's next message, or answer
    /// [`MODULE_HOST_TABLE_STATUS_EMPTY`].
    pub input_port_read: unsafe extern "C" fn(
        node_host: *mut c_void,
        port: ModuleHostTablePortHandle,
        read_message: *mut ModuleHostTableReadMessage,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Hand a message [`ModuleHostTable::input_port_read`] filled back to the
    /// host, once.
    pub input_message_release:
        unsafe extern "C" fn(node_host: *mut c_void, read_message: *mut ModuleHostTableReadMessage),
    /// Wait up to `timeout_ns` for any input port to hold a message.
    pub input_wait_for_any_port: unsafe extern "C" fn(
        node_host: *mut c_void,
        timeout_ns: u64,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Non-zero once the node has been asked to stop.
    pub stop_requested: unsafe extern "C" fn(node_host: *mut c_void) -> u32,
    /// The engine's monotonic clock, comparable with every message stamp.
    pub monotonic_now_ns: unsafe extern "C" fn(node_host: *mut c_void) -> i64,
    /// Hand one record to the node's log, as the node's own.
    pub log: unsafe extern "C" fn(
        node_host: *mut c_void,
        level: u32,
        target: ModuleHostTableUtf8,
        message: ModuleHostTableUtf8,
    ),
    /// What the host offers, as one JSON object; valid while the node host is
    /// retained.
    pub host_capabilities_json: unsafe extern "C" fn(node_host: *mut c_void) -> ModuleHostTableUtf8,
    /// Open a capture stream through the engine's audio device backend, under
    /// the stream's capture-prompting policy, and write the format it opened in.
    /// Minor 1.
    pub audio_capture_stream_open: unsafe extern "C" fn(
        node_host: *mut c_void,
        request: *const ModuleHostTableAudioCaptureStreamRequest,
        opened_project: *mut ModuleHostTableAudioStreamHandle,
        opened_format: *mut ModuleHostTableAudioStreamFormat,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Begin calling `block_callback` with `callback_context` for every block
    /// the stream captures, replacing any callback an earlier call installed.
    /// The replaced callback is not called once this returns. Minor 1.
    pub audio_capture_stream_start: unsafe extern "C" fn(
        node_host: *mut c_void,
        stream: ModuleHostTableAudioStreamHandle,
        block_callback: ModuleHostTableCapturedAudioBlockCallback,
        callback_context: *mut c_void,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Stop delivering; the callback is not called again once this returns.
    /// Minor 1.
    pub audio_capture_stream_stop: unsafe extern "C" fn(
        node_host: *mut c_void,
        stream: ModuleHostTableAudioStreamHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// [`MODULE_HOST_TABLE_STATUS_OK`] while the device serves the stream;
    /// once it stopped, the device status of why, `MODULE_HOST_TABLE_STATUS_DEVICE_MISSING` or
    /// `MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED`, with the failure written, a device another
    /// program took answering missing; [`MODULE_HOST_TABLE_STATUS_DEVICE_BUSY`] only once a later
    /// open of the device by the same node took the stream over; and
    /// [`MODULE_HOST_TABLE_STATUS_ENDED`], with the failure written, once the host ended the
    /// stream while its device still served it. Minor 1; before minor 16 a stopped stream
    /// answered [`MODULE_HOST_TABLE_STATUS_ENDED`] whatever ended it.
    pub audio_capture_stream_liveness: unsafe extern "C" fn(
        node_host: *mut c_void,
        stream: ModuleHostTableAudioStreamHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Stop delivering and close the stream; its handle names nothing after.
    /// Minor 1.
    pub audio_capture_stream_close:
        unsafe extern "C" fn(node_host: *mut c_void, stream: ModuleHostTableAudioStreamHandle),
    /// Minor 2: adopt a foreign DMA-BUF as a surface the graph can resolve,
    /// registered with its plane layout and as written by a foreign device.
    pub surface_import_dma_buf: unsafe extern "C" fn(
        node_host: *mut c_void,
        dma_buf_import: *const ModuleHostTableDmaBufImport,
        imported_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 2: take the next texture out of a node output pool.
    pub output_texture_acquire_from_node_output_pool: unsafe extern "C" fn(
        node_host: *mut c_void,
        request: *const ModuleHostTableNodeOutputTextureRequest,
        acquired_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    )
        -> ModuleHostTableStatus,
    /// Minor 2: convert between a YCbCr surface and an RGBA texture of the
    /// same extent with the engine's color converter, returning once the
    /// destination's next reader sees the result. `ycbcr_side_color`
    /// describes whichever side is YCbCr. Minor 2 converts a YCbCr pixel
    /// buffer into an RGBA texture; from minor 5 a macOS host also converts
    /// an RGBA texture into an adopted NV12 IOSurface.
    pub surface_convert_into: unsafe extern "C" fn(
        node_host: *mut c_void,
        source: ModuleHostTableSurfaceHandle,
        destination: ModuleHostTableSurfaceHandle,
        ycbcr_side_color: *const ModuleHostTableColorInfo,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 2: the surface id a message names `surface` by; valid until the
    /// surface is released, empty for a handle that names no surface.
    pub surface_id: unsafe extern "C" fn(
        node_host: *mut c_void,
        surface: ModuleHostTableSurfaceHandle,
    ) -> ModuleHostTableUtf8,
    /// Minor 2: give a surface back. An import's registration is removed; a pool
    /// texture's slot stays the pool's.
    pub surface_release:
        unsafe extern "C" fn(node_host: *mut c_void, surface: ModuleHostTableSurfaceHandle),
    /// Open a playback stream through the engine's audio device backend in the
    /// requested format, and write the format and device period it opened
    /// with. Minor 3.
    pub audio_playback_stream_open: unsafe extern "C" fn(
        node_host: *mut c_void,
        request: *const ModuleHostTableAudioPlaybackStreamRequest,
        opened_project: *mut ModuleHostTableAudioStreamHandle,
        opened_playback_stream: *mut ModuleHostTableOpenedAudioPlaybackStream,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Begin calling `fill_callback` with `callback_context` each time the
    /// device needs samples, replacing any callback an earlier call installed.
    /// The replaced callback is not called once this returns. Minor 3.
    pub audio_playback_stream_start: unsafe extern "C" fn(
        node_host: *mut c_void,
        stream: ModuleHostTableAudioStreamHandle,
        fill_callback: ModuleHostTableAudioBlockRequestedByDeviceCallback,
        callback_context: *mut c_void,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Stop asking; the callback is not called again once this returns.
    /// Minor 3.
    pub audio_playback_stream_stop: unsafe extern "C" fn(
        node_host: *mut c_void,
        stream: ModuleHostTableAudioStreamHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// [`MODULE_HOST_TABLE_STATUS_OK`] while the device serves the stream;
    /// once it stopped, the device status of why, `MODULE_HOST_TABLE_STATUS_DEVICE_MISSING` or
    /// `MODULE_HOST_TABLE_STATUS_DEVICE_NOT_PERMITTED`, with the failure written, a device another
    /// program took answering missing; [`MODULE_HOST_TABLE_STATUS_DEVICE_BUSY`] only once a later
    /// open of the device by the same node took the stream over; and
    /// [`MODULE_HOST_TABLE_STATUS_ENDED`], with the failure written, once the host ended the
    /// stream while its device still served it. Minor 3; before minor 16 a stopped stream
    /// answered [`MODULE_HOST_TABLE_STATUS_ENDED`] whatever ended it.
    pub audio_playback_stream_liveness: unsafe extern "C" fn(
        node_host: *mut c_void,
        stream: ModuleHostTableAudioStreamHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Stop asking and close the stream; its handle names nothing after.
    /// Minor 3.
    pub audio_playback_stream_close:
        unsafe extern "C" fn(node_host: *mut c_void, stream: ModuleHostTableAudioStreamHandle),
    /// Minor 4: adopt a foreign IOSurface as a surface the graph can resolve,
    /// registered as written by a foreign device. macOS only; refused by name
    /// elsewhere.
    pub surface_import_iosurface: unsafe extern "C" fn(
        node_host: *mut c_void,
        iosurface_import: *const ModuleHostTableIOSurfaceImport,
        imported_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 5: write CPU pixels over every pixel of an output-pool texture of
    /// the same extent, swapping channel order between `bgra32` and `rgba32`
    /// where the texture's differs, and return once the texture's next reader
    /// sees them.
    pub surface_write_from_host_memory: unsafe extern "C" fn(
        node_host: *mut c_void,
        destination: ModuleHostTableSurfaceHandle,
        host_memory_pixels: *const ModuleHostTableHostMemoryPixels,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 6: lend native code the surface a message names by
    /// `surface_id`, such as an upstream node's frame, to convert from.
    /// Releasing it gives back only the lend; the surface stays its
    /// publisher's.
    pub surface_lend_by_surface_id: unsafe extern "C" fn(
        node_host: *mut c_void,
        surface_id: ModuleHostTableUtf8,
        lent_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 7: lease the runtime's shared native service `service_name` for
    /// this node, the runtime starting it when no node holds a lease on it.
    /// Refused by name when the runtime offers no such service or it failed.
    pub shared_native_service_lease_acquire: unsafe extern "C" fn(
        node_host: *mut c_void,
        service_name: ModuleHostTableUtf8,
        granted_lease: *mut ModuleHostTableSharedNativeServiceLease,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 7: [`MODULE_HOST_TABLE_STATUS_OK`] while the leased service runs,
    /// [`MODULE_HOST_TABLE_STATUS_EMPTY`] while the runtime starts it again,
    /// and [`MODULE_HOST_TABLE_STATUS_ENDED`], with the reason written, once
    /// it failed for good.
    pub shared_native_service_lease_state: unsafe extern "C" fn(
        node_host: *mut c_void,
        lease: ModuleHostTableSharedNativeServiceLeaseHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 7: give a lease back; the service stops a grace after its last.
    pub shared_native_service_lease_release: unsafe extern "C" fn(
        node_host: *mut c_void,
        lease: ModuleHostTableSharedNativeServiceLeaseHandle,
    ),
    /// Minor 7: fail this node for good with `reason`, which the graph shows;
    /// the rest of the project keeps running and the node is not started
    /// again. The first reason a node gives is the one kept.
    pub node_fail_unrecoverably: unsafe extern "C" fn(
        node_host: *mut c_void,
        reason: ModuleHostTableUtf8,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 8: open the camera named `camera_name`, in this process: on Linux a
    /// PipeWire `Video/Source` node any portal-based application can select, on
    /// macOS and Windows Tato Studio Camera. Refused by name where the camera is
    /// not there or cannot carry that name.
    pub virtual_camera_stream_open: unsafe extern "C" fn(
        node_host: *mut c_void,
        camera_name: ModuleHostTableUtf8,
        opened_camera: *mut ModuleHostTableVirtualCameraStreamHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 8: offer one even-width extent as YUY2 frames at
    /// `frames_per_second`, `0` taking the camera's default; replaces any
    /// extent offered earlier, and consumers re-negotiate.
    pub virtual_camera_stream_offer_extent: unsafe extern "C" fn(
        node_host: *mut c_void,
        camera: ModuleHostTableVirtualCameraStreamHandle,
        width: u32,
        height: u32,
        frames_per_second: u32,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 8: copy one YUY2 picture of the offered extent — `height` rows
    /// `stride_bytes` apart in `yuyv_rows` — into the camera's next free
    /// buffer, stamped `timestamp_ns`, and write what became of it as one of
    /// the `MODULE_HOST_TABLE_VIRTUAL_CAMERA_FRAME_*` values. Never waits on a
    /// consumer.
    pub virtual_camera_stream_write_yuyv_frame: unsafe extern "C" fn(
        node_host: *mut c_void,
        camera: ModuleHostTableVirtualCameraStreamHandle,
        yuyv_rows: ModuleHostTableBytes,
        stride_bytes: u32,
        timestamp_ns: i64,
        frame_presentation: *mut u32,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 8: [`MODULE_HOST_TABLE_STATUS_OK`] while the camera node lives;
    /// [`MODULE_HOST_TABLE_STATUS_ENDED`], with the failure written, once
    /// PipeWire dropped it.
    pub virtual_camera_stream_liveness: unsafe extern "C" fn(
        node_host: *mut c_void,
        camera: ModuleHostTableVirtualCameraStreamHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 8: remove the camera node; its handle names nothing after.
    pub virtual_camera_stream_close: unsafe extern "C" fn(
        node_host: *mut c_void,
        camera: ModuleHostTableVirtualCameraStreamHandle,
    ),
    /// Minor 9: read every pixel of a four-byte surface of the same extent,
    /// such as an upstream node's frame lent by surface id, into the caller's
    /// memory, swapping channel order between `bgra32` and `rgba32` where the
    /// surface's differs.
    pub surface_read_into_host_memory: unsafe extern "C" fn(
        node_host: *mut c_void,
        source: ModuleHostTableSurfaceHandle,
        host_memory_pixels_to_fill: *const ModuleHostTableHostMemoryPixelsToFill,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 10: the time on the node's project clock at `machine_instant_ns`,
    /// a reading of [`ModuleHostTable::monotonic_now_ns`]'s clock; the instant
    /// itself in a real-time project, and the open step's time while the
    /// project's clock steps.
    pub project_time_ns_of_a_machine_instant:
        unsafe extern "C" fn(node_host: *mut c_void, machine_instant_ns: i64) -> i64,
    /// Minor 11: the descriptor of the payload a read message carries.
    pub input_message_payload_descriptor: unsafe extern "C" fn(
        node_host: *mut c_void,
        read_message: *const ModuleHostTableReadMessage,
        payload_descriptor: *mut ModuleHostTablePayloadDescriptor,
    ) -> ModuleHostTableStatus,
    /// Minor 11: lend native code the GPU pool slot frame a read message's
    /// Image frame or GPU pool slot frame descriptor names, claimed against
    /// its producer's reuse until the lent surface is released; a message of
    /// any other kind is refused naming it.
    pub input_message_lend_pooled_gpu_frame: unsafe extern "C" fn(
        node_host: *mut c_void,
        read_message: *const ModuleHostTableReadMessage,
        lent_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 11: publish `payload` described by `payload_descriptor`, as
    /// [`ModuleHostTable::output_port_write`] publishes plain bytes.
    pub output_port_write_described: unsafe extern "C" fn(
        node_host: *mut c_void,
        port: ModuleHostTablePortHandle,
        payload: ModuleHostTableBytes,
        timestamp_ns: i64,
        starts_group: u32,
        payload_descriptor: *const ModuleHostTablePayloadDescriptor,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 11: the GPU pool slot frame descriptor of a texture acquired
    /// from the node's output pool, which an Image frame written of it
    /// carries in its body's first 40 bytes.
    pub surface_gpu_pool_slot_frame: unsafe extern "C" fn(
        node_host: *mut c_void,
        surface: ModuleHostTableSurfaceHandle,
        gpu_pool_slot_frame: *mut ModuleHostTablePayloadDescriptor,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 12: declare `given_up_group_count` groups given up before the
    /// port's next write, which its readers count as lost since their last
    /// read when that write reaches them.
    pub output_port_declare_groups_given_up_before_the_next_write:
        unsafe extern "C" fn(
            node_host: *mut c_void,
            port: ModuleHostTablePortHandle,
            given_up_group_count: u64,
            error_message: *mut ModuleHostTableErrorMessage,
        ) -> ModuleHostTableStatus,
    /// Minor 13: refuse `call`, a call of the module's own too slow to run
    /// every frame, which does what `call_does` names (a
    /// `MODULE_HOST_TABLE_CALL_*`), while a frame of the node's runs on this
    /// thread, in the words the host refuses its own such calls with. OK in
    /// the node's body, in a build, and anywhere else.
    pub call_refused_while_a_frame_runs: unsafe extern "C" fn(
        node_host: *mut c_void,
        call_does: u32,
        call: ModuleHostTableUtf8,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 16: the end of the value the build of the node's computed value
    /// running on this thread returns, for what the build opens, such as a
    /// device, to end that value once it stops serving it. Refused outside a
    /// build.
    pub computed_value_end_of_the_value_being_built: unsafe extern "C" fn(
        node_host: *mut c_void,
        computed_value_end: *mut ModuleHostTableComputedValueEndHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    )
        -> ModuleHostTableStatus,
    /// Minor 16: end the value, its device having stopped serving it for the
    /// reason `device_status` names, a `MODULE_HOST_TABLE_STATUS_DEVICE_*`,
    /// in `words`; from any thread. The node shows the device's kind and its
    /// value is built again after the runtime's doubling wait. Minor 17:
    /// `device_status` may be [`MODULE_HOST_TABLE_STATUS_ENDED`], the host
    /// having ended the device stream while its device still served it, which
    /// the node shows as a stream the runtime ended.
    /// [`MODULE_HOST_TABLE_STATUS_OK`] once ended, and
    /// [`MODULE_HOST_TABLE_STATUS_EMPTY`] for a value already replaced or
    /// ended, or one of a node that stopped.
    pub computed_value_end_by_its_device: unsafe extern "C" fn(
        node_host: *mut c_void,
        computed_value_end: ModuleHostTableComputedValueEndHandle,
        device_status: ModuleHostTableStatus,
        words: ModuleHostTableUtf8,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 16: give the end back; its handle names nothing after.
    pub computed_value_end_release: unsafe extern "C" fn(
        node_host: *mut c_void,
        computed_value_end: ModuleHostTableComputedValueEndHandle,
    ),
    /// Minor 18: call `write(write_context)` once, on this thread, to write the device frame of
    /// place `sequence`, captured at `capture_machine_ns`, on the tick of the beat it maps to while
    /// the node's project names it its beat source. Answers what `write` answers.
    pub device_frame_write_on_the_projects_beat: unsafe extern "C" fn(
        node_host: *mut c_void,
        sequence: u64,
        capture_machine_ns: i64,
        write: ModuleHostTableDeviceFrameWrite,
        write_context: *mut c_void,
    ) -> ModuleHostTableStatus,
    /// Minor 19: adopt the memory behind an opaque Windows handle as a surface the graph can
    /// resolve, and hand back its handle; refused by name off Windows.
    pub surface_import_opaque_win32_handle: unsafe extern "C" fn(
        node_host: *mut c_void,
        opaque_win32_handle_import: *const ModuleHostTableOpaqueWin32HandleImport,
        imported_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 20: adopt a shared Direct3D 11 texture as a surface the graph can resolve, and
    /// hand back its handle; refused by name off Windows.
    pub surface_import_d3d11_texture: unsafe extern "C" fn(
        node_host: *mut c_void,
        d3d11_texture_import: *const ModuleHostTableD3D11TextureImport,
        imported_surface: *mut ModuleHostTableSurfaceHandle,
        error_message: *mut ModuleHostTableErrorMessage,
    ) -> ModuleHostTableStatus,
    /// Minor 21: begin timing what this thread does as the block `name`, cut to 64 bytes, for a
    /// recording of the project and the node's timings, until its one [`ModuleHostTable::block_end`].
    pub block_begin: unsafe extern "C" fn(
        node_host: *mut c_void,
        name: ModuleHostTableUtf8,
    ) -> ModuleHostTableTimedBlockHandle,
    /// Minor 21: end the block, once and on the thread it began on; `failed` is non-zero for one
    /// that did. Ending it again may cost another block its end.
    pub block_end: unsafe extern "C" fn(
        node_host: *mut c_void,
        block: ModuleHostTableTimedBlockHandle,
        failed: u32,
    ),
    /// Minor 21: report that what `name` names is `value` now, for a recording of the project.
    pub report_value:
        unsafe extern "C" fn(node_host: *mut c_void, name: ModuleHostTableUtf8, value: f64),
}

#[cfg(test)]
mod layout_regression_tests;
