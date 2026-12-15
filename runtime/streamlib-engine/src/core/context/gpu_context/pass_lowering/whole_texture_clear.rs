// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A clear of a whole texture, lowered.

use super::super::pass_declaration::{AccessUsage, ClearValue, ResourceAccess};
use super::{BoundResource, PassListBoundForOneSubmission};
use crate::core::context::texture_pools_and_rings::texture_registration::TextureRegistration;
use crate::core::error::{Error, Result};
use crate::vulkan::rhi::WholeTextureClearedTo;

/// A clear lowered: every level and layer of the texture bound under
/// `surface_id` cleared to `value`.
pub(crate) struct LoweredClear {
    pub(crate) surface_id: String,
    pub(crate) registration: TextureRegistration,
    pub(crate) value: WholeTextureClearedTo,
}

/// The clear to `value` `accesses` name: one transfer destination, a
/// texture; refused for any other access and for a resource that is no
/// texture.
pub(super) fn lower_a_clear(
    bound: &PassListBoundForOneSubmission,
    value: ClearValue,
    accesses: &[ResourceAccess],
) -> Result<LoweredClear> {
    let [destination] = accesses else {
        return Err(Error::GpuError(format!(
            "a clear names {} accesses; it clears the one texture it names as its transfer \
             destination",
            accesses.len()
        )));
    };
    if destination.usage != AccessUsage::TransferDestination {
        return Err(Error::GpuError(
            "a clear names its texture as other than its transfer destination".to_string(),
        ));
    }
    let (surface_id, resource) = bound.bound_of_the_access(destination)?;
    let BoundResource::Texture(registration) = resource else {
        return Err(Error::GpuError(format!(
            "surface {surface_id} is no texture, so a clear has nothing to clear"
        )));
    };
    Ok(LoweredClear {
        surface_id: surface_id.clone(),
        registration: registration.clone(),
        value: value.into(),
    })
}

impl From<ClearValue> for WholeTextureClearedTo {
    fn from(value: ClearValue) -> Self {
        match value {
            ClearValue::Color(color) => Self::Color(color),
            ClearValue::Depth(depth) => Self::Depth(depth),
        }
    }
}
