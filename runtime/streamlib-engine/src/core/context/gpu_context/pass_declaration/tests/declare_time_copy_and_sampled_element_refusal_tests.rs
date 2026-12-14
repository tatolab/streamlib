// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A copy between two declared textures of differing pixels, and a sampled
//! read past its binding's elements, each refused as the pass is pushed, by
//! name.

use std::sync::Arc;

use super::super::{
    AccessUsage, DeclaredKernel, DeclaredResource, DeclaredResourceKind, DeclaredTextureDescriptor,
    KernelBindingInterface, KernelBindingKind, KernelInterface, PassDeclarationRefused, PassList,
    PassStages, ResourceAccess, ResourceIndex, SubresourceRange,
};
use super::refusal_test_list::refused;
use super::{color_target_cleared, copy_pass, drawn_and_sampled, full_screen_raster_pass};
use crate::core::rhi::TextureFormat;

/// A transient texture of `descriptor`, declared on `list` as `name`.
fn transient(
    list: &mut PassList,
    name: &str,
    descriptor: DeclaredTextureDescriptor,
) -> ResourceIndex {
    list.declare_resource(name, DeclaredResource::Transient(descriptor))
}

#[test]
fn a_copy_between_two_textures_of_one_format_and_extent_is_accepted() {
    let mut list = PassList::default();
    let source = transient(
        &mut list,
        "source",
        drawn_and_sampled(64, 32, TextureFormat::Rgba8Unorm),
    );
    let destination = transient(
        &mut list,
        "destination",
        drawn_and_sampled(64, 32, TextureFormat::Rgba8Unorm),
    );
    list.push(copy_pass("copy", source, destination))
        .expect("one format and one extent");
}

#[test]
fn a_copy_into_another_format_is_refused() {
    let mut list = PassList::default();
    let source = transient(
        &mut list,
        "source",
        drawn_and_sampled(64, 32, TextureFormat::Rgba8Unorm),
    );
    let destination = transient(
        &mut list,
        "destination",
        drawn_and_sampled(64, 32, TextureFormat::Rgba16Float),
    );
    let refusal = refused(&mut list, copy_pass("converting copy", source, destination));
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::CopyIntoAnotherFormat {
                source_format: TextureFormat::Rgba8Unorm,
                destination_format: TextureFormat::Rgba16Float,
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_copy_into_another_extent_is_refused() {
    let mut list = PassList::default();
    let source = transient(
        &mut list,
        "source",
        drawn_and_sampled(64, 32, TextureFormat::Rgba8Unorm),
    );
    let destination = transient(
        &mut list,
        "destination",
        drawn_and_sampled(32, 32, TextureFormat::Rgba8Unorm),
    );
    let refusal = refused(&mut list, copy_pass("scaling copy", source, destination));
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::CopyIntoAnotherExtent {
                source_width: 64,
                destination_width: 32,
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_copy_compares_the_extent_of_the_level_each_side_names() {
    let mut list = PassList::default();
    let chained = transient(
        &mut list,
        "chained",
        DeclaredTextureDescriptor {
            mip_level_count: 2,
            ..drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm)
        },
    );
    let half = transient(
        &mut list,
        "half",
        drawn_and_sampled(32, 32, TextureFormat::Rgba8Unorm),
    );
    let mut copy = copy_pass("level 1 out", chained, half);
    copy.accesses[0].subresources = SubresourceRange::level_of_layer(1, 0);
    list.push(copy).expect("level 1 of a 64x64 chain is 32x32");
}

#[test]
fn a_copy_of_another_subresource_count_is_refused() {
    let mut list = PassList::default();
    let layered = DeclaredTextureDescriptor {
        array_layer_count: 2,
        ..drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm)
    };
    let source = transient(&mut list, "source", layered);
    let destination = transient(&mut list, "destination", layered);
    let mut copy = copy_pass("dropping a layer", source, destination);
    copy.accesses[0].subresources = SubresourceRange {
        mip_levels: 0..1,
        array_layers: 0..2,
    };
    let refusal = refused(&mut list, copy);
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::CopyIntoAnotherSubresourceCount {
                source_count: 2,
                destination_count: 1,
                ..
            }
        ),
        "{refusal}"
    );
}

/// An imported side has no shape to compare until it is bound, so the copy
/// is measured when it is lowered, not here.
#[test]
fn a_copy_with_an_imported_side_is_not_compared_as_it_is_pushed() {
    let mut list = PassList::default();
    let source = list.declare_resource(
        "camera frame",
        DeclaredResource::Imported(DeclaredResourceKind::Texture),
    );
    let destination = transient(
        &mut list,
        "destination",
        drawn_and_sampled(64, 64, TextureFormat::Rgba16Float),
    );
    list.push(copy_pass("copy in", source, destination))
        .expect("an imported side is measured when it is bound");
}

#[test]
fn a_sampled_read_past_its_bindings_elements_is_refused() {
    let mut list = PassList::default();
    let picture = transient(
        &mut list,
        "picture",
        drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm),
    );
    let card = transient(
        &mut list,
        "card",
        drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm),
    );
    let kernel = DeclaredKernel {
        kernel_id: "cards".to_owned(),
        interface: Arc::new(KernelInterface {
            bindings: vec![KernelBindingInterface {
                binding: 0,
                name: Some("card_textures".to_owned()),
                kind: KernelBindingKind::SampledTexture,
                stages: PassStages::FRAGMENT_SHADER,
                count: 4,
            }],
        }),
    };
    let reading_element = |element| {
        ResourceAccess::of(
            card,
            AccessUsage::SampledRead {
                binding: 0,
                element,
            },
            PassStages::FRAGMENT_SHADER,
        )
    };
    list.push(full_screen_raster_pass(
        "last card",
        kernel.clone(),
        vec![reading_element(3), color_target_cleared(picture, 0)],
    ))
    .expect("element 3 of four");
    let refusal = refused(
        &mut list,
        full_screen_raster_pass(
            "a fifth card",
            kernel,
            vec![reading_element(4), color_target_cleared(picture, 0)],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::SampledElementPastTheBinding {
                element: 4,
                count: 4,
                ..
            }
        ),
        "{refusal}"
    );
}
