// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A stand-in for the runtime: the shared memory and the presence event it holds while it sends.

use std::ops::Deref;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use streamlib_windows_virtual_camera_contract::shared_picture_memory::{
    SHARED_PICTURE_MEMORY_BYTES, SHARED_PICTURE_MEMORY_NAME, SHARED_PICTURE_MEMORY_WORDS,
    SharedPictureSender, sender_presence_name,
};
use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE,
    UnmapViewOfFile,
};
use windows::Win32::System::Threading::CreateEventW;
use windows::core::{HSTRING, Owned};

struct WritableView {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
    _mapping: Owned<HANDLE>,
}

impl Deref for WritableView {
    type Target = [AtomicU32];

    fn deref(&self) -> &[AtomicU32] {
        unsafe {
            std::slice::from_raw_parts(self.address.Value.cast(), SHARED_PICTURE_MEMORY_WORDS)
        }
    }
}

impl Drop for WritableView {
    fn drop(&mut self) {
        unsafe { UnmapViewOfFile(self.address) }.unwrap();
    }
}

pub(crate) struct SendingProject {
    sender: SharedPictureSender<WritableView>,
    _presence: Owned<HANDLE>,
}

impl SendingProject {
    pub(crate) fn start() -> Self {
        static NEXT_SENDER_ID: AtomicU64 = AtomicU64::new(0xfeed_0000_0001);
        let sender_id = NEXT_SENDER_ID.fetch_add(1, Ordering::Relaxed);
        unsafe {
            let presence = Owned::new(
                CreateEventW(
                    None,
                    true,
                    false,
                    &HSTRING::from(sender_presence_name(sender_id)),
                )
                .unwrap(),
            );
            let mapping = Owned::new(
                CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    SHARED_PICTURE_MEMORY_BYTES as u32,
                    &HSTRING::from(SHARED_PICTURE_MEMORY_NAME),
                )
                .unwrap(),
            );
            let address =
                MapViewOfFile(*mapping, FILE_MAP_WRITE, 0, 0, SHARED_PICTURE_MEMORY_BYTES);
            assert!(!address.Value.is_null());
            let view = WritableView {
                address,
                _mapping: mapping,
            };
            Self {
                sender: SharedPictureSender::start(view, sender_id).unwrap(),
                _presence: presence,
            }
        }
    }

    pub(crate) fn send_a_plain_picture(&self, width: u32, height: u32, luma: u8) {
        let rows: Vec<u8> = [luma, 128, luma, 128]
            .into_iter()
            .cycle()
            .take(width as usize * height as usize * 2)
            .collect();
        self.sender
            .send(width, height, &rows, width as usize * 2)
            .unwrap();
    }

    pub(crate) fn stop(self) {
        self.sender.stop();
    }

    /// End as a killed process does: every handle closed and nothing written.
    pub(crate) fn die_without_a_word(self) {}
}
