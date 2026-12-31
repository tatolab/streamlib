// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A scene's meshes built over corners a dispatch wrote, then traced.

use super::super::{
    AfterTheGraph, GraphAccessKind, GraphPassKind, GraphResource, GraphResourceKey, PassOfTheGraph,
    RenderGraphOfOneCompile, SubresourceState, compile_the_render_graph,
};
use super::reference_checker::check_against_the_reference;
use super::{access, buffer, golden_lines_of, pass};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};
use streamlib_consumer_rhi::VulkanLayout;

const CORNERS: usize = 0;
const SCENE: usize = 1;

fn write_the_corners() -> PassOfTheGraph {
    pass(
        "bend",
        GraphPassKind::Compute,
        vec![access(
            CORNERS,
            GraphAccessKind::StorageBuffer {
                reads: false,
                writes: true,
            },
            VulkanStage::COMPUTE_SHADER,
        )],
    )
}

fn build_the_meshes() -> PassOfTheGraph {
    pass(
        "build",
        GraphPassKind::MeshesBuiltAgain,
        vec![
            access(
                CORNERS,
                GraphAccessKind::AccelerationStructureBuildInput,
                VulkanStage::NONE,
            ),
            access(
                SCENE,
                GraphAccessKind::AccelerationStructureBuilt,
                VulkanStage::NONE,
            ),
        ],
    )
}

fn trace_the_scene(name: &str) -> PassOfTheGraph {
    pass(
        name,
        GraphPassKind::Compute,
        vec![access(
            SCENE,
            GraphAccessKind::AccelerationStructureTraced,
            VulkanStage::COMPUTE_SHADER,
        )],
    )
}

/// `passes` over corners an earlier list wrote and built over, and a scene an
/// earlier list traced.
fn graph_of(passes: Vec<PassOfTheGraph>) -> RenderGraphOfOneCompile {
    let written_and_built_over = SubresourceState {
        reads: StagesAndAccesses::of(
            VulkanStage::ACCELERATION_STRUCTURE_BUILD,
            VulkanAccess::SHADER_READ,
        ),
        ..SubresourceState::written_in(
            VulkanLayout::UNDEFINED,
            StagesAndAccesses::of(
                VulkanStage::COMPUTE_SHADER,
                VulkanAccess::SHADER_STORAGE_WRITE,
            ),
        )
    };
    let scene = GraphResourceKey::AccelerationStructure(2);
    let traced = SubresourceState {
        reads: scene.where_a_later_reader_reads_it(),
        ..SubresourceState::visible_to_every_later_command(VulkanLayout::UNDEFINED)
    };
    RenderGraphOfOneCompile {
        resources: vec![
            buffer(
                1,
                "corners",
                written_and_built_over,
                AfterTheGraph::KeptAsLeft,
            ),
            GraphResource {
                key: scene,
                ..buffer(2, "scene", traced, AfterTheGraph::LeftForLaterReaders)
            },
        ],
        passes,
    }
}

fn barriers_of(graph: &RenderGraphOfOneCompile) -> Vec<String> {
    let compiled = compile_the_render_graph(graph).expect("the graph compiles");
    check_against_the_reference(graph, &compiled).expect("the reference finds it sound");
    golden_lines_of(graph)
}

/// The rays and builds of the list before are done before either is written
/// over; the corners' write is seen by the build, the build by the rays of the
/// same list, and by what the lists after it do.
#[test]
fn a_build_waits_for_its_corners_and_the_rays_for_the_build() {
    let graph = graph_of(vec![
        write_the_corners(),
        build_the_meshes(),
        trace_the_scene("trace"),
    ]);
    assert_eq!(
        barriers_of(&graph),
        [
            "before bend: buffer 1: COMPUTE_SHADER|STRUCTURE_BUILD:STORAGE_WRITE -> COMPUTE_SHADER:STORAGE_WRITE",
            "before build: buffer 1: COMPUTE_SHADER:STORAGE_WRITE -> STRUCTURE_BUILD:SHADER_READ",
            "before build: buffer 2: COMPUTE_SHADER|RAY_TRACING_SHADER|STRUCTURE_BUILD:NONE -> STRUCTURE_BUILD:STRUCTURE_READ|STRUCTURE_WRITE",
            "before trace: buffer 2: STRUCTURE_BUILD:STRUCTURE_WRITE -> COMPUTE_SHADER:STRUCTURE_READ",
            "closing: buffer 2: STRUCTURE_BUILD:STRUCTURE_WRITE -> COMPUTE_SHADER|RAY_TRACING_SHADER|STRUCTURE_BUILD:STRUCTURE_READ|STRUCTURE_WRITE",
        ]
    );
}

/// Rays traced before a build are done before it writes over what they trace.
#[test]
fn a_build_waits_for_the_rays_traced_before_it() {
    let graph = graph_of(vec![
        trace_the_scene("trace before"),
        build_the_meshes(),
        trace_the_scene("trace after"),
    ]);
    assert_eq!(
        barriers_of(&graph),
        [
            "before build: buffer 1: COMPUTE_SHADER:STORAGE_WRITE -> STRUCTURE_BUILD:SHADER_READ",
            "before build: buffer 2: COMPUTE_SHADER|RAY_TRACING_SHADER|STRUCTURE_BUILD:NONE -> STRUCTURE_BUILD:STRUCTURE_READ|STRUCTURE_WRITE",
            "before trace after: buffer 2: STRUCTURE_BUILD:STRUCTURE_WRITE -> COMPUTE_SHADER:STRUCTURE_READ",
            "closing: buffer 2: STRUCTURE_BUILD:STRUCTURE_WRITE -> COMPUTE_SHADER|RAY_TRACING_SHADER|STRUCTURE_BUILD:STRUCTURE_READ|STRUCTURE_WRITE",
        ]
    );
}
