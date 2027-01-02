// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The numbers of the fields a recording writes, from `protos/perfetto/trace` in Perfetto's
//! repository, one module for each message.

/// `Trace`.
pub(in super::super) mod trace_field {
    pub(in super::super::super) const PACKET: u64 = 1;
}

/// `TracePacket`.
pub(in super::super) mod trace_packet_field {
    pub(in super::super::super) const CLOCK_SNAPSHOT: u64 = 6;
    pub(in super::super::super) const TIMESTAMP: u64 = 8;
    pub(in super::super::super) const TRUSTED_PACKET_SEQUENCE_ID: u64 = 10;
    pub(in super::super::super) const TRACK_EVENT: u64 = 11;
    pub(in super::super::super) const INTERNED_DATA: u64 = 12;
    pub(in super::super::super) const SEQUENCE_FLAGS: u64 = 13;
    pub(in super::super::super) const TRACE_PACKET_DEFAULTS: u64 = 59;
    pub(in super::super::super) const TRACK_DESCRIPTOR: u64 = 60;
    /// No field of Perfetto's, which passes over one it does not know: what Tatolab keeps beside a
    /// recording, as JSON, in a file it was exported into.
    pub(in super::super::super) const PUT_THERE_BY_AN_EXPORT: u64 = 50_000;
}

/// `TracePacketDefaults`.
pub(in super::super) mod trace_packet_defaults_field {
    pub(in super::super::super) const TIMESTAMP_CLOCK_ID: u64 = 58;
}

/// `ClockSnapshot`.
pub(in super::super) mod clock_snapshot_field {
    pub(in super::super::super) const CLOCKS: u64 = 1;
}

/// `ClockSnapshot.Clock`.
pub(in super::super) mod clock_field {
    pub(in super::super::super) const CLOCK_ID: u64 = 1;
    pub(in super::super::super) const TIMESTAMP: u64 = 2;
}

/// `TrackDescriptor`.
pub(in super::super) mod track_descriptor_field {
    pub(in super::super::super) const UUID: u64 = 1;
    pub(in super::super::super) const NAME: u64 = 2;
    pub(in super::super::super) const PARENT_UUID: u64 = 5;
    pub(in super::super::super) const COUNTER: u64 = 8;
    pub(in super::super::super) const DESCRIPTION: u64 = 14;
}

/// `TrackEvent`.
pub(in super::super) mod track_event_field {
    pub(in super::super::super) const DEBUG_ANNOTATIONS: u64 = 4;
    pub(in super::super::super) const TYPE: u64 = 9;
    pub(in super::super::super) const NAME_IID: u64 = 10;
    pub(in super::super::super) const TRACK_UUID: u64 = 11;
    pub(in super::super::super) const NAME: u64 = 23;
    pub(in super::super::super) const COUNTER_VALUE: u64 = 30;
    pub(in super::super::super) const DOUBLE_COUNTER_VALUE: u64 = 44;
    pub(in super::super::super) const FLOW_IDS: u64 = 47;
    pub(in super::super::super) const TERMINATING_FLOW_IDS: u64 = 48;
}

/// `DebugAnnotation`.
pub(in super::super) mod debug_annotation_field {
    pub(in super::super::super) const NAME_IID: u64 = 1;
    pub(in super::super::super) const UINT_VALUE: u64 = 3;
    pub(in super::super::super) const INT_VALUE: u64 = 4;
    pub(in super::super::super) const STRING_VALUE: u64 = 6;
    pub(in super::super::super) const STRING_VALUE_IID: u64 = 17;
}

/// `InternedData`.
pub(in super::super) mod interned_data_field {
    pub(in super::super::super) const EVENT_NAMES: u64 = 2;
    pub(in super::super::super) const DEBUG_ANNOTATION_NAMES: u64 = 3;
    pub(in super::super::super) const DEBUG_ANNOTATION_STRING_VALUES: u64 = 29;
}

/// `EventName`, `DebugAnnotationName` and `InternedString`.
pub(in super::super) mod interned_name_field {
    pub(in super::super::super) const IID: u64 = 1;
    pub(in super::super::super) const NAME: u64 = 2;
}
