// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Each mistake a pass is refused for as it is pushed, by name, leaving the
//! list as it was.

use std::sync::Arc;

use super::super::{
    AccessUsage, ClearValue, ComputePass, DeclaredKernel, DeclaredResource, DeclaredResourceKind,
    HistoryView, KernelBindingInterface, KernelBindingKind, KernelInterface, LoadOp,
    PassDeclaration, PassDeclarationRefused, PassKind, PassStages, ResourceAccess, ResourceIndex,
    StorageAccess, StoreOp, SubresourceRange,
};
use super::refusal_test_list::{a_list, refused, sampling_pass};
use super::{
    color_target_cleared, copy_pass, depth_target_cleared, sampled_by_the_fragment_shader,
};
use crate::core::rhi::IndexType;
use crate::core::rhi::{GraphicsBindingKind, GraphicsBindingSpec, GraphicsShaderStageFlags};

#[test]
fn a_resource_outside_the_table_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "past the table",
            vec![
                sampled_by_the_fragment_shader(ResourceIndex::new(99), 0),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::ResourceOutsideTheTable {
                table_length: 6,
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_pass_reading_what_it_writes_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "feedback",
            vec![
                sampled_by_the_fragment_shader(declared.picture, 0),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::ReadAndWriteOfOneSubresource {
                reading: 0,
                writing: 1,
                ..
            }
        ),
        "{refusal}"
    );
    assert!(refusal.to_string().contains("\"picture\""), "{refusal}");
}

#[test]
fn a_pass_writing_one_subresource_twice_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "two outputs in one",
            vec![
                color_target_cleared(declared.picture, 0),
                color_target_cleared(declared.picture, 1),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::TwoWritesOfOneSubresource { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn reading_one_mip_level_while_drawing_another_is_accepted() {
    let (mut list, declared) = a_list();
    list.push(sampling_pass(
        "downsample",
        vec![
            sampled_by_the_fragment_shader(declared.chained, 0)
                .of_subresources(SubresourceRange::level_of_layer(0, 0)),
            color_target_cleared(declared.chained, 0)
                .of_subresources(SubresourceRange::level_of_layer(1, 0)),
        ],
    ))
    .expect("level 0 read and level 1 drawn are two subresources");
}

#[test]
fn two_reads_of_one_subresource_are_accepted() {
    let (mut list, declared) = a_list();
    list.push(sampling_pass(
        "twice bound",
        vec![
            sampled_by_the_fragment_shader(declared.imported, 0),
            sampled_by_the_fragment_shader(declared.imported, 1),
            color_target_cleared(declared.picture, 0),
        ],
    ))
    .expect("one texture bound at two bindings is read twice");
}

#[test]
fn an_access_in_no_stage_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "stageless",
            vec![ResourceAccess::of(
                declared.imported,
                AccessUsage::SampledRead {
                    binding: 0,
                    element: 0,
                },
                PassStages::NONE,
            )],
        ),
    );
    assert!(
        matches!(refusal, PassDeclarationRefused::AccessInNoStage { .. }),
        "{refusal}"
    );
}

#[test]
fn a_stage_its_pass_kind_never_runs_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "computing in a draw",
            vec![ResourceAccess::of(
                declared.imported,
                AccessUsage::SampledRead {
                    binding: 0,
                    element: 0,
                },
                PassStages::COMPUTE_SHADER,
            )],
        ),
    );
    match &refusal {
        PassDeclarationRefused::StageOutsideThePassKind {
            stages, pass_kind, ..
        } => {
            assert_eq!(*stages, PassStages::COMPUTE_SHADER);
            assert!(
                refusal.to_string().contains("the compute shader stage"),
                "{refusal}"
            );
            assert_eq!(*pass_kind, "a raster pass");
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn a_stage_its_usage_never_happens_in_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "target in the fragment shader",
            vec![ResourceAccess {
                stages: PassStages::FRAGMENT_SHADER,
                ..color_target_cleared(declared.picture, 0)
            }],
        ),
    );
    assert!(
        matches!(refusal, PassDeclarationRefused::StageOutsideTheUsage { .. }),
        "{refusal}"
    );
}

