// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Making and reading the plain values a call through the table carries.

use super::{
    MODULE_HOST_TABLE_ERROR_MESSAGE_CAPACITY_BYTES,
    MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES, MODULE_HOST_TABLE_PAYLOAD_KIND_BYTES,
    ModuleHostTableBytes, ModuleHostTableErrorMessage, ModuleHostTablePayloadDescriptor,
    ModuleHostTableReadMessage, ModuleHostTableUtf8,
};

impl ModuleHostTablePayloadDescriptor {
    /// The descriptor of a payload that is plain bytes.
    pub const fn bytes() -> Self {
        Self {
            kind: MODULE_HOST_TABLE_PAYLOAD_KIND_BYTES,
            body: [0; MODULE_HOST_TABLE_PAYLOAD_DESCRIPTOR_BODY_BYTES],
        }
    }
}

impl ModuleHostTableUtf8 {
    /// A view of `text` for the length of a call.
    pub fn of(text: &str) -> Self {
        Self {
            bytes: text.as_ptr(),
            length: text.len(),
        }
    }

    /// The text this names.
    ///
    /// # Safety
    ///
    /// `bytes` points at `length` valid UTF-8 bytes that outlive `'text`.
    pub unsafe fn as_str<'text>(self) -> Result<&'text str, std::str::Utf8Error> {
        if self.length == 0 {
            return Ok("");
        }
        // SAFETY: the caller's contract.
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(self.bytes, self.length) })
    }
}

impl ModuleHostTableBytes {
    /// A view of `payload` for the length of a call.
    pub fn of(payload: &[u8]) -> Self {
        Self {
            bytes: payload.as_ptr(),
            length: payload.len(),
        }
    }

    /// The bytes this names.
    ///
    /// # Safety
    ///
    /// `bytes` points at `length` readable bytes that outlive `'payload`.
    pub unsafe fn as_slice<'payload>(self) -> &'payload [u8] {
        if self.length == 0 {
            return &[];
        }
        // SAFETY: the caller's contract.
        unsafe { std::slice::from_raw_parts(self.bytes, self.length) }
    }
}

impl ModuleHostTableErrorMessage {
    /// An empty buffer for one call.
    pub const fn empty() -> Self {
        Self {
            bytes: [0; MODULE_HOST_TABLE_ERROR_MESSAGE_CAPACITY_BYTES],
            length: 0,
        }
    }

    /// Write `message`, cut at the last UTF-8 boundary that fits.
    pub fn write(&mut self, message: &str) {
        let mut length = message
            .len()
            .min(MODULE_HOST_TABLE_ERROR_MESSAGE_CAPACITY_BYTES);
        while !message.is_char_boundary(length) {
            length -= 1;
        }
        self.bytes[..length].copy_from_slice(&message.as_bytes()[..length]);
        self.length = length as u32;
    }

    /// The message written, lossily if a host wrote bytes that are not UTF-8.
    pub fn message(&self) -> String {
        let length = (self.length as usize).min(MODULE_HOST_TABLE_ERROR_MESSAGE_CAPACITY_BYTES);
        String::from_utf8_lossy(&self.bytes[..length]).into_owned()
    }
}

impl ModuleHostTableReadMessage {
    /// A message slot for one read.
    pub const fn empty() -> Self {
        Self {
            payload: std::ptr::null(),
            payload_length: 0,
            timestamp_ns: 0,
            starts_group: 0,
            reserved: 0,
            lost_since_last_read: 0,
            host_owned_message: std::ptr::null_mut(),
        }
    }
}
