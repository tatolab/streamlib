// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures the browser host's page paints into, adopted once each and
//! found again as CEF paints into them in turn.

use std::collections::VecDeque;
#[cfg(unix)]
use std::fs::File;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

/// How many painted textures one tab keeps adopted; CEF paints a page into a
/// handful in turn, and one resized away is let go once past this.
pub const MOST_PAINTED_TEXTURES_ADOPTED_BY_ONE_TAB: usize = 8;

/// One texture the host handed over with `TexturePainted`.
pub(crate) struct PaintedTextureHandedOver {
    #[cfg(target_os = "macos")]
    pub(crate) painted_texture_number: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixel_format: String,
    pub(crate) allocation_byte_size: u64,
    pub(crate) plane_offsets_bytes: Vec<u64>,
    pub(crate) plane_strides_bytes: Vec<u64>,
    pub(crate) drm_format_modifier: u64,
    #[cfg(windows)]
    pub(crate) shared_texture_number: u64,
    #[cfg(windows)]
    pub(crate) shared_texture_handle: std::os::windows::io::OwnedHandle,
}

impl PaintedTextureHandedOver {
    /// Its layout in the buffer `painted_texture_identity` names.
    pub(crate) fn layout_in(
        &self,
        painted_texture_identity: PaintedTextureIdentity,
    ) -> PaintedTextureLayout {
        PaintedTextureLayout {
            painted_texture_identity,
            width: self.width,
            height: self.height,
            pixel_format: self.pixel_format.clone(),
            allocation_byte_size: self.allocation_byte_size,
            plane_offsets_bytes: self.plane_offsets_bytes.clone(),
            plane_strides_bytes: self.plane_strides_bytes.clone(),
            drm_format_modifier: self.drm_format_modifier,
        }
    }
}

/// The DMA-BUF a painted texture lives in, as `fstat` names it: each handover
/// hands a new descriptor, and the buffer behind it stays the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaintedTextureDmaBufIdentity {
    pub device: u64,
    pub inode: u64,
}

#[cfg(unix)]
impl PaintedTextureDmaBufIdentity {
    /// The buffer behind `dma_buf`, by its device and inode.
    pub fn of(dma_buf: &File) -> std::io::Result<Self> {
        let metadata = dma_buf.metadata()?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    /// The one DMA-BUF every plane of a painted texture lives in; the runtime
    /// adopts a texture from one descriptor.
    #[cfg(target_os = "linux")]
    pub fn of_every_plane(plane_dma_bufs: &[File]) -> Result<Self, String> {
        let mut identities = plane_dma_bufs.iter().map(|plane_dma_buf| {
            Self::of(plane_dma_buf)
                .map_err(|failure| format!("a painted texture's plane cannot be read: {failure}"))
        });
        let Some(first_identity) = identities.next().transpose()? else {
            return Err("a painted texture was handed over with no plane".to_string());
        };
        for identity in identities {
            if identity? != first_identity {
                return Err(
                    "the page painted a texture whose planes live in separate DMA-BUFs".to_string(),
                );
            }
        }
        Ok(first_identity)
    }
}

/// The buffer a painted texture lives in, found again on every handover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintedTextureIdentity {
    DmaBuf(PaintedTextureDmaBufIdentity),
    /// The system-wide id `IOSurfaceGetID` names the surface by.
    IOSurface {
        iosurface_id: u32,
    },
    /// The host's number of the shared Direct3D 11 texture it copied the paint
    /// into, unique within the tab.
    SharedD3D11Texture {
        shared_texture_number: u64,
    },
}

/// Where a painted texture's pixels sit in the buffer it lives in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaintedTextureLayout {
    pub painted_texture_identity: PaintedTextureIdentity,
    pub width: u32,
    pub height: u32,
    pub pixel_format: String,
    pub allocation_byte_size: u64,
    pub plane_offsets_bytes: Vec<u64>,
    pub plane_strides_bytes: Vec<u64>,
    pub drm_format_modifier: u64,
}

/// One painted texture as the node adopted it, held with the DMA-BUF,
/// IOSurface or texture handle it was adopted from, which outlives the adopted surface.
struct PaintedTextureAdoptedByTheNode<AdoptedSurface, AdoptedFrom> {
    adopted_surface: AdoptedSurface,
    _adopted_from: AdoptedFrom,
}

/// The painted textures one tab connection adopted, oldest first.
pub struct PaintedTexturesAdoptedByTheNode<AdoptedSurface, AdoptedFrom> {
    adopted: VecDeque<(
        PaintedTextureLayout,
        PaintedTextureAdoptedByTheNode<AdoptedSurface, AdoptedFrom>,
    )>,
}

impl<AdoptedSurface, AdoptedFrom> Default
    for PaintedTexturesAdoptedByTheNode<AdoptedSurface, AdoptedFrom>
{
    fn default() -> Self {
        Self {
            adopted: VecDeque::new(),
        }
    }
}

