// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The reader's side of the shared memory: found when a project starts sending, let go when it stops.

use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use streamlib_windows_virtual_camera_contract::shared_picture_memory::{
    SHARED_PICTURE_MEMORY_BYTES, SHARED_PICTURE_MEMORY_NAME, SHARED_PICTURE_MEMORY_WORDS,
    SharedPictureFound, SharedPictureReader, YuyvPicture, sender_id_in, sender_presence_name,
    size_of_the_newest_picture_in,
};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::{
    FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{OpenEventW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::core::{HSTRING, Owned, Result};

/// How long after finding no picture the memory is looked for again.
const LOOKED_FOR_AGAIN_AFTER: Duration = Duration::from_millis(500);

/// How long one picture stays the newest before the reader asks whether its sender still runs. A
/// project may show one picture for hours, so an old picture alone says nothing.
const SENDER_LOOKED_FOR_AFTER: Duration = Duration::from_secs(1);

/// The shared memory mapped to be read and never written.
struct SharedPictureMemoryView {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the mapping belongs to the process, not to the thread that made it.
unsafe impl Send for SharedPictureMemoryView {}

impl SharedPictureMemoryView {
    /// Map the memory; refused where no runtime made any, or it is smaller than the layout.
    fn open() -> Result<Self> {
        // SAFETY: the name outlives the call, the handle is owned, and a view outlives the handle
        // it was made from.
        unsafe {
            let mapping: Owned<HANDLE> = Owned::new(OpenFileMappingW(
                FILE_MAP_READ.0,
                false,
                &HSTRING::from(SHARED_PICTURE_MEMORY_NAME),
            )?);
            let address = MapViewOfFile(*mapping, FILE_MAP_READ, 0, 0, SHARED_PICTURE_MEMORY_BYTES);
            if address.Value.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            Ok(Self { address })
        }
    }

    fn words(&self) -> &[AtomicU32] {
        // SAFETY: the view is that many bytes, page-aligned, and lives as long as `self`. Another
        // process writes it meanwhile, which the atomics allow for.
        unsafe {
            std::slice::from_raw_parts(self.address.Value.cast(), SHARED_PICTURE_MEMORY_WORDS)
        }
    }
}

impl Drop for SharedPictureMemoryView {
    fn drop(&mut self) {
        // SAFETY: unmaps the view `open` made, once.
        let _ = unsafe { UnmapViewOfFile(self.address) };
    }
}

/// The size of the picture a project sends now, or `None` where none does.
pub(crate) fn size_a_project_sends_now() -> Option<(u32, u32)> {
    let memory = SharedPictureMemoryView::open().ok()?;
    size_of_the_newest_picture_in(memory.words())
}

/// Whether the runtime that sends as `sender_id` still runs, killed ones included.
fn the_sender_runs(sender_id: u64) -> bool {
    let name = HSTRING::from(sender_presence_name(sender_id));
    // SAFETY: the name outlives the call, and the handle is closed at once.
    unsafe {
        OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, &name)
            .map(|event| drop(Owned::new(event)))
            .is_ok()
    }
}

/// The newest picture a project sends, across projects and runtimes coming and going.
#[derive(Default)]
pub(crate) struct PicturesAProjectSends {
    memory: Option<SharedPictureMemoryView>,
    reader: SharedPictureReader,
    not_looked_for_before: Option<Instant>,
    sender_last_known_to_run: Option<Instant>,
}

impl PicturesAProjectSends {
    /// The newest picture at `now`, or `None` while no project sends one.
    pub(crate) fn newest(&mut self, now: Instant) -> Option<&YuyvPicture> {
        if self.memory.is_none() {
            if self
                .not_looked_for_before
                .is_some_and(|before| now < before)
            {
                return None;
            }
            self.not_looked_for_before = Some(now + LOOKED_FOR_AGAIN_AFTER);
            self.memory = SharedPictureMemoryView::open().ok();
        }
        let words = self.memory.as_ref()?.words();
        let a_project_sends = match self.reader.read(words) {
            SharedPictureFound::Nothing => false,
            SharedPictureFound::ANewOne => {
                self.sender_last_known_to_run = Some(now);
                true
            }
            SharedPictureFound::TheSameOne => {
                let was_known_lately = self
                    .sender_last_known_to_run
                    .is_some_and(|last| now.duration_since(last) < SENDER_LOOKED_FOR_AFTER);
                let runs = was_known_lately || sender_id_in(words).is_some_and(the_sender_runs);
                if runs && !was_known_lately {
                    self.sender_last_known_to_run = Some(now);
                }
                runs
            }
        };
        if !a_project_sends {
            // Let go of, so what a killed runtime left is not kept in memory by its readers.
            self.memory = None;
            self.reader.forget_the_picture();
            self.not_looked_for_before = Some(now + LOOKED_FOR_AGAIN_AFTER);
        }
        self.reader.picture()
    }
}
