// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Scene Render's frame as one pass list, read off the passes
//! `packages/tatolab-scene/python/tatolab/scene/scene_render.py` lists for
//! `draw_the_passes`, with every finish of the picture drawn: the cards' copy
//! in, the shadows, depth and normals, ambient occlusion, reflections, the
//! color pass drawn in one part, anti-aliasing, bloom's four levels down and
//! three up, two light wrap steps, both tone maps and the depth copied out.
//! No Preview Surface draws through MaterialX, no card is taken through the
//! view and no card casts a shadow, so neither MaterialX, the cards through
//! the view nor `card_shadows.passes` adds a pass; and no object is instanced,
//! so `instanced_copies` draws no copies after the passes that draw the
//! scene.
//!
//! The textures Scene Render's `PassTargets` hold, and bloom's and the light
//! wrap's, are transient here; the anti-aliasing's two pairs of pictures, one
//! drawn each frame while the other is read, are temporal history. The
//! shadow atlas is drawn only in a frame after a change and read every
//! frame, so the node keeps it and it is imported, as are the cards'
//! pictures, the geometry and the dome's backdrop. The three pictures handed
//! on are exported.

use std::sync::Arc;

use super::super::{
    AccessUsage, DeclaredKernel, DeclaredResource, DeclaredResourceKind, DeclaredTextureDescriptor,
    ExportedTexture, HistoryView, KernelBindingInterface, KernelBindingKind, KernelInterface,
    PassDeclaration, PassList, PassStages, ResourceAccess, ResourceIndex, SubresourceRange,
};
use super::{
    color_target_cleared, copy_pass, depth_attachment, depth_target_cleared, drawn_and_sampled,
    full_screen_raster_pass, sampled_by_the_fragment_shader,
};
use crate::core::rhi::{IndexType, TextureFormat};

const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;

/// Every resource of the fixture's list, by the name Scene Render gives it.
pub(in crate::core::context::gpu_context) struct SceneRenderResources {
    pub(super) card_frame: ResourceIndex,
    pub(super) card_landing: ResourceIndex,
    pub(super) shadow_atlas: ResourceIndex,
    pub(super) shadow_depth: ResourceIndex,
    pub(super) vertices: ResourceIndex,
    pub(super) indices: ResourceIndex,
    pub(super) depth_attachment: ResourceIndex,
    pub(super) nearness: ResourceIndex,
    pub(super) normals: ResourceIndex,
    pub(super) occlusion_scanned: ResourceIndex,
    pub(super) occlusion: ResourceIndex,
    pub(super) reflections_traced: ResourceIndex,
    pub(super) reflections: ResourceIndex,
    pub(super) hdr_color: ResourceIndex,
    pub(super) shown_as_it_arrives: ResourceIndex,
    pub(super) video_light: ResourceIndex,
    pub(super) history: ResourceIndex,
    pub(super) video_history: ResourceIndex,
    pub(super) bloom_down: [ResourceIndex; 4],
    pub(super) bloom_up: [ResourceIndex; 3],
    pub(super) light_wrap: [ResourceIndex; 2],
    pub(super) backdrop: ResourceIndex,
    pub(super) render: ResourceIndex,
    pub(super) scene_linear: ResourceIndex,
    pub(super) depth: ResourceIndex,
}

/// The fixture's list, every pass pushed, and its resources.
pub(in crate::core::context::gpu_context) fn scene_render_pass_list()
-> (PassList, SceneRenderResources) {
    let mut list = PassList::default();
    let resources = declare_the_resources(&mut list);
    for pass in the_passes(&resources) {
        let name = pass.name.clone();
        list.push(pass)
            .unwrap_or_else(|refusal| panic!("Scene Render's pass {name:?} is refused: {refusal}"));
    }
    (list, resources)
}

