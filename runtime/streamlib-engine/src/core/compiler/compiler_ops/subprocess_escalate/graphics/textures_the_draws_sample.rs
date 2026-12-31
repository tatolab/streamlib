// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The textures one tick's draws sample, each looked up by the id of its
//! surface once: a draw samples hundreds, and many draws sample the same.

use super::super::surface_bound_kernel_binding::{
    KernelBindingPlannedOverTheListsResources, TexturesResolvedOnce,
    resolve_surface_bound_kernel_binding_resource,
};
use super::one_graphics_draw::every_subresource_of;
use crate::core::context::pass_declaration::{
    AccessUsage, NamedResource, PassStages, ResourceAccess, SubresourceRange,
};
use crate::core::context::{
    BoundResource, GpuContext, PassListBoundForOneSubmission, SurfaceBoundKernelBindingResource,
};
use crate::core::error::Result;
use crate::core::rhi::SurfaceBoundKernelBindingKind;

/// A texture the tick's draws sample: what the tick's list names it, the
/// texture, and all of it.
#[derive(Clone)]
struct TextureSampled {
    resource: NamedResource,
    texture: SurfaceBoundKernelBindingResource,
    subresources: SubresourceRange,
}

/// The textures sampled so far this tick, by the place of each among the
/// list's resources.
#[derive(Default)]
pub(in super::super) struct TexturesSampledByPlace(Vec<Option<TextureSampled>>);

impl TexturesSampledByPlace {
    /// The texture the resource `plan` samples is this tick, resolved through
    /// `textures_resolved` and bound in `bound` the first time any draw
    /// samples that resource.
    fn sampled_by<'list>(
        &mut self,
        host_gpu_context: &GpuContext,
        plan: &KernelBindingPlannedOverTheListsResources,
        surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
        textures_resolved: &mut TexturesResolvedOnce,
        bound: &mut PassListBoundForOneSubmission,
    ) -> Result<TextureSampled> {
        let place = plan.target as usize;
        if let Some(Some(sampled)) = self.0.get(place) {
            return Ok(sampled.clone());
        }
        let surface_id = surface_id_of(plan.target)?;
        let resolved = resolve_surface_bound_kernel_binding_resource(
            host_gpu_context,
            SurfaceBoundKernelBindingKind::SampledTexture,
            &plan.name,
            surface_id,
            textures_resolved,
        )?;
        let SurfaceBoundKernelBindingResource::SampledTexture(registration) = &resolved else {
            unreachable!("a sampled texture resolves to one")
        };
        let sampled = TextureSampled {
            subresources: every_subresource_of(registration.texture()),
            resource: bound
                .resource_of_the_surface(surface_id, BoundResource::Texture(registration.clone())),
            texture: resolved,
        };
        if self.0.len() <= place {
            self.0.resize(place + 1, None);
        }
        self.0[place] = Some(sampled.clone());
        Ok(sampled)
    }

    /// The texture each of `plans` samples this tick, all of them one draw's.
    pub(super) fn sampled_by_one_draw<'plan, 'list>(
        &mut self,
        host_gpu_context: &GpuContext,
        plans: Vec<&'plan KernelBindingPlannedOverTheListsResources>,
        surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
        textures_resolved: &mut TexturesResolvedOnce,
        bound: &mut PassListBoundForOneSubmission,
    ) -> Result<TexturesOneDrawSamples<'plan>> {
        plans
            .into_iter()
            .map(|plan| {
                self.sampled_by(
                    host_gpu_context,
                    plan,
                    surface_id_of,
                    textures_resolved,
                    bound,
                )
                .map(|sampled| (plan, sampled))
            })
            .collect::<Result<_>>()
            .map(TexturesOneDrawSamples)
    }
}

/// The bindings of one draw that sample a texture, and the rest of them.
/// Beside a storage image every binding is one of the rest, each resolved on
/// its own to be compared with it.
pub(super) fn textures_sampled_and_the_rest(
    plans: &[KernelBindingPlannedOverTheListsResources],
) -> (
    Vec<&KernelBindingPlannedOverTheListsResources>,
    Vec<&KernelBindingPlannedOverTheListsResources>,
) {
    let binds_a_storage_image = plans
        .iter()
        .any(|plan| plan.kind == SurfaceBoundKernelBindingKind::StorageImage);
    plans.iter().partition(|plan| {
        !binds_a_storage_image && plan.kind == SurfaceBoundKernelBindingKind::SampledTexture
    })
}

/// The textures one draw samples, each with the binding sampling it, in the
/// order its kernel's bindings are planned in.
pub(super) struct TexturesOneDrawSamples<'plan>(
    Vec<(
        &'plan KernelBindingPlannedOverTheListsResources,
        TextureSampled,
    )>,
);

impl<'plan> TexturesOneDrawSamples<'plan> {
    /// The first binding sampling a texture `is_it` tells.
    pub(super) fn sampling_one_that(
        &self,
        is_it: impl Fn(&SurfaceBoundKernelBindingResource) -> bool,
    ) -> Option<&'plan KernelBindingPlannedOverTheListsResources> {
        let mut sampled = self.0.iter();
        sampled
            .find(|(_, sampled)| is_it(&sampled.texture))
            .map(|(plan, _)| *plan)
    }

    /// The draw's reading of each, in the stages `stages_reading` tells of a
    /// binding.
    pub(super) fn read_in(
        &self,
        stages_reading: &dyn Fn(u32) -> PassStages,
    ) -> Vec<ResourceAccess> {
        let mut accesses = Vec::with_capacity(self.0.len());
        for of_one_binding in self
            .0
            .chunk_by(|(one, _), (next, _)| one.binding_slot == next.binding_slot)
        {
            let binding = of_one_binding[0].0.binding_slot;
            let stages = stages_reading(binding);
            accesses.extend(of_one_binding.iter().map(|(plan, sampled)| {
                let element = plan.element;
                let usage = AccessUsage::SampledRead { binding, element };
                ResourceAccess::of(sampled.resource, usage, stages)
                    .of_subresources(sampled.subresources.clone())
            }));
        }
        accesses
    }
}
