// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Handing a tab's painted textures to its node on Windows: each copied into a texture of the
//! tab's own and named to the node, which reads it while CEF paints on.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use tatolab_browser_tab_protocol::{
    BrowserHostTabLogLevel, BrowserHostTabRequest, D3D11TextureOpenedInTheNode,
    TabProtocolMessageFromBrowserHost, TabProtocolSocketFailure,
};
use windows::Win32::Foundation::HANDLE;

use super::{BrowserHostTab, PAINTS_BETWEEN_REPORTS};
use crate::windows_copies_of_painted_textures::{CopiesOfPaintedTextures, PaintedTextureCopied};

/// How many paints in a row may miss the node, once it was handed one, before its tab opens again.
const MOST_PAINTED_TEXTURES_NOT_HANDED_OVER_IN_A_ROW: u32 = 30;

/// One tab's copies, and how handing them over goes.
pub(super) struct PaintedTexturesCopiedForTheNode {
    /// Locked by the thread CEF paints on alone, across the copy and the send.
    copies: Mutex<CopiesOfPaintedTextures>,
    /// Those the node read since the last paint, whose copies the next paint may reuse.
    read_by_the_node: Mutex<Vec<u64>>,
    not_handed_over: AtomicU64,
    not_handed_over_in_a_row: AtomicU32,
    one_was_handed_over: AtomicBool,
}

impl PaintedTexturesCopiedForTheNode {
    pub(super) fn of_a_tab(tab_request: &BrowserHostTabRequest) -> Self {
        Self {
            copies: Mutex::new(CopiesOfPaintedTextures::of_a_tab(
                tab_request.width,
                tab_request.height,
                tab_request.frame_slot_count as usize,
            )),
            read_by_the_node: Mutex::new(Vec::new()),
            not_handed_over: AtomicU64::new(0),
            not_handed_over_in_a_row: AtomicU32::new(0),
            one_was_handed_over: AtomicBool::new(false),
        }
    }

    /// Note a texture the node read, without waiting for a paint being copied or sent.
    pub(super) fn the_node_has_read(&self, painted_texture_number: u64) {
        self.read_by_the_node().push(painted_texture_number);
    }

    fn read_by_the_node(&self) -> MutexGuard<'_, Vec<u64>> {
        self.read_by_the_node
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The copies, those the node has read free for the next paint.
    fn copies_the_node_is_done_with_let_go_of(&self) -> MutexGuard<'_, CopiesOfPaintedTextures> {
        let mut copies = self
            .copies
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for read in std::mem::take(&mut *self.read_by_the_node()) {
            copies.let_go_of(read);
        }
        copies
    }
}

impl BrowserHostTab {
    /// Copy the texture CEF painted the page into and hand the copy to the
    /// node, which reads it while CEF paints on; with every copy still read,
    /// the paint is dropped.
    pub fn hand_a_copy_of_a_painted_texture_to_the_node(
        &self,
        painted_texture: *mut std::ffi::c_void,
    ) {
        if self.connection_ended() {
            return;
        }
        let painted_texture_number = self
            .next_painted_texture_number
            .fetch_add(1, Ordering::Relaxed);
        let copied_for_the_node = &self.painted_textures_copied_for_the_node;
        let mut copies = copied_for_the_node.copies_the_node_is_done_with_let_go_of();
        let handed_over = match copies.copy(HANDLE(painted_texture), painted_texture_number) {
            Ok(Some(copied)) => self.send_a_copied_painted_texture(&copied, painted_texture_number),
            Ok(None) => {
                self.frames_dropped_with_every_slot_held
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            Err(not_copied) => Err(not_copied.to_string()),
        };
        if handed_over.is_err() {
            copies.let_go_of(painted_texture_number);
        }
        drop(copies);
        match handed_over {
            Ok(()) => {
                copied_for_the_node
                    .not_handed_over_in_a_row
                    .store(0, Ordering::Relaxed);
                copied_for_the_node
                    .one_was_handed_over
                    .store(true, Ordering::Relaxed);
                self.count_one_painted_frame();
            }
            Err(refusal) => self.a_painted_texture_was_not_handed_over(&refusal),
        }
    }

    /// Send the copy's message, ending the connection where it was not sent whole, as
    /// [`Self::send_to_the_node`] does.
    fn send_a_copied_painted_texture(
        &self,
        copied: &PaintedTextureCopied<'_>,
        painted_texture_number: u64,
    ) -> Result<(), String> {
        let sent = self
            .writer_to_the_node
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .send_opening_in_the_node(copied.handle, |handle_value_in_the_node| {
                TabProtocolMessageFromBrowserHost::TexturePainted {
                    painted_texture_number,
                    width: self.tab_request.width,
                    height: self.tab_request.height,
                    pixel_format: copied.pixel_format.to_string(),
                    allocation_byte_size: 0,
                    plane_offsets_bytes: Vec::new(),
                    plane_strides_bytes: Vec::new(),
                    drm_format_modifier: 0,
                    d3d11_texture: Some(D3D11TextureOpenedInTheNode {
                        shared_texture_number: copied.shared_texture_number,
                        handle_value_in_the_node,
                    }),
                }
            });
        sent.map_err(|failure| {
            if !matches!(
                failure,
                TabProtocolSocketFailure::Encoding(_)
                    | TabProtocolSocketFailure::HandleNotOpenedInTheNode(_)
            ) {
                self.end_the_connection();
            }
            failure.to_string()
        })
    }

    /// Report a paint the node was not handed. Once the node was handed one it waits for the next
    /// however long, so [`MOST_PAINTED_TEXTURES_NOT_HANDED_OVER_IN_A_ROW`] end the connection, and
    /// the node opens the tab again.
    fn a_painted_texture_was_not_handed_over(&self, refusal: &str) {
        let copied_for_the_node = &self.painted_textures_copied_for_the_node;
        let not_handed_over = copied_for_the_node
            .not_handed_over
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        if not_handed_over == 1 || not_handed_over.is_multiple_of(PAINTS_BETWEEN_REPORTS) {
            self.log_to_the_node(
                BrowserHostTabLogLevel::Warn,
                format!(
                    "{not_handed_over} painted textures were not handed over, the latest because \
                     {refusal}"
                ),
            );
        }
        let in_a_row = copied_for_the_node
            .not_handed_over_in_a_row
            .fetch_add(1, Ordering::Relaxed)
            + 1;
        if in_a_row >= MOST_PAINTED_TEXTURES_NOT_HANDED_OVER_IN_A_ROW
            && copied_for_the_node
                .one_was_handed_over
                .load(Ordering::Relaxed)
        {
            self.end_the_connection();
        }
    }
}
