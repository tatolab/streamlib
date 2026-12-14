// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The list every refusal test pushes onto, and the push each refusal is
//! checked by.

use super::super::{
    DeclaredResource, DeclaredResourceKind, DeclaredTextureDescriptor, PassDeclaration,
    PassDeclarationRefused, PassList, ResourceAccess, ResourceIndex,
};
use super::{
    depth_attachment, drawn_and_sampled, full_screen_raster_pass,
    kernel_sampling_in_its_fragment_shader,
};
use crate::core::rhi::TextureFormat;

/// The resources every refusal test's list declares.
pub(super) struct ResourcesOfTheRefusalTestList {
    pub(super) picture: ResourceIndex,
    pub(super) imported: ResourceIndex,
    pub(super) history: ResourceIndex,
    pub(super) vertices: ResourceIndex,
    pub(super) chained: ResourceIndex,
    pub(super) depth: ResourceIndex,
}

/// A list of no passes over a texture of each class, a geometry buffer, a
/// texture of three mip levels and a depth texture.
pub(super) fn a_list() -> (PassList, ResourcesOfTheRefusalTestList) {
    let mut list = PassList::default();
    let declared = ResourcesOfTheRefusalTestList {
        picture: list.declare_resource(
            "picture",
            DeclaredResource::Transient(drawn_and_sampled(64, 64, TextureFormat::Rgba16Float)),
        ),
        imported: list.declare_resource(
            "camera frame",
            DeclaredResource::Imported(DeclaredResourceKind::Texture),
        ),
        history: list.declare_resource(
            "history",
            DeclaredResource::TemporalHistory(drawn_and_sampled(
                64,
                64,
                TextureFormat::Rgba16Float,
            )),
        ),
        vertices: list.declare_resource(
            "vertices",
            DeclaredResource::Imported(DeclaredResourceKind::GeometryBuffer),
        ),
        chained: list.declare_resource(
            "chained",
            DeclaredResource::Transient(DeclaredTextureDescriptor {
                mip_level_count: 3,
                ..drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm)
            }),
        ),
        depth: list.declare_resource(
            "depth",
            DeclaredResource::Transient(depth_attachment(64, 64)),
        ),
    };
    (list, declared)
}

/// A pass `name` of a kernel sampling bindings 0 and 1 in its fragment
/// shader, with `accesses`.
pub(super) fn sampling_pass(name: &str, accesses: Vec<ResourceAccess>) -> PassDeclaration {
    full_screen_raster_pass(
        name,
        kernel_sampling_in_its_fragment_shader("sampling", 0..2),
        accesses,
    )
}

/// Push `pass` onto `list`, which must refuse it, leaving no pass pushed and
/// naming the pass; answer the refusal.
pub(super) fn refused(list: &mut PassList, pass: PassDeclaration) -> PassDeclarationRefused {
    let passes_before = list.passes().len();
    let name = pass.name.clone();
    let refusal = list
        .push(pass)
        .expect_err("the pass must be refused as it is pushed");
    assert_eq!(
        list.passes().len(),
        passes_before,
        "a refused pass is not added"
    );
    assert!(
        refusal.to_string().contains(&format!("{name:?}")),
        "the refusal names the pass: {refusal}"
    );
    refusal
}
