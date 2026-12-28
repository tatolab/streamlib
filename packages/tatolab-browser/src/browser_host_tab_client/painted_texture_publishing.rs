// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Publishing a texture the page painted into: adopted from the DMA-BUF it was
//! handed over as on Linux, from the IOSurface on macOS, from the shared
//! Direct3D 11 texture on Windows, and copied into the node's own output texture.

#[cfg(target_os = "linux")]
use std::fs::File;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::sync::atomic::Ordering;
#[cfg(target_os = "macos")]
use std::time::Duration;

#[cfg(target_os = "macos")]
use tatolab_browser_tab_protocol::RetainedPaintedIOSurface;
#[cfg(windows)]
use tatolab_module_sdk::ModuleHostForeignD3D11Texture;
#[cfg(target_os = "linux")]
use tatolab_module_sdk::ModuleHostForeignDmaBuf;
#[cfg(target_os = "macos")]
use tatolab_module_sdk::ModuleHostForeignIOSurface;
use tatolab_module_sdk::{ModuleHostColorInfo, ModuleHostSurface};

use super::{BrowserHostTabOfOneNode, OpenBrowserHostTabConnection};
#[cfg(target_os = "linux")]
use crate::painted_textures_adopted_by_the_node::PaintedTextureDmaBufIdentity;
use crate::painted_textures_adopted_by_the_node::{
    PaintedTextureHandedOver, PaintedTextureIdentity,
};

/// How many painted textures in a row may fail to copy, once one has copied,
/// before the tab opens again painting into frame slots.
const MOST_PAINTED_TEXTURE_COPIES_FAILED_IN_A_ROW: u32 = 30;

/// How long a node waits for the IOSurface a `TexturePainted` names to cross
/// its Mach port, which the host sends it on first.
#[cfg(target_os = "macos")]
const PAINTED_IOSURFACE_ARRIVAL_BUDGET: Duration = Duration::from_millis(100);

/// What a painted texture the node adopted is kept alive by: the DMA-BUF it
/// was handed over as on Linux, the IOSurface on macOS, the texture's handle on
/// Windows.
#[cfg(target_os = "linux")]
pub(super) type PaintedTextureKeptAliveBy = File;
#[cfg(target_os = "macos")]
pub(super) type PaintedTextureKeptAliveBy = RetainedPaintedIOSurface;
#[cfg(windows)]
pub(super) type PaintedTextureKeptAliveBy = OwnedHandle;

impl BrowserHostTabOfOneNode {
    /// Publish the texture the page painted into, adopting it the first time
    /// it is handed over; `Err` when it cannot be adopted, or when the first
    /// copy or [`MOST_PAINTED_TEXTURE_COPIES_FAILED_IN_A_ROW`] copies in a row
    /// fail, since the frame slots still work then.
    pub(super) fn publish_the_painted_texture(
        &self,
        connection: &mut OpenBrowserHostTabConnection,
        painted: PaintedTextureHandedOver,
    ) -> Result<(), String> {
        let (width, height) = (painted.width, painted.height);
        let Some(adopted_surface) = self.adopt_the_painted_texture(connection, painted)? else {
            return Ok(());
        };
        let painted_frame_texture = match self.acquire_a_painted_frame_texture(width, height) {
            Ok(painted_frame_texture) => painted_frame_texture,
            Err(refusal) => {
                self.drop_a_frame(&refusal);
                return Ok(());
            }
        };
        if let Err(refusal) = self.module_host.convert_surface_into(
            adopted_surface,
            &painted_frame_texture,
            &ModuleHostColorInfo::default(),
        ) {
            let refusal = format!("the texture the page painted into was not copied: {refusal}");
            connection.painted_texture_copies_failed_in_a_row += 1;
            let a_painted_texture_was_ever_copied = self
                .counters
                .frames_published_from_painted_textures
                .load(Ordering::Relaxed)
                > 0;
            if !a_painted_texture_was_ever_copied
                || connection.painted_texture_copies_failed_in_a_row
                    >= MOST_PAINTED_TEXTURE_COPIES_FAILED_IN_A_ROW
            {
                return Err(refusal);
            }
            self.drop_a_frame(&refusal);
            return Ok(());
        }
        connection.painted_texture_copies_failed_in_a_row = 0;
        match self.publish_the_painted_frame_texture(&painted_frame_texture, width, height) {
            Ok(()) => {
                self.counters
                    .frames_published_from_painted_textures
                    .fetch_add(1, Ordering::Relaxed);
                self.count_one_published_frame();
            }
            Err(refusal) => self.drop_a_frame(&refusal),
        }
        Ok(())
    }

