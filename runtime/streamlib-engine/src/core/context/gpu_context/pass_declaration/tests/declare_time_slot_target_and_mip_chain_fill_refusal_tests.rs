// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A slot of a pass named twice, a target of more than one subresource and a
//! mip-chain fill its source and destination cannot run, each refused as the
//! pass is pushed, by name, leaving the list as it was.

use std::sync::Arc;

use super::super::{
    AccessUsage, ComputePass, DeclaredKernel, DeclaredResource, DeclaredResourceKind,
    DeclaredTextureDescriptor, HistoryView, KernelBindingInterface, KernelBindingKind,
    KernelInterface, PassDeclaration, PassDeclarationRefused, PassKind, PassList, PassStages,
    ResourceAccess, ResourceIndex, SubresourceRange,
};
use super::refusal_test_list::{a_list, refused, sampling_pass};
use super::{
    color_target_cleared, depth_attachment, depth_target_cleared, drawn_and_sampled,
    sampled_by_the_fragment_shader,
};
use crate::core::rhi::{IndexType, TextureFormat};

/// Declare on `list` a texture of three mip levels of two array layers.
fn declare_a_layered_chain(list: &mut PassList) -> ResourceIndex {
    list.declare_resource(
        "layered chain",
        DeclaredResource::Transient(DeclaredTextureDescriptor {
            mip_level_count: 3,
            array_layer_count: 2,
            ..drawn_and_sampled(64, 64, TextureFormat::Rgba8Unorm)
        }),
    )
}

/// A mip-chain fill `name` of `resource`, from `source` into `destination`.
fn mip_chain_fill(
    name: &str,
    resource: ResourceIndex,
    source: SubresourceRange,
    destination: SubresourceRange,
) -> PassDeclaration {
    PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::MipChainFill,
        accesses: vec![
            ResourceAccess::of(resource, AccessUsage::TransferSource, PassStages::TRANSFER)
                .of_subresources(source),
            ResourceAccess::of(
                resource,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            )
            .of_subresources(destination),
        ],
    }
}

