// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a copy and a clear of a cube with a mip chain count as touching: one
//! with a buffer the one level of the one face its pixels are and no other, one
//! between textures and a clear every level of every face.

use std::ops::Range;

use super::super::super::pass_declaration::DeclaredTextureDescriptor;
use super::super::super::render_graph_compile::{
    AttachmentStart, CompiledRenderGraph, RenderGraphRefused, compile_the_render_graph,
};
use super::super::super::render_graph_of_the_lowered_passes::RenderGraphOfAPassList;
use super::super::SurfaceHeldByTheEngine;
use super::*;
use crate::core::rhi::{PixelFormat, TextureDescriptor, VulkanLayout};
use crate::vulkan::rhi::{StagesAndAccesses, VulkanAccess, VulkanStage};

/// The levels of the cube, whose second is [`SIDE`]² for a draw to cover.
const LEVELS: u32 = 2;

fn usages_of_the_cube() -> TextureUsages {
    TextureUsages::RENDER_ATTACHMENT
        | TextureUsages::TEXTURE_BINDING
        | TextureUsages::COPY_SRC
        | TextureUsages::COPY_DST
}

/// A list over a cube nothing has written and a pixel buffer the size of its
/// first level.
struct ListOverACubeAndABuffer {
    gpu: GpuContext,
    bound: PassListBoundForOneSubmission,
    kernel_id: String,
    cube: NamedResource,
    buffer: NamedResource,
}

impl ListOverACubeAndABuffer {
    /// The list, its cube a transient where `cube_is_a_transient`; `None`
    /// on a machine with no device.
    fn new(cube_is_a_transient: bool) -> Option<Self> {
        let gpu = a_device()?;
        let mut bound = PassListBoundForOneSubmission::default();
        let red = red_full_screen_kernel(&gpu);
        let kernel_id = bind_the_graphics_kernel(&gpu, &mut bound, &red);
        if cube_is_a_transient {
            bound.hold_the_surface(
                "cube".to_owned(),
                SurfaceHeldByTheEngine::Transient(DeclaredTextureDescriptor {
                    width: SIDE * 2,
                    height: SIDE * 2,
                    format: TextureFormat::Rgba8Unorm,
                    usage: usages_of_the_cube(),
                    mip_level_count: LEVELS,
                    array_layer_count: 6,
                }),
            );
        }
        let cube = bound_texture(&mut bound, "cube", &a_cube(&gpu));
        let (_, pixels) = gpu
            .acquire_pixel_buffer(SIDE * 2, SIDE * 2, PixelFormat::Rgba32)
            .expect("a pixel buffer");
        let buffer = bound.resource_of_the_surface("buffer", BoundResource::PixelBuffer(pixels));
        Some(Self {
            gpu,
            bound,
            kernel_id,
            cube,
            buffer,
        })
    }

    fn copy(&mut self, name: &str, source: NamedResource, destination: NamedResource) {
        let side = |resource, usage| {
            ResourceAccess::of(resource, usage, PassStages::TRANSFER)
                .of_subresources(SubresourceRange::level_of_layer(0, 0))
        };
        self.bound
            .push(pass_of(
                name,
                PassKind::Copy,
                vec![
                    side(source, AccessUsage::TransferSource),
                    side(destination, AccessUsage::TransferDestination),
                ],
            ))
            .expect("the copy declares");
    }

    /// Clear the cube, naming the first level of its first face alone.
    fn clear_naming_one_level(&mut self) {
        let cleared = ResourceAccess::of(
            self.cube,
            AccessUsage::TransferDestination,
            PassStages::TRANSFER,
        )
        .of_subresources(SubresourceRange::level_of_layer(0, 0));
        self.bound
            .push(pass_of(
                "clear",
                PassKind::Clear(ClearValue::Color([0.0; 4])),
                vec![cleared],
            ))
            .expect("the clear declares");
    }

    /// Draw over the second level of the cube's third face, `load`ing it.
    fn draw_into_a_level_no_buffer_copy_reaches(&mut self, load: LoadOp) {
        let target =
            ResourceAccess::target(self.cube, AccessUsage::ColorTarget { location: 0 }, load)
                .of_subresources(SubresourceRange::level_of_layer(1, 2));
        self.bound
            .push(full_screen_raster_pass(
                "paint",
                &self.kernel_id,
                vec![target],
            ))
            .expect("the draw declares");
    }

    fn lowered(&self) -> Vec<LoweredPassNamed> {
        self.gpu
            .lower_the_pass_list(&self.bound)
            .expect("the list lowers")
    }

