// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The pass declaration's tests, all pure data: no device is opened.

mod declare_time_copy_and_sampled_element_refusal_tests;
mod declare_time_refusal_tests;
mod declare_time_slot_target_and_mip_chain_fill_refusal_tests;
mod declare_time_uniform_fill_refusal_tests;
mod dependency_edge_tests;
mod refusal_test_list;
mod scene_render_pass_list_dependency_edges_tests;
pub(in crate::core::context::gpu_context) mod scene_render_pass_list_fixture;

use std::sync::Arc;

use super::{
    AccessUsage, ClearValue, DeclaredKernel, DeclaredTextureDescriptor, DependencyHazard,
    HistoryView, KernelBindingInterface, KernelBindingKind, KernelInterface, LoadOp,
    PassDeclaration, PassDependency, PassIndex, PassKind, PassStages, RasterDraw, RasterPass,
    ResourceAccess, ResourceIndex,
};
use crate::core::rhi::{DrawCall, TextureFormat, TextureUsages};

/// A flat texture of one level, drawn into and sampled.
fn drawn_and_sampled(width: u32, height: u32, format: TextureFormat) -> DeclaredTextureDescriptor {
    DeclaredTextureDescriptor {
        width,
        height,
        format,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        mip_level_count: 1,
        array_layer_count: 1,
    }
}

/// A depth texture of one level, a pass's depth attachment.
fn depth_attachment(width: u32, height: u32) -> DeclaredTextureDescriptor {
    DeclaredTextureDescriptor {
        usage: TextureUsages::DEPTH_ATTACHMENT,
        ..drawn_and_sampled(width, height, TextureFormat::Depth32Float)
    }
}

/// A graphics kernel registered as `kernel_id` declaring a sampled texture,
/// read by the fragment shader, at each binding of `sampled_bindings`.
fn kernel_sampling_in_its_fragment_shader(
    kernel_id: &str,
    sampled_bindings: std::ops::Range<u32>,
) -> DeclaredKernel {
    DeclaredKernel {
        kernel_id: kernel_id.to_owned(),
        interface: Arc::new(KernelInterface {
            bindings: sampled_bindings
                .map(|binding| KernelBindingInterface {
                    binding,
                    name: Some(format!("{kernel_id}_input_{binding}")),
                    kind: KernelBindingKind::SampledTexture,
                    stages: PassStages::FRAGMENT_SHADER,
                    count: 1,
                })
                .collect(),
        }),
    }
}

/// A raster pass `name` of `kernel` drawing one full-screen triangle with
/// `accesses`.
fn full_screen_raster_pass(
    name: &str,
    kernel: DeclaredKernel,
    accesses: Vec<ResourceAccess>,
) -> PassDeclaration {
    PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Raster(RasterPass {
            draws: None,
            kernel,
            draw: RasterDraw::Draw(DrawCall {
                vertex_count: 3,
                instance_count: 1,
                first_vertex: 0,
                first_instance: 0,
                viewport: None,
                scissor: None,
            }),
            index_ranges: None,
            meshes: None,
            extent: (64, 64),
            push_constants: Vec::new(),
            uniform_buffers: Vec::new(),
        }),
        accesses,
    }
}

/// The fragment shader's read of `resource` through sampled binding
/// `binding`.
fn sampled_by_the_fragment_shader(resource: ResourceIndex, binding: u32) -> ResourceAccess {
    ResourceAccess::of(
        resource,
        AccessUsage::SampledRead {
            binding,
            element: 0,
        },
        PassStages::FRAGMENT_SHADER,
    )
}

/// `resource` as color target `location`, cleared to transparent black.
fn color_target_cleared(resource: ResourceIndex, location: u32) -> ResourceAccess {
    ResourceAccess::target(
        resource,
        AccessUsage::ColorTarget { location },
        LoadOp::Clear(ClearValue::Color([0.0; 4])),
    )
}

/// `resource` as the depth target, cleared to the far plane.
fn depth_target_cleared(resource: ResourceIndex) -> ResourceAccess {
    ResourceAccess::target(
        resource,
        AccessUsage::DepthTarget,
        LoadOp::Clear(ClearValue::Depth(1.0)),
    )
}

/// A copy pass `name` of `source` into `destination`, each whole.
fn copy_pass(name: &str, source: ResourceIndex, destination: ResourceIndex) -> PassDeclaration {
    PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Copy,
        accesses: vec![
            ResourceAccess::of(source, AccessUsage::TransferSource, PassStages::TRANSFER),
            ResourceAccess::of(
                destination,
                AccessUsage::TransferDestination,
                PassStages::TRANSFER,
            ),
        ],
    }
}

/// Pass `to` waits on pass `from` over `resource`, for `hazard`.
fn edge(from: u32, to: u32, resource: ResourceIndex, hazard: DependencyHazard) -> PassDependency {
    PassDependency {
        from: PassIndex::new(from),
        to: PassIndex::new(to),
        resource,
        history: None,
        hazard,
    }
}

/// Pass `to` waits on pass `from` over `view` of temporal history `resource`,
/// for `hazard`.
fn edge_over_history(
    from: u32,
    to: u32,
    resource: ResourceIndex,
    view: HistoryView,
    hazard: DependencyHazard,
) -> PassDependency {
    PassDependency {
        history: Some(view),
        ..edge(from, to, resource, hazard)
    }
}