fn declare_the_resources(list: &mut PassList) -> SceneRenderResources {
    let mut imported =
        |name: &str, kind| list.declare_resource(name, DeclaredResource::Imported(kind));
    let card_frame = imported("card frame", DeclaredResourceKind::Texture);
    let card_landing = imported("card landing", DeclaredResourceKind::Texture);
    let shadow_atlas = imported("shadow atlas", DeclaredResourceKind::Texture);
    let vertices = imported("vertices", DeclaredResourceKind::GeometryBuffer);
    let indices = imported("indices", DeclaredResourceKind::GeometryBuffer);
    let backdrop = imported("backdrop", DeclaredResourceKind::Texture);
    let hdr = |width, height| drawn_and_sampled(width, height, TextureFormat::Rgba16Float);
    let mut transient = |name: &str, descriptor| {
        list.declare_resource(name, DeclaredResource::Transient(descriptor))
    };
    let shadow_depth = transient("shadow depth", depth_attachment(4096, 4096));
    let depth_attachment = transient("depth attachment", depth_attachment(WIDTH, HEIGHT));
    let nearness = transient(
        "nearness",
        drawn_and_sampled(WIDTH, HEIGHT, TextureFormat::R16Float),
    );
    let normals = transient("normals", hdr(WIDTH, HEIGHT));
    let occlusion_scanned = transient("occlusion scanned", hdr(WIDTH, HEIGHT));
    let occlusion = transient("occlusion", hdr(WIDTH, HEIGHT));
    let reflections_traced = transient("reflections traced", hdr(WIDTH, HEIGHT));
    let reflections = transient("reflections", hdr(WIDTH, HEIGHT));
    let hdr_color = transient("hdr color", hdr(WIDTH, HEIGHT));
    let shown_as_it_arrives = transient(
        "shown as it arrives",
        drawn_and_sampled(WIDTH, HEIGHT, TextureFormat::Rgba8Unorm),
    );
    let video_light = transient("video light", hdr(WIDTH, HEIGHT));
    let bloom_down = [0, 1, 2, 3].map(|level| {
        transient(
            &format!("bloom down {level}"),
            hdr(WIDTH >> (level + 1), HEIGHT >> (level + 1)),
        )
    });
    let bloom_up = [0, 1, 2].map(|level| {
        transient(
            &format!("bloom up {level}"),
            hdr(WIDTH >> (level + 1), HEIGHT >> (level + 1)),
        )
    });
    let light_wrap = [0, 1].map(|step| {
        transient(
            &format!("light wrap {step}"),
            hdr(WIDTH >> (step + 1), HEIGHT >> (step + 1)),
        )
    });
    let history = list.declare_resource(
        "history",
        DeclaredResource::TemporalHistory(hdr(WIDTH, HEIGHT)),
    );
    let video_history = list.declare_resource(
        "video history",
        DeclaredResource::TemporalHistory(hdr(WIDTH, HEIGHT)),
    );
    let mut exported = |name: &str, descriptor: DeclaredTextureDescriptor| {
        list.declare_resource(
            name,
            DeclaredResource::Exported(ExportedTexture {
                output_pool_key: format!("scene-render-{name}"),
                rotation_depth: 3,
                descriptor,
            }),
        )
    };
    let render = exported(
        "render",
        drawn_and_sampled(WIDTH, HEIGHT, TextureFormat::Rgba8Unorm),
    );
    let scene_linear = exported("scene linear", hdr(WIDTH, HEIGHT));
    let depth = exported(
        "depth",
        drawn_and_sampled(WIDTH, HEIGHT, TextureFormat::R16Float),
    );
    SceneRenderResources {
        card_frame,
        card_landing,
        shadow_atlas,
        shadow_depth,
        vertices,
        indices,
        depth_attachment,
        nearness,
        normals,
        occlusion_scanned,
        occlusion,
        reflections_traced,
        reflections,
        hdr_color,
        shown_as_it_arrives,
        video_light,
        history,
        video_history,
        bloom_down,
        bloom_up,
        light_wrap,
        backdrop,
        render,
        scene_linear,
        depth,
    }
}

/// A kernel registered as `kernel_id` declaring a sampled texture, read by
/// both shader stages, at each of `binding_count` bindings.
fn kernel(kernel_id: &str, binding_count: u32) -> DeclaredKernel {
    DeclaredKernel {
        kernel_id: kernel_id.to_owned(),
        interface: Arc::new(KernelInterface {
            bindings: (0..binding_count)
                .map(|binding| KernelBindingInterface {
                    binding,
                    name: None,
                    kind: KernelBindingKind::SampledTexture,
                    stages: PassStages::VERTEX_SHADER | PassStages::FRAGMENT_SHADER,
                    count: 1,
                })
                .collect(),
        }),
    }
}

/// A raster pass `name` making the reads `reads`, then the accesses `then`.
fn pass(name: &str, reads: &[ResourceAccess], then: Vec<ResourceAccess>) -> PassDeclaration {
    let read_count = u32::try_from(reads.len()).expect("a handful of reads");
    full_screen_raster_pass(
        name,
        kernel(name, read_count),
        reads.iter().cloned().chain(then).collect(),
    )
}

/// `resources`, each a sampled read at the binding its place among them
/// gives it.
fn sampled(resources: &[ResourceAccess]) -> Vec<ResourceAccess> {
    resources
        .iter()
        .enumerate()
        .map(|(binding, access)| ResourceAccess {
            usage: AccessUsage::SampledRead {
                binding: u32::try_from(binding).expect("a handful of bindings"),
                element: 0,
            },
            ..access.clone()
        })
        .collect()
}

/// The pull of the scene's corners and indices by a draw of the scene.
fn geometry_pulled(resources: &SceneRenderResources) -> Vec<ResourceAccess> {
    vec![
        ResourceAccess::of(
            resources.vertices,
            AccessUsage::VertexBuffer {
                binding: 0,
                byte_offset: 0,
            },
            PassStages::VERTEX_INPUT,
        ),
        ResourceAccess::of(
            resources.indices,
            AccessUsage::IndexBuffer {
                byte_offset: 0,
                index_type: IndexType::Uint32,
            },
            PassStages::VERTEX_INPUT,
        ),
    ]
}