    fn compiled(&self) -> std::result::Result<CompiledRenderGraph, RenderGraphRefused> {
        let built = RenderGraphOfAPassList::of_the_lowered_passes(&self.lowered())
            .expect("every texture has an image");
        compile_the_render_graph(&built.graph)
    }
}

/// A cube of [`LEVELS`] levels nothing has written.
fn a_cube(gpu: &GpuContext) -> TextureRegistration {
    let texture = gpu
        .device()
        .create_texture_local(
            &TextureDescriptor::new(SIDE * 2, SIDE * 2, TextureFormat::Rgba8Unorm)
                .with_usage(usages_of_the_cube())
                .with_cube_faces()
                .with_mip_level_count(LEVELS),
        )
        .expect("a cube");
    TextureRegistration::new(texture, TextureAccessLeft::never_written())
}

/// The levels and layers each texture side of the first pass reaches.
fn reached_by_the_textures_of(lowered: &[LoweredPassNamed]) -> Vec<(Range<u32>, Range<u32>)> {
    lowered[0]
        .accesses
        .iter()
        .filter(|access| access.resource().texture_registration().is_some())
        .map(|access| (access.levels.clone(), access.layers.clone()))
        .collect()
}

/// Fail-without-fix: give every copy the whole of its texture sides, and the
/// copies with a buffer reach both levels of all six faces.
#[test]
fn a_copy_with_a_buffer_reaches_one_level_of_one_face_and_one_between_textures_every_one() {
    let mut reached = Vec::new();
    for copy_between in [
        |list: &mut ListOverACubeAndABuffer| list.copy("upload", list.buffer, list.cube),
        |list: &mut ListOverACubeAndABuffer| list.copy("download", list.cube, list.buffer),
        |list: &mut ListOverACubeAndABuffer| {
            let twin = a_cube(&list.gpu);
            let twin = bound_texture(&mut list.bound, "twin", &twin);
            list.copy("duplicate", list.cube, twin);
        },
    ] {
        let Some(mut list) = ListOverACubeAndABuffer::new(false) else {
            println!("a_copy_with_a_buffer_reaches_one_level_of_one_face: no GPU, skipping");
            return;
        };
        copy_between(&mut list);
        reached.push(reached_by_the_textures_of(&list.lowered()));
    }
    assert_eq!(
        reached,
        [
            vec![(0..1, 0..1)],
            vec![(0..1, 0..1)],
            vec![(0..LEVELS, 0..6), (0..LEVELS, 0..6)],
        ]
    );
}

/// Fail-without-fix: count such a copy as reaching the first level alone, and
/// the levels after it are written and sampled with no barrier.
#[test]
fn a_copy_with_a_buffer_reaches_every_level_of_a_block_compressed_texture() {
    let Some(mut list) = ListOverACubeAndABuffer::new(false) else {
        println!("a_copy_with_a_buffer_reaches_every_level: no GPU, skipping");
        return;
    };
    // 8x8 and 4x4 pixels: four blocks and one, in rows of two.
    let blocks = match list.gpu.device().create_texture_local(
        &TextureDescriptor::new(8, 8, TextureFormat::Bc7Unorm)
            .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST)
            .with_mip_level_count(2),
    ) {
        Ok(blocks) => TextureRegistration::new(blocks, TextureAccessLeft::never_written()),
        Err(refusal) => {
            println!("a_copy_with_a_buffer_reaches_every_level: {refusal}, skipping");
            return;
        }
    };
    let blocks = bound_texture(&mut list.bound, "blocks", &blocks);
    let (_, staged) = list
        .gpu
        .acquire_pixel_buffer(2, 3, PixelFormat::Rgba32Float)
        .expect("a pixel buffer");
    let staged = list
        .bound
        .resource_of_the_surface("staged", BoundResource::PixelBuffer(staged));
    list.copy("upload", staged, blocks);

    assert_eq!(reached_by_the_textures_of(&list.lowered()), [(0..2, 0..1)]);
}

/// A copy from a buffer leaves the levels it does not reach unwritten, so a
/// draw keeping one of them starts from a clear, and the cube still ends in
/// the one layout its registration can name.
///
/// Fail-without-fix: give the copy the whole of the cube, and the draw loads
/// pixels nothing wrote.
#[test]
fn a_level_a_buffer_copy_does_not_reach_is_still_never_written() {
    let Some(mut list) = ListOverACubeAndABuffer::new(false) else {
        println!("a_level_a_buffer_copy_does_not_reach: no GPU, skipping");
        return;
    };
    list.copy("upload", list.buffer, list.cube);
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Load);

    let compiled = list.compiled().expect("the graph compiles");

    assert_eq!(
        compiled.attachment_starts[1],
        [AttachmentStart::ClearedAsNeverWritten]
    );
    let subresources_brought_to_rest: u32 = compiled
        .closing_barriers
        .images
        .iter()
        .map(|barrier| (barrier.levels.len() * barrier.layers.len()) as u32)
        .sum();
    assert_eq!(
        subresources_brought_to_rest,
        LEVELS * 6,
        "every level of every face is brought to the one layout"
    );
}

