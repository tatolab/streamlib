# merge.py <tree>: repeated samples of one resource made one access; accesses share the bound resource instead of copying it
import sys
G=sys.argv[1].rstrip('/')+'/runtime/streamlib-engine/src/core/context/gpu_context/'
def E(p,*prs):
    s=open(p).read()
    for a,b in prs:
        assert s.count(a)==1,(p,s.count(a),a); s=s.replace(a,b)
    open(p,'w').write(s)
A=G+'pass_lowering/accesses_of_a_lowered_pass.rs'
E(A,
('use super::super::pass_declaration::{AccessUsage, PassDeclaration, PassKind, ResourceAccess};','use super::super::pass_declaration::{AccessUsage, PassDeclaration, PassKind, ResourceAccess};'),
('use super::{BoundResource, PassListBoundForOneSubmission};','use super::{BoundResource, PassListBoundForOneSubmission, ResourceBoundUnderItsSurfaceId};'),
('use std::ops::Range;\n','use std::ops::Range;\nuse std::sync::Arc;\n'),
('''/// One access a lowered pass makes, of the resource it is bound to.
pub(crate) struct LoweredAccess {
    pub(crate) surface_id: String,
    pub(crate) resource: BoundResource,
''','''/// One access a lowered pass makes, of the resource it is bound to.
pub(crate) struct LoweredAccess {
    bound: Arc<ResourceBoundUnderItsSurfaceId>,
'''),
('''    pub(crate) leaves_texels_alone: bool,
}

/// Every access `pass` declares, bound by `bound`, its targets last: the
/// color targets by the location each is drawn at, then the depth target.
''','''    pub(crate) leaves_texels_alone: bool,
}

impl LoweredAccess {
    pub(crate) fn surface_id(&self) -> &str {
        &self.bound.0
    }

    pub(crate) fn resource(&self) -> &BoundResource {
        &self.bound.1
    }
}

/// Every access `pass` declares, bound by `bound`, its targets last: the
/// color targets by the location each is drawn at, then the depth target.
/// A resource sampled again over the same levels and layers, as each element
/// of a texture array left at its default is, is one access in every stage
/// that samples it.
'''),
('''    declared
        .into_iter()
        .map(|access| {
            let (surface_id, resource) = bound.bound_of_the_access(access)?;
            refuse_subresources_the_bound_texture_does_not_hold(surface_id, access, resource)?;
            let (levels, layers) = the_subresources_reached(access, resource, pass_kind);
            Ok(LoweredAccess {
                surface_id: surface_id.clone(),
                resource: resource.clone(),
                kind: kind_of_the_access(access, pass_kind),
                shader_stages: shader_stages_of(access.stages),
                levels,
                layers,
                leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),
            })
        })
        .collect()
}
''','''    let mut lowered: Vec<LoweredAccess> = Vec::with_capacity(declared.len());
    // By the resource's index: its first sampled read, and that one's place
    // in `lowered`.
    let mut first_sampled_read_of: Vec<Option<(&ResourceAccess, usize)>> =
        vec![None; bound.bound.len()];
    for access in declared {
        let first_sampled_read = match access.usage {
            AccessUsage::SampledRead { .. } => {
                first_sampled_read_of.get_mut(access.resource.value() as usize)
            }
            _ => None,
        };
        if let Some(Some((first, place))) = &first_sampled_read
            && first.history == access.history
            && first.subresources == access.subresources
        {
            let first = &mut lowered[*place];
            first.shader_stages = first.shader_stages | shader_stages_of(access.stages);
            continue;
        }
        if let Some(first_sampled_read) = first_sampled_read {
            first_sampled_read.get_or_insert((access, lowered.len()));
        }
        let bound_to = bound.bound_of_the_access(access)?;
        let (surface_id, resource) = &**bound_to;
        refuse_subresources_the_bound_texture_does_not_hold(surface_id, access, resource)?;
        let (levels, layers) = the_subresources_reached(access, resource, pass_kind);
        lowered.push(LoweredAccess {
            bound: Arc::clone(bound_to),
            kind: kind_of_the_access(access, pass_kind),
            shader_stages: shader_stages_of(access.stages),
            levels,
            layers,
            leaves_texels_alone: a_draw_leaves_texels_alone(access, resource, &pass.kind),
        });
    }
    Ok(lowered)
}
'''))
M=G+'pass_lowering/mod.rs'
s=open(M).read()
s=s.replace('let (surface_id, resource) = bound.bound_of_the_access(access)?;','let (surface_id, resource) = &**bound.bound_of_the_access(access)?;')
open(M,'w').write(s)
E(M,
('    bound: Vec<(String, BoundResource)>,\n','    bound: Vec<Arc<ResourceBoundUnderItsSurfaceId>>,\n'),
('    each_history_view: HashMap<(ResourceIndex, HistoryView), (String, BoundResource)>,\n','    each_history_view: HashMap<(ResourceIndex, HistoryView), Arc<ResourceBoundUnderItsSurfaceId>>,\n'),
('/// allocation a surface resolves to is declared once','/// allocation a surface resolves to is declared once'),
('    fn bound_of_the_access(&self, access: &ResourceAccess) -> Result<&(String, BoundResource)> {','    fn bound_of_the_access(\n        &self,\n        access: &ResourceAccess,\n    ) -> Result<&Arc<ResourceBoundUnderItsSurfaceId>> {'),
('    fn bound(&self, index: ResourceIndex) -> Result<&(String, BoundResource)> {','    fn bound(&self, index: ResourceIndex) -> Result<&Arc<ResourceBoundUnderItsSurfaceId>> {'),
('        self.bound.push((surface_id.to_owned(), resource));','        self.bound.push(Arc::new((surface_id.to_owned(), resource)));'),
('                self.bound.push((surface_id.to_owned(), resource.clone()));','                self.bound\n                    .push(Arc::new((surface_id.to_owned(), resource.clone())));'),
('            .insert((index, view), (surface_id.to_owned(), resource));','            .insert((index, view), Arc::new((surface_id.to_owned(), resource)));'),
('            .filter_map(|(surface_id, resource)| match resource {\n                BoundResource::StorageBuffer(buffer) => Some((surface_id.as_str(), buffer)),','            .filter_map(|bound| match &**bound {\n                (surface_id, BoundResource::StorageBuffer(buffer)) => {\n                    Some((surface_id.as_str(), buffer))\n                }'),
('            .filter_map(|index| match self.bound(index).ok()? {','            .filter_map(|index| match &**self.bound(index).ok()? {'),
('impl BoundResource {\n    /// The kind of resource','/// A resource a list binds, and the surface id it was resolved for.\ntype ResourceBoundUnderItsSurfaceId = (String, BoundResource);\n\nimpl BoundResource {\n    /// The kind of resource'))
E(G+'pass_lowering/exports_left_for_their_readers.rs',('            .filter_map(|index| match self.bound(index).ok()? {','            .filter_map(|index| match &**self.bound(index).ok()? {'))
P=G+'render_graph_of_the_lowered_passes.rs'
s=open(P).read(); s=s.replace('&access.surface_id','access.surface_id()').replace('access.surface_id.clone()','access.surface_id().to_owned()').replace('&access.resource {','access.resource() {').replace('access.resource.texture_registration()','access.resource().texture_registration()').replace('access.resource.vulkan_buffer()','access.resource().vulkan_buffer()'); open(P,'w').write(s)
import re; print(re.findall(r'access\.(?:surface_id|resource)\b[^(].*',s))