#[test]
fn a_mip_chain_fill_from_more_than_one_level_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        mip_chain_fill(
            "fill from two levels",
            declared.chained,
            SubresourceRange {
                mip_levels: 0..2,
                array_layers: 0..1,
            },
            SubresourceRange::level_of_layer(2, 0),
        ),
    );
    match &refusal {
        PassDeclarationRefused::MipChainFillFromMoreThanOneLevel { source_levels, .. } => {
            assert_eq!(source_levels, "0..2");
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn a_mip_chain_fill_not_starting_at_the_level_after_its_source_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        mip_chain_fill(
            "fill skipping a level",
            declared.chained,
            SubresourceRange::level_of_layer(0, 0),
            SubresourceRange::level_of_layer(2, 0),
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::MipChainFillNotFromTheLevelBefore {
                source_level: 0,
                first_filled: 2,
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_mip_chain_fill_of_other_array_layers_is_refused() {
    let (mut list, _) = a_list();
    let layered = declare_a_layered_chain(&mut list);
    let refusal = refused(
        &mut list,
        mip_chain_fill(
            "fill layer 1 from layer 0",
            layered,
            SubresourceRange::level_of_layer(0, 0),
            SubresourceRange {
                mip_levels: 1..3,
                array_layers: 1..2,
            },
        ),
    );
    match &refusal {
        PassDeclarationRefused::MipChainFillOfOtherArrayLayers {
            source_layers,
            destination_layers,
            ..
        } => {
            assert_eq!(source_layers, "0..1");
            assert_eq!(destination_layers, "1..2");
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn a_mip_chain_fill_of_every_layer_from_its_first_level_is_accepted() {
    let (mut list, _) = a_list();
    let layered = declare_a_layered_chain(&mut list);
    list.push(mip_chain_fill(
        "fill both layers",
        layered,
        SubresourceRange {
            mip_levels: 0..1,
            array_layers: 0..2,
        },
        SubresourceRange {
            mip_levels: 1..3,
            array_layers: 0..2,
        },
    ))
    .expect("level 0 of both layers is read and levels 1 and 2 of both written");
}

#[test]
fn a_color_target_of_more_than_one_mip_level_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "drawing two levels",
            vec![
                color_target_cleared(declared.chained, 0).of_subresources(SubresourceRange {
                    mip_levels: 0..2,
                    array_layers: 0..1,
                }),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::TargetOfMoreThanOneSubresource {
                usage: AccessUsage::ColorTarget { location: 0 },
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_depth_target_of_more_than_one_array_layer_is_refused() {
    let (mut list, declared) = a_list();
    let layered_depth = list.declare_resource(
        "layered depth",
        DeclaredResource::Transient(DeclaredTextureDescriptor {
            array_layer_count: 2,
            ..depth_attachment(64, 64)
        }),
    );
    let refusal = refused(
        &mut list,
        sampling_pass(
            "depth of two layers",
            vec![
                color_target_cleared(declared.picture, 0),
                depth_target_cleared(layered_depth).of_subresources(SubresourceRange {
                    mip_levels: 0..1,
                    array_layers: 0..2,
                }),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::TargetOfMoreThanOneSubresource {
                usage: AccessUsage::DepthTarget,
                ..
            }
        ),
        "{refusal}"
    );
}

/// The slot `refusal` names, and the two accesses it names it in.
fn slot_named_twice(refusal: &PassDeclarationRefused) -> (&str, usize, usize) {
    match refusal {
        PassDeclarationRefused::OneSlotNamedTwice {
            slot,
            first,
            second,
            ..
        } => (slot.as_str(), *first, *second),
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn one_kernel_binding_element_given_two_resources_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two textures at one binding",
            vec![
                sampled_by_the_fragment_shader(declared.imported, 0),
                sampled_by_the_fragment_shader(declared.chained, 0),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert_eq!(
        slot_named_twice(&refusal),
        ("element 0 of its kernel's binding 0", 0, 1)
    );
}

/// A dispatch tracing rays through each of `scenes`, at the binding beside it.
fn tracing_pass(name: &str, scenes: &[(u32, ResourceIndex)]) -> PassDeclaration {
    PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Compute(ComputePass {
            kernel: DeclaredKernel {
                kernel_id: "trace".to_owned(),
                interface: Arc::new(KernelInterface {
                    bindings: [0, 1]
                        .map(|binding| KernelBindingInterface {
                            binding,
                            name: None,
                            kind: KernelBindingKind::AccelerationStructure,
                            count: 1,
                            stages: PassStages::COMPUTE_SHADER,
                        })
                        .to_vec(),
                }),
            },
            group_count: [1, 1, 1],
            push_constants: Vec::new(),
            uniform_buffers: Vec::new(),
        }),
        accesses: scenes
            .iter()
            .map(|(binding, scene)| {
                ResourceAccess::of(
                    *scene,
                    AccessUsage::AccelerationStructureTraced { binding: *binding },
                    PassStages::COMPUTE_SHADER,
                )
            })
            .collect(),
    }
}

#[test]
fn one_binding_given_two_scenes_to_trace_is_refused() {
    let (mut list, _) = a_list();
    let [street, square] = ["street", "square"].map(|name| {
        list.declare_resource(
            name,
            DeclaredResource::Imported(DeclaredResourceKind::AccelerationStructure),
        )
    });
    let refusal = refused(
        &mut list,
        tracing_pass("two scenes at one binding", &[(0, street), (0, square)]),
    );
    assert_eq!(
        slot_named_twice(&refusal),
        ("element 0 of its kernel's binding 0", 0, 1)
    );
    list.push(tracing_pass(
        "two scenes, a binding each",
        &[(0, street), (1, square)],
    ))
    .expect("each binding holds one scene");
}

#[test]
fn one_kernel_binding_element_given_two_levels_of_one_texture_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two levels at one binding",
            vec![
                sampled_by_the_fragment_shader(declared.chained, 0).of_subresources(
                    SubresourceRange {
                        mip_levels: 0..1,
                        array_layers: 0..1,
                    },
                ),
                sampled_by_the_fragment_shader(declared.chained, 0).of_subresources(
                    SubresourceRange {
                        mip_levels: 1..2,
                        array_layers: 0..1,
                    },
                ),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert_eq!(
        slot_named_twice(&refusal),
        ("element 0 of its kernel's binding 0", 0, 1)
    );
}

#[test]
fn one_kernel_binding_element_given_both_views_of_one_history_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "both frames at one binding",
            vec![
                sampled_by_the_fragment_shader(declared.history, 0)
                    .of_history(HistoryView::Current),
                sampled_by_the_fragment_shader(declared.history, 0)
                    .of_history(HistoryView::Previous),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert_eq!(
        slot_named_twice(&refusal),
        ("element 0 of its kernel's binding 0", 0, 1)
    );
}

#[test]
fn two_color_targets_at_one_location_are_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two pictures at location 0",
            vec![
                color_target_cleared(declared.picture, 0),
                color_target_cleared(declared.chained, 0),
            ],
        ),
    );
    assert_eq!(slot_named_twice(&refusal), ("color target 0", 0, 1));
}

#[test]
fn two_depth_targets_are_refused() {
    let (mut list, declared) = a_list();
    let second_depth = list.declare_resource(
        "second depth",
        DeclaredResource::Transient(depth_attachment(64, 64)),
    );
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two depths",
            vec![
                color_target_cleared(declared.picture, 0),
                depth_target_cleared(declared.depth),
                depth_target_cleared(second_depth),
            ],
        ),
    );
    assert_eq!(slot_named_twice(&refusal), ("the depth target", 1, 2));
}

#[test]
fn two_index_buffers_are_refused() {
    let (mut list, declared) = a_list();
    let index_buffer = ResourceAccess::of(
        declared.vertices,
        AccessUsage::IndexBuffer {
            byte_offset: 0,
            index_type: IndexType::Uint32,
        },
        PassStages::VERTEX_INPUT,
    );
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two index buffers",
            vec![
                index_buffer.clone(),
                index_buffer,
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert_eq!(slot_named_twice(&refusal), ("the index buffer", 0, 1));
}

#[test]
fn two_vertex_buffers_at_one_input_binding_are_refused() {
    let (mut list, declared) = a_list();
    let vertex_buffer_from = |byte_offset| {
        ResourceAccess::of(
            declared.vertices,
            AccessUsage::VertexBuffer {
                binding: 1,
                byte_offset,
            },
            PassStages::VERTEX_INPUT,
        )
    };
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two vertex buffers at binding 1",
            vec![
                vertex_buffer_from(0),
                vertex_buffer_from(256),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert_eq!(slot_named_twice(&refusal), ("vertex input binding 1", 0, 1));
}