/// Fail-without-fix: look for a write to any level of the source, and the
/// copy reads the first level of the first face, which nothing wrote.
#[test]
fn a_copy_to_a_buffer_from_a_level_nothing_wrote_is_refused_though_another_was_drawn() {
    let Some(mut list) = ListOverACubeAndABuffer::new(false) else {
        println!("a_copy_to_a_buffer_from_a_level_nothing_wrote: no GPU, skipping");
        return;
    };
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Clear(ClearValue::Color([0.0; 4])));
    list.copy("download", list.cube, list.buffer);

    let refused = list.compiled().expect_err("level 0 holds no pixels");

    assert_eq!(refused.pass, 1);
    assert_eq!(
        refused.why.said_of("cube"),
        "surface cube has never been written where the pass reads it, so it holds no pixels to copy"
    );
}

/// A draw into a transient's level the copy out of it does not reach is read
/// by nothing.
///
/// Fail-without-fix: give the copy the whole of the cube, and the draw runs
/// to be read by it.
#[test]
fn a_draw_into_a_level_no_buffer_copy_reads_is_culled() {
    let Some(mut list) = ListOverACubeAndABuffer::new(true) else {
        println!("a_draw_into_a_level_no_buffer_copy_reads_is_culled: no GPU, skipping");
        return;
    };
    list.copy("upload", list.buffer, list.cube);
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Clear(ClearValue::Color([0.0; 4])));
    let (_, landing) = list
        .gpu
        .acquire_pixel_buffer(SIDE * 2, SIDE * 2, PixelFormat::Rgba32)
        .expect("a pixel buffer");
    let landing = list
        .bound
        .resource_of_the_surface("landing", BoundResource::PixelBuffer(landing));
    list.copy("download", list.cube, landing);

    assert_eq!(list.compiled().expect("the graph compiles").order, [0, 2]);
}

/// Fail-without-fix: have a clear reach the level it names alone, and the draw
/// keeping another waits for nothing and starts as over one nothing wrote.
#[test]
fn a_clear_naming_one_level_writes_every_level_of_every_face() {
    let Some(mut list) = ListOverACubeAndABuffer::new(false) else {
        println!("a_clear_naming_one_level_writes_every_level: no GPU, skipping");
        return;
    };
    list.clear_naming_one_level();
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Load);

    assert_eq!(
        reached_by_the_textures_of(&list.lowered()),
        [(0..LEVELS, 0..6)]
    );
    let compiled = list.compiled().expect("the graph compiles");
    assert_eq!(compiled.attachment_starts[1], [AttachmentStart::Loaded]);
    let [barrier] = &compiled.barriers_before[1].images[..] else {
        panic!("the draw is behind other than one barrier");
    };
    assert_eq!(
        (barrier.levels.clone(), barrier.layers.clone()),
        (1..2, 2..3)
    );
    assert_eq!(barrier.old_layout, VulkanLayout::TRANSFER_DST_OPTIMAL);
    assert!(barrier.src.covers(StagesAndAccesses::of(
        VulkanStage::ALL_TRANSFER,
        VulkanAccess::TRANSFER_WRITE
    )));
}

/// Fail-without-fix: have a clear reach the level it names alone, and the draw
/// runs for the copy that reads its level after the clear overwrote it.
#[test]
fn a_draw_into_a_level_a_clear_does_not_name_is_culled_where_the_clear_overwrites_it() {
    let Some(mut list) = ListOverACubeAndABuffer::new(true) else {
        println!("a_draw_into_a_level_a_clear_does_not_name: no GPU, skipping");
        return;
    };
    list.draw_into_a_level_no_buffer_copy_reaches(LoadOp::Clear(ClearValue::Color([0.0; 4])));
    list.clear_naming_one_level();
    let twin = a_cube(&list.gpu);
    let twin = bound_texture(&mut list.bound, "twin", &twin);
    list.copy("duplicate", list.cube, twin);

    assert_eq!(list.compiled().expect("the graph compiles").order, [1, 2]);
}
