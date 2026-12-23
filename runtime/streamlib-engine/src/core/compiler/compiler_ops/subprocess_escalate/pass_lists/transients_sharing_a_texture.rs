// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The transients of a retained program held in one texture: those of one
//! descriptor and extent rule no two of which hold anything at once, so a
//! program holds as many textures of a shape as its passes need at one point
//! and not one for each transient, and draws through those the other nodes of
//! its project draw through.

use std::collections::HashMap;

use super::frame_program_declared::{PassDeclared, PassKindDeclared, SelectorDeclared};
use super::resources_of_a_list::ResourceDeclared;
use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_request::{
    EscalateRequestExtentRule, EscalateRequestPassTarget, EscalateRequestTargetLoadOp,
};
use crate::core::context::HeldForThePassListsAs;
use crate::core::context::pass_declaration::DeclaredTextureDescriptor;

/// The passes from the first that names a transient to the last, by their
/// places in the program.
#[derive(Clone, Copy)]
struct PassesATransientHoldsThrough {
    first: usize,
    last: usize,
}

/// One texture transients share, held under the name of the first of them.
struct TextureShared {
    held_under: String,
    extent_rule: EscalateRequestExtentRule,
    descriptor: DeclaredTextureDescriptor,
    /// The last pass naming any transient held in it.
    free_after: usize,
}

/// Hold each transient of `resources` whose every pixel a frame draws before
/// anything reads it in the texture of an earlier one of its descriptor and
/// extent rule no later pass names, where there is one, and each of those
/// textures as one the nodes of the project share. A transient that could
/// read what an earlier frame, or another node's, left keeps a texture of its
/// own.
pub(super) fn hold_transients_no_two_passes_need_at_once_in_one_texture(
    resources: &mut [ResourceDeclared],
    passes: &[PassDeclared],
    selectors: &[SelectorDeclared],
) {
    let mut held_by_the_order_of_their_first_pass: Vec<(PassesATransientHoldsThrough, String)> =
        passes_naming_each_transient(resources, passes, selectors)
            .into_iter()
            .filter_map(|(name, naming)| {
                let holds_through = PassesATransientHoldsThrough {
                    first: *naming.first()?,
                    last: *naming.last()?,
                };
                every_frame_draws_all_of_it_first(&name, &naming, resources, passes, selectors)
                    .then_some((holds_through, name))
            })
            .collect();
    held_by_the_order_of_their_first_pass.sort_by(|(one, one_name), (next, next_name)| {
        (one.first, one_name).cmp(&(next.first, next_name))
    });

    let mut textures: Vec<TextureShared> = Vec::new();
    let mut held_under_by_name: HashMap<String, String> = HashMap::new();
    for (holds_through, name) in held_by_the_order_of_their_first_pass {
        let Some((extent_rule, descriptor)) =
            resources.iter().find_map(|resource| match resource {
                ResourceDeclared::Transient {
                    name: named,
                    extent_rule,
                    descriptor,
                    ..
                } if *named == name => Some((*extent_rule, *descriptor)),
                _ => None,
            })
        else {
            continue;
        };
        match textures.iter_mut().find(|texture| {
            texture.free_after < holds_through.first
                && texture.extent_rule == extent_rule
                && texture.descriptor == descriptor
        }) {
            Some(texture) => {
                texture.free_after = holds_through.last;
                held_under_by_name.insert(name, texture.held_under.clone());
            }
            None => {
                held_under_by_name.insert(name.clone(), name.clone());
                textures.push(TextureShared {
                    held_under: name,
                    extent_rule,
                    descriptor,
                    free_after: holds_through.last,
                });
            }
        }
    }
    for resource in resources {
        if let ResourceDeclared::Transient {
            name,
            held_under,
            held_as,
            ..
        } = resource
            && let Some(shared) = held_under_by_name.get(name)
        {
            held_under.clone_from(shared);
            *held_as = HeldForThePassListsAs::TransientOfTheProject;
        }
    }
}

/// The places of the passes naming each transient of `resources`, by its
/// name, in the program's order; a selector's pass names every candidate it
/// chooses among.
fn passes_naming_each_transient(
    resources: &[ResourceDeclared],
    passes: &[PassDeclared],
    selectors: &[SelectorDeclared],
) -> HashMap<String, Vec<usize>> {
    let mut naming: HashMap<String, Vec<usize>> = HashMap::new();
    for (place, pass) in passes.iter().enumerate() {
        let chosen_among = selectors
            .iter()
            .filter(|selector| selector.pass == place)
            .flat_map(SelectorDeclared::candidates);
        for resource in pass
            .pass
            .places_in_the_list_named()
            .into_iter()
            .chain(chosen_among)
        {
            if let Some(name) = transient_at(resources, resource) {
                let naming = naming.entry(name.to_string()).or_default();
                if naming.last() != Some(&place) {
                    naming.push(place);
                }
            }
        }
    }
    naming
}

/// The name of the transient at `resource`; `None` for any other resource.
fn transient_at(resources: &[ResourceDeclared], resource: u32) -> Option<&str> {
    match resources.get(resource as usize)? {
        ResourceDeclared::Transient { name, .. } => Some(name),
        _ => None,
    }
}

/// Whether every frame that runs any of `naming`, the passes naming the
/// transient `name`, runs the first of them, and that one draws every pixel
/// of it: names it once, as a target no selector chooses, keeps nothing the
/// target held, and renders over all of it.
fn every_frame_draws_all_of_it_first(
    name: &str,
    naming: &[usize],
    resources: &[ResourceDeclared],
    passes: &[PassDeclared],
    selectors: &[SelectorDeclared],
) -> bool {
    let is_it = |resource: u32| transient_at(resources, resource) == Some(name);
    let Some(first_place) = naming.first().copied() else {
        return false;
    };
    let Some(first) = passes.get(first_place) else {
        return false;
    };
    let PassKindDeclared::Draw { draw, .. } = &first.pass else {
        return false;
    };
    let runs_whenever_they_do = first.enable_bit.is_none()
        || naming.iter().all(|place| {
            passes
                .get(*place)
                .is_some_and(|pass| pass.enable_bit == first.enable_bit)
        });
    let a_selector_chooses_it = selectors
        .iter()
        .filter(|selector| selector.pass == first_place)
        .flat_map(SelectorDeclared::candidates)
        .any(is_it);
    let named_by_the_first = first
        .pass
        .places_in_the_list_named()
        .into_iter()
        .filter(|resource| is_it(*resource))
        .count();
    let keeps_nothing_it_held = |target: &EscalateRequestPassTarget| {
        is_it(target.resource) && target.load != EscalateRequestTargetLoadOp::Load
    };
    let renders_over_all_of_it = resources.iter().any(|resource| {
        matches!(
            resource,
            ResourceDeclared::Transient { name: named, extent_rule, .. }
                if named == name && *extent_rule == draw.render_area
        )
    });
    runs_whenever_they_do
        && !a_selector_chooses_it
        && named_by_the_first == 1
        && renders_over_all_of_it
        && draw
            .color_targets
            .iter()
            .chain(&draw.depth_target)
            .any(keeps_nothing_it_held)
}