    /// The surface the DMA-BUF texture `painted` names was adopted as,
    /// adopting it the first time; `None` while the node closes.
    #[cfg(target_os = "linux")]
    fn adopt_the_painted_texture<'adopted>(
        &self,
        connection: &'adopted mut OpenBrowserHostTabConnection,
        painted: PaintedTextureHandedOver,
    ) -> Result<Option<&'adopted ModuleHostSurface>, String> {
        let mut plane_dma_bufs = Vec::with_capacity(painted.plane_offsets_bytes.len());
        for _ in 0..painted.plane_offsets_bytes.len() {
            let plane_dma_buf =
                connection
                    .reader
                    .take_attached_descriptor()
                    .map_err(|failure| {
                        format!("a painted texture's plane did not arrive: {failure}")
                    })?;
            plane_dma_bufs.push(File::from(plane_dma_buf));
        }
        if self.closing.load(Ordering::Acquire) {
            return Ok(None);
        }
        let dma_buf_identity = PaintedTextureDmaBufIdentity::of_every_plane(&plane_dma_bufs)?;
        let Some(dma_buf) = plane_dma_bufs.into_iter().next() else {
            return Err("a painted texture was handed over with no plane".to_string());
        };
        let layout = painted.layout_in(PaintedTextureIdentity::DmaBuf(dma_buf_identity));
        let adopted_layout = layout.clone();
        connection
            .painted_textures_adopted
            .adopted_or_adopt(layout, dma_buf, |dma_buf| {
                self.module_host
                    .import_dma_buf(&ModuleHostForeignDmaBuf {
                        fd: dma_buf.as_raw_fd(),
                        width: adopted_layout.width,
                        height: adopted_layout.height,
                        pixel_format: &adopted_layout.pixel_format,
                        allocation_byte_size: adopted_layout.allocation_byte_size,
                        plane_offsets_bytes: &adopted_layout.plane_offsets_bytes,
                        plane_strides_bytes: &adopted_layout.plane_strides_bytes,
                        drm_format_modifier: adopted_layout.drm_format_modifier,
                    })
                    .map_err(|refusal| {
                        format!(
                            "the runtime did not adopt the {} texture the page painted into \
                             (DRM format modifier {:#x}): {refusal}",
                            adopted_layout.pixel_format, adopted_layout.drm_format_modifier
                        )
                    })
            })
            .map(Some)
    }

    /// The surface the IOSurface `painted` names was adopted as, adopting it
    /// the first time; `None` while the node closes.
    #[cfg(target_os = "macos")]
    fn adopt_the_painted_texture<'adopted>(
        &self,
        connection: &'adopted mut OpenBrowserHostTabConnection,
        painted: PaintedTextureHandedOver,
    ) -> Result<Option<&'adopted ModuleHostSurface>, String> {
        let receiver = connection
            .painted_iosurface_receiver
            .as_ref()
            .ok_or_else(|| {
                "the browser host painted a texture into a tab with no Mach port for it".to_string()
            })?;
        let iosurface = receiver
            .receive_painted_iosurface_numbered(
                painted.painted_texture_number,
                PAINTED_IOSURFACE_ARRIVAL_BUDGET,
            )
            .map_err(|failure| {
                format!(
                    "the IOSurface of painted texture {} did not arrive: {failure}",
                    painted.painted_texture_number
                )
            })?;
        if self.closing.load(Ordering::Acquire) {
            return Ok(None);
        }
        let layout = painted.layout_in(PaintedTextureIdentity::IOSurface {
            iosurface_id: iosurface.iosurface_id(),
        });
        let adopted_layout = layout.clone();
        connection
            .painted_textures_adopted
            .adopted_or_adopt(layout, iosurface, |iosurface| {
                self.module_host
                    .import_iosurface(&ModuleHostForeignIOSurface {
                        iosurface: iosurface.as_iosurface_ref(),
                        pixel_format: &adopted_layout.pixel_format,
                        width: adopted_layout.width,
                        height: adopted_layout.height,
                    })
                    .map_err(|refusal| {
                        format!(
                            "the runtime did not adopt the {} IOSurface the page painted into: \
                             {refusal}",
                            adopted_layout.pixel_format
                        )
                    })
            })
            .map(Some)
    }

    /// The surface the shared Direct3D 11 texture `painted` names was adopted
    /// as, adopting it the first time; `None` while the node closes.
    #[cfg(windows)]
    fn adopt_the_painted_texture<'adopted>(
        &self,
        connection: &'adopted mut OpenBrowserHostTabConnection,
        painted: PaintedTextureHandedOver,
    ) -> Result<Option<&'adopted ModuleHostSurface>, String> {
        if self.closing.load(Ordering::Acquire) {
            return Ok(None);
        }
        let layout = painted.layout_in(PaintedTextureIdentity::SharedD3D11Texture {
            shared_texture_number: painted.shared_texture_number,
        });
        let adopted_layout = layout.clone();
        connection
            .painted_textures_adopted
            .adopted_or_adopt(layout, painted.shared_texture_handle, |handle| {
                self.module_host
                    .import_d3d11_texture(&ModuleHostForeignD3D11Texture {
                        texture_handle: handle.as_raw_handle(),
                        pixel_format: &adopted_layout.pixel_format,
                        width: adopted_layout.width,
                        height: adopted_layout.height,
                    })
                    .map_err(|refusal| {
                        format!(
                            "the runtime did not adopt the {} Direct3D 11 texture the page was \
                             painted into: {refusal}",
                            adopted_layout.pixel_format
                        )
                    })
            })
            .map(Some)
    }
}
