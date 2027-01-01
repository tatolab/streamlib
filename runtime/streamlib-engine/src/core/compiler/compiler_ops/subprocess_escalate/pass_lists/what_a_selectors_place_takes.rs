// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the binding or target a selector chooses for takes, and why it does
//! not take a resource.

use super::resources_of_a_list::ResourceKnownAtDeclaration;
use crate::core::rhi::{SurfaceBoundKernelBindingKind, TextureFormat, TextureUsages};

/// How the binding or target a resource is checked against names it: as a
/// candidate of the selector choosing for it, or as the resource it binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HowThePlaceNamesIt {
    AsASelectorsCandidate,
    AsTheResourceItBinds,
}

impl HowThePlaceNamesIt {
    /// How a refusal names the place from the resource it names.
    fn relative_clause(self) -> &'static str {
        match self {
            Self::AsASelectorsCandidate => "it chooses for",
            Self::AsTheResourceItBinds => "it is bound to",
        }
    }
}

/// What the binding or target a selector chooses for takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum WhatASelectorsPlaceTakes {
    SampledTexture,
    StorageImage,
    StorageBuffer,
    AccelerationStructure,
    ColorTarget(TextureFormat),
    DepthTarget(Option<TextureFormat>),
}

impl WhatASelectorsPlaceTakes {
    /// What a binding of `kind` takes.
    pub(in super::super) fn of_a_binding(kind: SurfaceBoundKernelBindingKind) -> Self {
        match kind {
            SurfaceBoundKernelBindingKind::SampledTexture => Self::SampledTexture,
            SurfaceBoundKernelBindingKind::StorageImage => Self::StorageImage,
            SurfaceBoundKernelBindingKind::StorageBuffer => Self::StorageBuffer,
            SurfaceBoundKernelBindingKind::AccelerationStructure => Self::AccelerationStructure,
        }
    }

    /// Why this place does not take a resource `known` to be what it is,
    /// the place named from the resource as `how_named` names it; `None`
    /// where it takes it. A storage buffer binds only a tensor storage
    /// buffer the graph holds, which neither a texture nor a pixel buffer
    /// is, an acceleration structure binding none of the three, and every
    /// other place takes a texture.
    pub(super) fn why_it_does_not_take(
        self,
        known: &ResourceKnownAtDeclaration,
        how_named: HowThePlaceNamesIt,
    ) -> Option<String> {
        let relative_clause = how_named.relative_clause();
        if matches!(self, Self::AccelerationStructure) {
            let what_it_is = match known {
                ResourceKnownAtDeclaration::Texture { .. } => "a texture",
                ResourceKnownAtDeclaration::PixelBuffer { .. } => "a pixel buffer",
                ResourceKnownAtDeclaration::StorageBuffer(_) => "a storage buffer",
            };
            return Some(format!(
                "is {what_it_is}, and the acceleration structure {relative_clause} takes only a \
                 top-level acceleration structure"
            ));
        }
        let takes_a_storage_buffer = matches!(self, Self::StorageBuffer);
        let (format, usage) = match known {
            ResourceKnownAtDeclaration::Texture { format, usage } => (*format, *usage),
            ResourceKnownAtDeclaration::PixelBuffer { .. } if takes_a_storage_buffer => {
                return Some(format!(
                    "is a pixel buffer, and the storage buffer {relative_clause} binds only a \
                     tensor storage buffer the graph holds"
                ));
            }
            ResourceKnownAtDeclaration::StorageBuffer(_) if takes_a_storage_buffer => return None,
            ResourceKnownAtDeclaration::PixelBuffer { .. } => {
                return Some(self.taking_a_texture("a pixel buffer", relative_clause));
            }
            ResourceKnownAtDeclaration::StorageBuffer(layout) => {
                return Some(self.taking_a_texture(
                    &format!("a {} storage buffer", layout.element_type()),
                    relative_clause,
                ));
            }
        };
        let format_named = format.wire_name();
        match self {
            Self::SampledTexture if !usage.contains(TextureUsages::TEXTURE_BINDING) => {
                Some(format!(
                    "is a {format_named} texture not created to be sampled, which the sampled binding {relative_clause} samples"
                ))
            }
            Self::StorageImage if !usage.contains(TextureUsages::STORAGE_BINDING) => Some(format!(
                "is a {format_named} texture not created to be stored to, which the storage image {relative_clause} stores to"
            )),
            Self::StorageBuffer => Some(format!(
                "is a {format_named} texture, and the storage buffer {relative_clause} takes a buffer"
            )),
            Self::ColorTarget(target_format)
                if target_format != format || !usage.contains(TextureUsages::RENDER_ATTACHMENT) =>
            {
                Some(format!(
                    "is a {format_named} texture{}, and the color target {relative_clause} draws {}",
                    if usage.contains(TextureUsages::RENDER_ATTACHMENT) {
                        ""
                    } else {
                        " not created to be drawn into"
                    },
                    target_format.wire_name()
                ))
            }
            Self::DepthTarget(depth_format)
                if depth_format != Some(format)
                    || !usage.contains(TextureUsages::DEPTH_ATTACHMENT) =>
            {
                Some(format!(
                    "is a {format_named} texture{}, and the depth target {relative_clause} draws {}",
                    if usage.contains(TextureUsages::DEPTH_ATTACHMENT) {
                        ""
                    } else {
                        " not created to be drawn into as a depth attachment"
                    },
                    depth_format.map_or("no depth", |format| format.wire_name())
                ))
            }
            Self::SampledTexture
            | Self::StorageImage
            | Self::AccelerationStructure
            | Self::ColorTarget(_)
            | Self::DepthTarget(_) => None,
        }
    }

    /// Why this place, which takes a texture, does not take `what_it_is`, as
    /// `relative_clause` names the place from it.
    fn taking_a_texture(self, what_it_is: &str, relative_clause: &str) -> String {
        format!(
            "is {what_it_is}, and the {} {relative_clause} takes a texture",
            self.named()
        )
    }

    /// How a refusal names this place.
    fn named(self) -> &'static str {
        match self {
            Self::SampledTexture => "sampled binding",
            Self::StorageImage => "storage image",
            Self::StorageBuffer => "storage buffer",
            Self::AccelerationStructure => "acceleration structure",
            Self::ColorTarget(_) => "color target",
            Self::DepthTarget(_) => "depth target",
        }
    }
}