#[test]
fn a_stage_outside_the_kernels_binding_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "read in the vertex shader",
            vec![
                ResourceAccess::of(
                    declared.imported,
                    AccessUsage::SampledRead {
                        binding: 0,
                        element: 0,
                    },
                    PassStages::VERTEX_SHADER | PassStages::FRAGMENT_SHADER,
                ),
                color_target_cleared(declared.picture, 0),
            ],
        ),
    );
    match &refusal {
        PassDeclarationRefused::StageOutsideTheKernelsBinding {
            stages,
            declared_stages,
            ..
        } => {
            assert_eq!(*stages, PassStages::VERTEX_SHADER);
            assert_eq!(*declared_stages, PassStages::FRAGMENT_SHADER);
            assert!(
                refusal
                    .to_string()
                    .contains("only in the fragment shader stage"),
                "{refusal}"
            );
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn a_binding_the_kernel_does_not_declare_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "undeclared binding",
            vec![sampled_by_the_fragment_shader(declared.imported, 7)],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::BindingTheKernelDoesNotDeclare { binding: 7, .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_binding_of_another_kind_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "storage through a sampler",
            vec![ResourceAccess::of(
                declared.picture,
                AccessUsage::StorageImage {
                    binding: 0,
                    access: StorageAccess::Write,
                },
                PassStages::FRAGMENT_SHADER,
            )],
        ),
    );
    assert!(
        matches!(refusal, PassDeclarationRefused::BindingOfAnotherKind { .. }),
        "{refusal}"
    );
}

#[test]
fn a_history_view_of_a_resource_with_no_history_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "the frame before of a transient",
            vec![
                sampled_by_the_fragment_shader(declared.picture, 0)
                    .of_history(HistoryView::Previous),
            ],
        ),
    );
    match &refusal {
        PassDeclarationRefused::HistoryViewOfAResourceWithNoHistory { view, class, .. } => {
            assert_eq!(*view, "previous");
            assert_eq!(*class, "transient");
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn temporal_history_named_with_no_view_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "history with no view",
            vec![sampled_by_the_fragment_shader(declared.history, 0)],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::TemporalHistoryWithNoView { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_write_of_the_previous_frames_history_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "rewriting the frame before",
            vec![color_target_cleared(declared.history, 0).of_history(HistoryView::Previous)],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::WriteOfThePreviousFramesHistory { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_usage_of_a_resource_of_another_kind_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "a geometry buffer sampled",
            vec![sampled_by_the_fragment_shader(declared.vertices, 0)],
        ),
    );
    match &refusal {
        PassDeclarationRefused::UsageOfAResourceOfAnotherKind { kind, .. } => {
            assert_eq!(*kind, "a geometry buffer");
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn an_access_naming_no_subresource_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "no level",
            vec![
                sampled_by_the_fragment_shader(declared.imported, 0).of_subresources(
                    SubresourceRange {
                        mip_levels: 0..0,
                        array_layers: 0..1,
                    },
                ),
            ],
        ),
    );
    assert!(
        matches!(refusal, PassDeclarationRefused::NoSubresource { .. }),
        "{refusal}"
    );
}

#[test]
fn a_subresource_past_the_texture_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "level past the chain",
            vec![
                sampled_by_the_fragment_shader(declared.chained, 0)
                    .of_subresources(SubresourceRange::level_of_layer(3, 0)),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::SubresourcePastTheTexture {
                mip_levels: 3,
                array_layers: 1,
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_subresource_of_a_buffer_past_its_one_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "a buffer's second level",
            vec![
                ResourceAccess::of(
                    declared.vertices,
                    AccessUsage::VertexBuffer {
                        binding: 0,
                        byte_offset: 0,
                    },
                    PassStages::VERTEX_INPUT,
                )
                .of_subresources(SubresourceRange::level_of_layer(1, 0)),
            ],
        ),
    );
    assert!(
        matches!(refusal, PassDeclarationRefused::SubresourceOfABuffer { .. }),
        "{refusal}"
    );
}

#[test]
fn a_load_or_store_op_of_a_read_is_refused() {
    let (mut list, declared) = a_list();
    for (load, store) in [(Some(LoadOp::Load), None), (None, Some(StoreOp::Store))] {
        let refusal = refused(
            &mut list,
            sampling_pass(
                "a loaded read",
                vec![ResourceAccess {
                    load,
                    store,
                    ..sampled_by_the_fragment_shader(declared.imported, 0)
                }],
            ),
        );
        assert!(
            matches!(refusal, PassDeclarationRefused::LoadOrStoreOpOfARead { .. }),
            "{refusal}"
        );
    }
}

#[test]
fn a_load_or_store_op_of_a_write_that_is_no_target_is_refused() {
    let (mut list, declared) = a_list();
    let mut copy = copy_pass("discarded copy", declared.imported, declared.picture);
    copy.accesses[1].store = Some(StoreOp::Discard);
    let refusal = refused(&mut list, copy);
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::LoadOrStoreOpOfANonTarget { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_target_with_no_load_or_store_op_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "unstored target",
            vec![ResourceAccess {
                store: None,
                ..color_target_cleared(declared.picture, 0)
            }],
        ),
    );
    match &refusal {
        PassDeclarationRefused::TargetWithNoLoadOrStoreOp { missing, .. } => {
            assert_eq!(*missing, "store");
        }
        other => panic!("refused for another reason: {other}"),
    }
}

