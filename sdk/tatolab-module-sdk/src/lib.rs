// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The module host table a Tatolab module's native half reaches its node
//! through: the node's lent ports, its log, the engine's monotonic clock, its
//! stop flag, the host's capabilities, the engine's audio capture and playback
//! devices, marks of a recording, surface import, output textures, color conversion, host-memory
//! pixel writes, leases on the runtime's shared native services and a PipeWire
//! virtual camera, from any thread, without Python.
//!
//! The lent `tatolab.runtime` builds the table; a node's Python half opens it
//! with `ctx.open_module_host_table(output_ports=[...], input_ports=[...])` and
//! hands the capsule to its native half, which reads it with
//! [`ModuleHost::from_python_module_host_table_capsule`] (feature `pyo3`) or
//! [`ModuleHost::from_module_host_table_pointer`].
//!
//! A `#[function_node]` function (feature `function-node`) is a function node
//! written in Rust: [`function_node`] carries its grammar.

pub mod color_space_names;
pub mod function_node;
#[cfg(feature = "pyo3")]
mod function_node_python_declaration;
pub mod module_host;
pub mod module_host_audio_capture;
pub mod module_host_audio_playback;
pub mod module_host_blocks_and_values;
pub mod module_host_call_refused_in_a_frame;
pub mod module_host_computed_value_end;
pub mod module_host_device_frame_on_the_beat;
pub mod module_host_device_refusal;
pub mod module_host_payload_descriptor;
#[cfg(feature = "pyo3")]
mod module_host_python_capsule;
pub mod module_host_shared_native_service;
pub mod module_host_table_abi;
#[cfg(feature = "tracing")]
pub mod module_host_tracing;
pub mod module_host_virtual_camera;

pub use module_host::{
    ModuleHost, ModuleHostColorInfo, ModuleHostError, ModuleHostForeignD3D11Texture,
    ModuleHostForeignDmaBuf, ModuleHostForeignIOSurface, ModuleHostForeignOpaqueWin32Handle,
    ModuleHostHostMemoryPixels, ModuleHostHostMemoryPixelsToFill, ModuleHostInputPort,
    ModuleHostLogLevel, ModuleHostNodeOutputTextureRequest, ModuleHostOutputPort,
    ModuleHostReadMessage, ModuleHostSurface, refuse_a_module_host_table_this_module_cannot_read,
};
pub use module_host_audio_capture::{
    ModuleHostAudioCaptureStream, ModuleHostAudioCaptureStreamLiveness,
    ModuleHostAudioCaptureStreamRequest, ModuleHostAudioSampleFormat, ModuleHostAudioStreamFormat,
    ModuleHostCapturedAudioBlock, ModuleHostCapturedAudioBlockHandOff,
};
pub use module_host_audio_playback::{
    ModuleHostAudioBlockForPlaybackHandOff, ModuleHostAudioBlockRequestedByDevice,
    ModuleHostAudioPlaybackStream, ModuleHostAudioPlaybackStreamLiveness,
    ModuleHostAudioPlaybackStreamRequest,
};
pub use module_host_blocks_and_values::ModuleHostTimedBlock;
pub use module_host_call_refused_in_a_frame::ModuleHostCallTooSlowForAFrame;
pub use module_host_computed_value_end::{
    ModuleHostComputedValueEnd, ModuleHostDeviceStoppedServing, ModuleHostDeviceStreamEnded,
    ModuleHostEndOfADevicesValue,
};
pub use module_host_device_refusal::{DEVICE_REFUSED_PYTHON_MODULE, ModuleHostWhyTheDeviceRefused};
#[cfg(feature = "pyo3")]
pub use module_host_device_refusal::{raised_as_a_device_refusal, the_device_refusal_raised};
pub use module_host_payload_descriptor::{
    MODULE_HOST_H273_UNSPECIFIED, MODULE_HOST_NO_COLOR_SPACE, ModuleHostChannelsBlock,
    ModuleHostChannelsBlockSampleType, ModuleHostImageFrame, ModuleHostImageFrameH273Color,
    ModuleHostPayloadDescriptorRefusal, codec_of_a_packets_unit, packets_unit_payload_descriptor,
    records_message_payload_descriptor,
};
pub use module_host_shared_native_service::{
    ModuleHostSharedNativeServiceLease, ModuleHostSharedNativeServiceState,
};
pub use module_host_table_abi::{
    MODULE_HOST_TABLE_ABI_MAJOR, MODULE_HOST_TABLE_ABI_MINOR,
    MODULE_HOST_TABLE_PYTHON_CAPSULE_NAME, ModuleHostTable,
    ModuleHostTableFunctionNodeEvaluateEntry, ModuleHostTablePayloadDescriptor,
};
pub use module_host_virtual_camera::{
    ModuleHostVirtualCameraFramePresentation, ModuleHostVirtualCameraStream,
};