fn the_passes(resources: &SceneRenderResources) -> Vec<PassDeclaration> {
    let read = |resource| sampled_by_the_fragment_shader(resource, 0);
    let current = |resource| read(resource).of_history(HistoryView::Current);
    let previous = |resource| read(resource).of_history(HistoryView::Previous);
    let target = color_target_cleared;
    let backdrop_cube = read(resources.backdrop).of_subresources(SubresourceRange {
        mip_levels: 0..1,
        array_layers: 0..6,
    });
    let finished_light = [
        current(resources.history),
        current(resources.video_history),
        current(resources.video_history),
    ];
    let geometry_and = |mut then: Vec<ResourceAccess>| {
        let mut accesses = geometry_pulled(resources);
        accesses.append(&mut then);
        accesses
    };
    let [down_0, down_1, down_2, down_3] = resources.bloom_down;
    let [up_0, up_1, up_2] = resources.bloom_up;
    let [wrap_0, wrap_1] = resources.light_wrap;
    let tone_map_reads = [
        &finished_light[..],
        &[read(up_0), read(wrap_1), backdrop_cube.clone()],
    ]
    .concat();
    vec![
        copy_pass("cards", resources.card_frame, resources.card_landing),
        pass(
            "shadows",
            &sampled(&[read(resources.card_landing)]),
            geometry_and(vec![
                target(resources.shadow_atlas, 0),
                depth_target_cleared(resources.shadow_depth),
            ]),
        ),
        pass(
            "depth and normals",
            &sampled(&[read(resources.card_landing)]),
            geometry_and(vec![
                target(resources.nearness, 0),
                target(resources.normals, 1),
                depth_target_cleared(resources.depth_attachment),
            ]),
        ),
        pass(
            "occlusion",
            &sampled(&[read(resources.nearness), read(resources.normals)]),
            vec![target(resources.occlusion_scanned, 0)],
        ),
        pass(
            "occlusion",
            &sampled(&[read(resources.occlusion_scanned)]),
            vec![target(resources.occlusion, 0)],
        ),
        pass(
            "reflections",
            &sampled(&[
                read(resources.nearness),
                read(resources.normals),
                previous(resources.history),
            ]),
            vec![target(resources.reflections_traced, 0)],
        ),
        pass(
            "reflections",
            &sampled(&[
                read(resources.nearness),
                read(resources.normals),
                read(resources.reflections_traced),
            ]),
            vec![target(resources.reflections, 0)],
        ),
        pass(
            "color",
            &sampled(&[
                read(resources.card_landing),
                read(resources.shadow_atlas),
                read(resources.occlusion),
                read(resources.reflections),
                read(resources.nearness),
            ]),
            geometry_and(vec![
                target(resources.hdr_color, 0),
                target(resources.shown_as_it_arrives, 1),
                target(resources.video_light, 2),
                depth_target_cleared(resources.depth_attachment),
            ]),
        ),
        pass(
            "anti-aliasing",
            &sampled(&[
                read(resources.hdr_color),
                previous(resources.history),
                read(resources.nearness),
                read(resources.shown_as_it_arrives),
                read(resources.video_light),
                previous(resources.video_history),
            ]),
            vec![
                target(resources.history, 0).of_history(HistoryView::Current),
                target(resources.video_history, 1).of_history(HistoryView::Current),
            ],
        ),
        pass(
            "bloom",
            &sampled(&[current(resources.history)]),
            vec![target(down_0, 0)],
        ),
        pass("bloom", &sampled(&[read(down_0)]), vec![target(down_1, 0)]),
        pass("bloom", &sampled(&[read(down_1)]), vec![target(down_2, 0)]),
        pass("bloom", &sampled(&[read(down_2)]), vec![target(down_3, 0)]),
        pass(
            "bloom",
            &sampled(&[read(down_3), read(down_2)]),
            vec![target(up_2, 0)],
        ),
        pass(
            "bloom",
            &sampled(&[read(up_2), read(down_1)]),
            vec![target(up_1, 0)],
        ),
        pass(
            "bloom",
            &sampled(&[read(up_1), read(down_0)]),
            vec![target(up_0, 0)],
        ),
        pass(
            "light wrap",
            &sampled(&finished_light),
            vec![target(wrap_0, 0)],
        ),
        pass(
            "light wrap",
            &sampled(&[read(wrap_0)]),
            vec![target(wrap_1, 0)],
        ),
        pass(
            "tone map",
            &sampled(&tone_map_reads),
            vec![target(resources.render, 0)],
        ),
        // Its card light bound to the finished light, as no card is taken
        // through the view.
        pass(
            "tone map",
            &sampled(&[&tone_map_reads[..], &[current(resources.history)]].concat()),
            vec![target(resources.scene_linear, 0)],
        ),
        copy_pass("depth out", resources.nearness, resources.depth),
    ]
}
