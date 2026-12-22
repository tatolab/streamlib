// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The closing pass of a list that writes a texture the engine exports for
//! it: once every pass has written it, the texture is barriered into the
//! layout its readers read it in. A reader recorded before the list is
//! submitted then knows the layout it will find the texture in, and a reader
//! that samples it records no transition of its own.

use super::*;

/// The name the closing pass of a list's exports goes by.
const THE_EXPORTS_LEFT_FOR_THEIR_READERS: &str = "the exports left for their readers";

/// Each texture the engine exports for a list that a pass of the list writes,
/// left in the layout its readers read it in once every pass has run.
pub(crate) struct LoweredExportsLeftForTheirReaders {
    pub(crate) registrations: Vec<TextureRegistration>,
}

/// The layout a texture rests in for its readers: read only by a shader where
/// it can be sampled, else `GENERAL`, which a storage image is read in.
pub(crate) fn the_layout_a_texture_rests_in_for_its_readers(
    texture: &crate::core::rhi::Texture,
) -> VulkanLayout {
    if texture.supports_sampled_read() {
        VulkanLayout::SHADER_READ_ONLY_OPTIMAL
    } else {
        VulkanLayout::GENERAL
    }
}

impl PassListBoundForOneSubmission {
    /// Each texture the engine exports for the list that a pass of it writes,
    /// in the order the list first names it.
    fn exports_written(&self) -> Vec<TextureRegistration> {
        let mut written: Vec<ResourceIndex> = Vec::new();
        for access in self
            .list
            .passes()
            .iter()
            .flat_map(|pass| &pass.accesses)
            .filter(|access| access.history.is_none() && access.usage.writes())
        {
            if !written.contains(&access.resource) {
                written.push(access.resource);
            }
        }
        written
            .into_iter()
            .filter_map(|index| match self.bound(index).ok()?.as_ref() {
                ResourceBoundUnderItsSurfaceId {
                    surface_id,
                    resource: BoundResource::Texture(registration),
                } if matches!(
                    self.held_by_the_engine.get(surface_id),
                    Some(SurfaceHeldByTheEngine::Exported(_))
                ) =>
                {
                    Some(registration.clone())
                }
                _ => None,
            })
            .collect()
    }
}

/// The closing pass of `bound`'s list, which leaves each export it writes for
/// its readers; `None` for a list that writes no export.
pub(super) fn the_exports_left_for_their_readers(
    bound: &PassListBoundForOneSubmission,
) -> Option<LoweredPassNamed> {
    let registrations = bound.exports_written();
    (!registrations.is_empty()).then(|| LoweredPassNamed {
        name: THE_EXPORTS_LEFT_FOR_THEIR_READERS.to_owned(),
        pass: LoweredPass::ExportsLeftForTheirReaders(LoweredExportsLeftForTheirReaders {
            registrations,
        }),
        accesses: Vec::new(),
    })
}