impl<AdoptedSurface, AdoptedFrom> PaintedTexturesAdoptedByTheNode<AdoptedSurface, AdoptedFrom> {
    /// The surface adopted for `layout`, adopting `adopted_from` through
    /// `adopt` the first time the layout is seen; past the bound the oldest
    /// is let go.
    pub fn adopted_or_adopt<Refusal>(
        &mut self,
        layout: PaintedTextureLayout,
        adopted_from: AdoptedFrom,
        adopt: impl FnOnce(&AdoptedFrom) -> Result<AdoptedSurface, Refusal>,
    ) -> Result<&AdoptedSurface, Refusal> {
        let index = match self
            .adopted
            .iter()
            .position(|(adopted_layout, _)| *adopted_layout == layout)
        {
            Some(index) => index,
            None => {
                let adopted_surface = adopt(&adopted_from)?;
                if self.adopted.len() == MOST_PAINTED_TEXTURES_ADOPTED_BY_ONE_TAB {
                    self.adopted.pop_front();
                }
                self.adopted.push_back((
                    layout,
                    PaintedTextureAdoptedByTheNode {
                        adopted_surface,
                        _adopted_from: adopted_from,
                    },
                ));
                self.adopted.len() - 1
            }
        };
        Ok(&self.adopted[index].1.adopted_surface)
    }

    /// How many painted textures are adopted now.
    pub fn adopted_count(&self) -> usize {
        self.adopted.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_of(inode: u64) -> PaintedTextureLayout {
        PaintedTextureLayout {
            painted_texture_identity: PaintedTextureIdentity::DmaBuf(
                PaintedTextureDmaBufIdentity { device: 1, inode },
            ),
            width: 2,
            height: 1,
            pixel_format: "bgra32".to_string(),
            allocation_byte_size: 8,
            plane_offsets_bytes: vec![0],
            plane_strides_bytes: vec![8],
            drm_format_modifier: 0,
        }
    }

    /// What a texture is adopted from: a DMA-BUF, an IOSurface or a handle.
    struct AdoptedFromAStandIn;

    #[test]
    fn a_texture_painted_into_again_is_adopted_once() {
        let mut adopted = PaintedTexturesAdoptedByTheNode::default();
        let mut adoptions = 0;
        for _ in 0..3 {
            let surface = adopted
                .adopted_or_adopt(layout_of(7), AdoptedFromAStandIn, |_| {
                    adoptions += 1;
                    Ok::<_, String>(70)
                })
                .unwrap();
            assert_eq!(*surface, 70);
        }
        assert_eq!(adoptions, 1);
        assert_eq!(adopted.adopted_count(), 1);
    }

    #[test]
    fn the_same_buffer_in_another_layout_is_adopted_again() {
        let mut adopted = PaintedTexturesAdoptedByTheNode::default();
        adopted
            .adopted_or_adopt(layout_of(7), AdoptedFromAStandIn, |_| Ok::<_, String>(1))
            .unwrap();
        let mut resized = layout_of(7);
        resized.width = 4;
        resized.plane_strides_bytes = vec![16];
        let surface = adopted
            .adopted_or_adopt(resized, AdoptedFromAStandIn, |_| Ok::<_, String>(2))
            .unwrap();
        assert_eq!(*surface, 2);
    }

    #[test]
    fn past_the_bound_the_oldest_adoption_is_let_go() {
        let mut adopted = PaintedTexturesAdoptedByTheNode::default();
        for inode in 0..=MOST_PAINTED_TEXTURES_ADOPTED_BY_ONE_TAB as u64 {
            adopted
                .adopted_or_adopt(layout_of(inode), AdoptedFromAStandIn, |_| {
                    Ok::<_, String>(inode)
                })
                .unwrap();
        }
        assert_eq!(
            adopted.adopted_count(),
            MOST_PAINTED_TEXTURES_ADOPTED_BY_ONE_TAB
        );
        let mut adopted_again = false;
        adopted
            .adopted_or_adopt(layout_of(0), AdoptedFromAStandIn, |_| {
                adopted_again = true;
                Ok::<_, String>(0)
            })
            .unwrap();
        assert!(adopted_again);
    }

    #[test]
    fn a_refused_adoption_is_not_kept() {
        let mut adopted = PaintedTexturesAdoptedByTheNode::<u32, AdoptedFromAStandIn>::default();
        let refused = adopted.adopted_or_adopt(layout_of(7), AdoptedFromAStandIn, |_| {
            Err("only the linear modifier".to_string())
        });
        assert_eq!(refused.err().as_deref(), Some("only the linear modifier"));
        assert_eq!(adopted.adopted_count(), 0);
    }

    #[test]
    fn an_iosurface_and_a_dma_buf_are_never_the_same_texture() {
        let mut adopted = PaintedTexturesAdoptedByTheNode::default();
        adopted
            .adopted_or_adopt(layout_of(7), AdoptedFromAStandIn, |_| Ok::<_, String>(1))
            .unwrap();
        let iosurface_layout = PaintedTextureLayout {
            painted_texture_identity: PaintedTextureIdentity::IOSurface { iosurface_id: 7 },
            ..layout_of(7)
        };
        let surface = adopted
            .adopted_or_adopt(iosurface_layout, AdoptedFromAStandIn, |_| {
                Ok::<_, String>(2)
            })
            .unwrap();
        assert_eq!(*surface, 2);
        assert_eq!(adopted.adopted_count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_dma_buf_is_named_by_the_file_behind_its_descriptor() {
        let file = File::open("/dev/null").unwrap();
        let duplicate = file.try_clone().unwrap();
        assert_eq!(
            PaintedTextureDmaBufIdentity::of(&file).unwrap(),
            PaintedTextureDmaBufIdentity::of(&duplicate).unwrap()
        );
    }
}
