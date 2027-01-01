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
    /// Resolve the texture the resource `plan` samples is this tick through
    /// `textures_resolved`, and bind it in `bound`, the first time any draw
    /// samples that resource.
    fn resolve_the_texture_of<'list>(
        &mut self,
        host_gpu_context: &GpuContext,
        plan: &KernelBindingPlannedOverTheListsResources,
        surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
        textures_resolved: &mut TexturesResolvedOnce,
        bound: &mut PassListBoundForOneSubmission,
    ) -> Result<()> {
        let place = plan.target as usize;
        if let Some(Some(_)) = self.0.get(place) {
            return Ok(());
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
        self.0[place] = Some(sampled);
        Ok(())
    }

    /// The texture each of `plans` samples this tick, all of them one draw's.
    pub(super) fn sampled_by_one_draw<'draw, 'list>(
        &'draw mut self,
        host_gpu_context: &GpuContext,
        plans: Vec<&'draw KernelBindingPlannedOverTheListsResources>,
        surface_id_of: &dyn Fn(u32) -> Result<&'list str>,
        textures_resolved: &mut TexturesResolvedOnce,
        bound: &mut PassListBoundForOneSubmission,
    ) -> Result<TexturesOneDrawSamples<'draw>> {
        for plan in &plans {
            self.resolve_the_texture_of(
                host_gpu_context,
                plan,
                surface_id_of,
                textures_resolved,
                bound,
            )?;
        }
        Ok(TexturesOneDrawSamples {
            plans,
            sampled: self,
        })
    }

    /// The texture `plan` samples, resolved before.
    fn of(&self, plan: &KernelBindingPlannedOverTheListsResources) -> &TextureSampled {
        self.0[plan.target as usize]
            .as_ref()
            .expect("the texture of each binding of a draw is resolved before it is read")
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

/// The vertex and index buffers and the targets most draws name at most.
const BUFFERS_AND_TARGETS_OF_MOST_DRAWS: usize = 8;

/// The textures one draw samples, by the bindings sampling them, in the order
/// its kernel's bindings are planned in.
pub(super) struct TexturesOneDrawSamples<'draw> {
    plans: Vec<&'draw KernelBindingPlannedOverTheListsResources>,
    sampled: &'draw TexturesSampledByPlace,
}

impl<'draw> TexturesOneDrawSamples<'draw> {
    /// The first binding sampling a texture `is_it` tells.
    pub(super) fn sampling_one_that(
        &self,
        is_it: impl Fn(&SurfaceBoundKernelBindingResource) -> bool,
    ) -> Option<&'draw KernelBindingPlannedOverTheListsResources> {
        let mut plans = self.plans.iter().copied();
        plans.find(|plan| is_it(&self.sampled.of(plan).texture))
    }

    /// The draw's reading of each, in the stages `stages_reading` tells of a
    /// binding, with room after them for the draw's `other_bindings`, its
    /// buffers and its targets.
    pub(super) fn read_in(
        &self,
        stages_reading: &dyn Fn(u32) -> PassStages,
        other_bindings: usize,
    ) -> Vec<ResourceAccess> {
        let mut accesses = Vec::with_capacity(
            self.plans.len() + other_bindings + BUFFERS_AND_TARGETS_OF_MOST_DRAWS,
        );
        for of_one_binding in self
            .plans
            .chunk_by(|one, next| one.binding_slot == next.binding_slot)
        {
            let binding = of_one_binding[0].binding_slot;
            let stages = stages_reading(binding);
            accesses.extend(of_one_binding.iter().map(|plan| {
                let sampled = self.sampled.of(plan);
                let element = plan.element;
                let usage = AccessUsage::SampledRead { binding, element };
                ResourceAccess::of(sampled.resource, usage, stages)
                    .of_subresources(sampled.subresources.clone())
            }));
        }
        accesses
    }
}