D=G+'pass_lowering/tests/'
E(D+'mod.rs',('mod lowering_refusal_and_target_start_tests;\n','mod lowering_refusal_and_target_start_tests;\nmod repeated_sampled_reads_tests;\n'))
open(D+'repeated_sampled_reads_tests.rs','w').write('''// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A resource a pass samples through several bindings or array elements, as
//! the one access the render graph plans from.

use super::super::super::render_graph_compile::GraphAccessKind;
use super::*;
use crate::core::rhi::TextureDescriptor;
use crate::vulkan::rhi::VulkanStage;

/// Fail-without-fix: merge by resource alone, and the sample of one level or
/// the write goes missing from what the graph plans.
#[test]
fn a_texture_sampled_again_over_the_same_levels_is_one_access_in_every_stage() {
    let Some(gpu) = a_device() else {
        println!("a_texture_sampled_again_over_the_same_levels: no GPU, skipping");
        return;
    };
    let mut bound = PassListBoundForOneSubmission::default();
    let mut texture_of_two_levels = |surface_id| {
        let texture = gpu
            .device()
            .create_texture_local(
                &TextureDescriptor::new(SIDE, SIDE, TextureFormat::Rgba8Unorm)
                    .with_usage(TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING)
                    .with_mip_level_count(2),
            )
            .expect("a texture of two levels");
        let registration = TextureRegistration::new(texture, TextureAccessLeft::never_written());
        bound_texture(&mut bound, surface_id, &registration)
    };
    let base_color = texture_of_two_levels("base color");
    let normals = texture_of_two_levels("normals");
    let sampled = |resource, element, stages, mip_levels| {
        ResourceAccess::of(
            resource,
            AccessUsage::SampledRead {
                binding: 0,
                element,
            },
            stages,
        )
        .of_subresources(SubresourceRange {
            mip_levels,
            array_layers: 0..1,
        })
    };
    let draw = full_screen_raster_pass(
        "draw",
        "never run",
        vec![
            sampled(base_color, 0, PassStages::FRAGMENT_SHADER, 0..2),
            sampled(normals, 1, PassStages::FRAGMENT_SHADER, 0..2),
            sampled(base_color, 2, PassStages::VERTEX_SHADER, 0..2),
            sampled(base_color, 3, PassStages::FRAGMENT_SHADER, 1..2),
            ResourceAccess::of(
                base_color,
                AccessUsage::StorageImage {
                    binding: 1,
                    access: StorageAccess::Write,
                },
                PassStages::FRAGMENT_SHADER,
            ),
        ],
    );

    let accesses: Vec<_> = the_accesses_of(&bound, &draw)
        .expect("every access is bound")
        .into_iter()
        .map(|access| {
            (
                access.surface_id().to_owned(),
                access.kind,
                access.shader_stages,
                access.levels,
            )
        })
        .collect();

    let fragment = VulkanStage::FRAGMENT_SHADER;
    let in_both = VulkanStage::VERTEX_SHADER | fragment;
    let written = GraphAccessKind::StorageImage {
        reads: false,
        writes: true,
    };
    let read = GraphAccessKind::SampledRead;
    assert_eq!(
        accesses,
        [
            ("base color".to_owned(), read, in_both, 0..2),
            ("normals".to_owned(), read, fragment, 0..2),
            ("base color".to_owned(), read, fragment, 1..2),
            ("base color".to_owned(), written, fragment, 0..1),
        ]
    );
}
''')