#[test]
fn a_clear_value_of_another_target_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        sampling_pass(
            "depth cleared to a color",
            vec![ResourceAccess {
                load: Some(LoadOp::Clear(ClearValue::Color([0.0; 4]))),
                ..depth_target_cleared(declared.depth)
            }],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::ClearValueOfAnotherTarget { given: "color", .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_depth_only_tested_that_is_not_kept_or_is_sampled_too_is_refused() {
    let (mut list, declared) = a_list();
    let tested = |load, store| ResourceAccess {
        store: Some(store),
        ..ResourceAccess::target(declared.depth, AccessUsage::DepthTargetOnlyTested, load)
    };
    for (load, store) in [
        (LoadOp::Clear(ClearValue::Depth(1.0)), StoreOp::Store),
        (LoadOp::DontCare, StoreOp::Store),
        (LoadOp::Load, StoreOp::Discard),
    ] {
        let refusal = refused(
            &mut list,
            sampling_pass("tested, not kept", vec![tested(load, store)]),
        );
        assert!(
            matches!(
                refusal,
                PassDeclarationRefused::DepthOnlyTestedAndNotKept { .. }
            ),
            "{refusal}"
        );
    }
    let refusal = refused(
        &mut list,
        sampling_pass(
            "tested and sampled",
            vec![
                sampled_by_the_fragment_shader(declared.depth, 0),
                tested(LoadOp::Load, StoreOp::Store),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::ReadAndWriteOfOneSubresource { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_copy_without_one_source_and_one_destination_is_refused() {
    let (mut list, declared) = a_list();
    let mut copy = copy_pass("copy of two", declared.imported, declared.picture);
    copy.accesses.push(ResourceAccess::of(
        declared.chained,
        AccessUsage::TransferSource,
        PassStages::TRANSFER,
    ));
    let refusal = refused(&mut list, copy);
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::NotOneSourceAndOneDestination {
                sources: 2,
                destinations: 1,
                ..
            }
        ),
        "{refusal}"
    );
}

#[test]
fn a_mip_chain_fill_across_two_resources_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        PassDeclaration {
            kind: PassKind::MipChainFill,
            ..copy_pass("fill from another", declared.picture, declared.chained)
        },
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::MipChainFillAcrossTwoResources { .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_mip_chain_fill_from_its_first_level_is_accepted() {
    let (mut list, declared) = a_list();
    list.push(PassDeclaration {
        name: "fill".to_owned(),
        kind: PassKind::MipChainFill,
        accesses: vec![
            ResourceAccess::of(
                declared.chained,
                AccessUsage::TransferSource,
                PassStages::TRANSFER,
            ),
            ResourceAccess::of(
                declared.chained,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            )
            .of_subresources(SubresourceRange {
                mip_levels: 1..3,
                array_layers: 0..1,
            }),
        ],
    })
    .expect("level 0 is read and levels 1 and 2 written");
}

#[test]
fn a_compute_pass_names_its_bindings_in_its_compute_shader() {
    let (mut list, declared) = a_list();
    let kernel = DeclaredKernel {
        kernel_id: "brighten".to_owned(),
        interface: Arc::new(KernelInterface {
            bindings: vec![KernelBindingInterface {
                binding: 0,
                name: Some("picture".to_owned()),
                kind: KernelBindingKind::StorageImage,
                stages: PassStages::COMPUTE_SHADER,
                count: 1,
            }],
        }),
    };
    list.push(PassDeclaration {
        name: "brighten".to_owned(),
        kind: PassKind::Compute(ComputePass {
            kernel,
            group_count: [8, 8, 1],
            push_constants: Vec::new(),
            uniform_buffers: Vec::new(),
            acceleration_structures: Vec::new(),
        }),
        accesses: vec![ResourceAccess::of(
            declared.picture,
            AccessUsage::StorageImage {
                binding: 0,
                access: StorageAccess::ReadWrite,
            },
            PassStages::COMPUTE_SHADER,
        )],
    })
    .expect("one storage image read and written by one access");
}

#[test]
fn an_index_buffer_is_pulled_by_vertex_input_alone() {
    let (mut list, declared) = a_list();
    list.push(sampling_pass(
        "indexed",
        vec![
            ResourceAccess::of(
                declared.vertices,
                AccessUsage::IndexBuffer {
                    byte_offset: 0,
                    index_type: IndexType::Uint32,
                },
                PassStages::VERTEX_INPUT,
            ),
            color_target_cleared(declared.picture, 0),
            depth_target_cleared(declared.depth),
        ],
    ))
    .expect("an index buffer pulled, a color and a depth target cleared");
}

#[test]
fn a_graphics_kernels_interface_keeps_each_bindings_stages() {
    let interface = KernelInterface::of_graphics_kernel_bindings(&[GraphicsBindingSpec {
        binding: 2,
        kind: GraphicsBindingKind::SampledTexture,
        stages: GraphicsShaderStageFlags::VERTEX_FRAGMENT,
        name: Some("card_textures".into()),
        sampler: None,
        count: 1,
        written_by_the_shaders: true,
    }]);
    let binding = interface.binding(2).expect("binding 2 is declared");
    assert_eq!(binding.kind, KernelBindingKind::SampledTexture);
    assert_eq!(
        binding.stages,
        PassStages::VERTEX_SHADER | PassStages::FRAGMENT_SHADER
    );
    assert_eq!(binding.name.as_deref(), Some("card_textures"));
}

/// A compute kernel declaring `kinds` at bindings 0 onward, each in its
/// compute shader.
fn compute_kernel_declaring(kernel_id: &str, kinds: &[KernelBindingKind]) -> DeclaredKernel {
    DeclaredKernel {
        kernel_id: kernel_id.to_owned(),
        interface: Arc::new(KernelInterface {
            bindings: (0..)
                .zip(kinds)
                .map(|(binding, kind)| KernelBindingInterface {
                    binding,
                    name: Some(format!("{kernel_id}_binding_{binding}")),
                    kind: *kind,
                    stages: PassStages::COMPUTE_SHADER,
                    count: 1,
                })
                .collect(),
        }),
    }
}

/// A compute pass `name` of `kernel` with `accesses`.
fn compute_pass(
    name: &str,
    kernel: DeclaredKernel,
    accesses: Vec<ResourceAccess>,
) -> PassDeclaration {
    PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Compute(ComputePass {
            kernel,
            group_count: [8, 8, 1],
            push_constants: Vec::new(),
            uniform_buffers: Vec::new(),
            acceleration_structures: Vec::new(),
        }),
        accesses,
    }
}

/// The compute shader's read and write of `resource` through `usage`.
fn by_the_compute_shader(resource: ResourceIndex, usage: AccessUsage) -> ResourceAccess {
    ResourceAccess::of(resource, usage, PassStages::COMPUTE_SHADER)
}

#[test]
fn one_storage_resource_at_two_storage_bindings_of_a_pass_is_accepted() {
    let (mut list, declared) = a_list();
    let pixels = list.declare_resource(
        "pixels",
        DeclaredResource::Imported(DeclaredResourceKind::StorageBuffer),
    );
    let read_and_written = StorageAccess::ReadWrite;
    list.push(compute_pass(
        "blend a buffer with itself",
        compute_kernel_declaring(
            "blend",
            &[
                KernelBindingKind::StorageBuffer,
                KernelBindingKind::StorageBuffer,
            ],
        ),
        vec![
            by_the_compute_shader(
                pixels,
                AccessUsage::StorageBuffer {
                    binding: 0,
                    access: read_and_written,
                },
            ),
            by_the_compute_shader(
                pixels,
                AccessUsage::StorageBuffer {
                    binding: 1,
                    access: read_and_written,
                },
            ),
        ],
    ))
    .expect("one storage buffer at two storage bindings is one storage access");
    list.push(compute_pass(
        "brighten an image through two bindings",
        compute_kernel_declaring(
            "brighten twice",
            &[
                KernelBindingKind::StorageImage,
                KernelBindingKind::StorageImage,
            ],
        ),
        vec![
            by_the_compute_shader(
                declared.picture,
                AccessUsage::StorageImage {
                    binding: 0,
                    access: read_and_written,
                },
            ),
            by_the_compute_shader(
                declared.picture,
                AccessUsage::StorageImage {
                    binding: 1,
                    access: StorageAccess::Read,
                },
            ),
        ],
    ))
    .expect("one storage image at two storage bindings is one storage access");
}

#[test]
fn a_compute_pass_sampling_the_image_it_stores_to_is_refused() {
    let (mut list, declared) = a_list();
    let refusal = refused(
        &mut list,
        compute_pass(
            "sample what it stores",
            compute_kernel_declaring(
                "feedback",
                &[
                    KernelBindingKind::SampledTexture,
                    KernelBindingKind::StorageImage,
                ],
            ),
            vec![
                by_the_compute_shader(
                    declared.picture,
                    AccessUsage::SampledRead {
                        binding: 0,
                        element: 0,
                    },
                ),
                by_the_compute_shader(
                    declared.picture,
                    AccessUsage::StorageImage {
                        binding: 1,
                        access: StorageAccess::Write,
                    },
                ),
            ],
        ),
    );
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::ReadAndWriteOfOneSubresource {
                reading: 0,
                writing: 1,
                ..
            }
        ),
        "{refusal}"
    );
}
