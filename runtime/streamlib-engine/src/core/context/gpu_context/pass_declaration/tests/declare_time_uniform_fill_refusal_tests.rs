// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A uniform buffer fill its kernel does not declare, refused as the pass is
//! pushed, by name.

use std::sync::Arc;

use super::super::{
    ComputePass, DeclaredKernel, KernelBindingInterface, KernelBindingKind, KernelInterface,
    PassDeclaration, PassDeclarationRefused, PassKind, PassStages, UniformBufferFill,
};
use super::color_target_cleared;
use super::full_screen_raster_pass;
use super::refusal_test_list::{a_list, refused};

/// A kernel sampling a texture at binding 0 and reading a uniform buffer at
/// binding 1, both in `stages`.
fn a_kernel_with_a_uniform_buffer(stages: PassStages) -> DeclaredKernel {
    DeclaredKernel {
        kernel_id: "lit".to_owned(),
        interface: Arc::new(KernelInterface {
            bindings: vec![
                KernelBindingInterface {
                    binding: 0,
                    name: Some("picture".to_owned()),
                    kind: KernelBindingKind::SampledTexture,
                    stages,
                    count: 1,
                },
                KernelBindingInterface {
                    binding: 1,
                    name: Some("lights".to_owned()),
                    kind: KernelBindingKind::UniformBuffer,
                    stages,
                    count: 1,
                },
            ],
        }),
    }
}

/// Each binding of `bindings` filled with sixteen bytes.
fn fills_of(bindings: &[u32]) -> Vec<UniformBufferFill> {
    bindings
        .iter()
        .map(|binding| UniformBufferFill {
            binding: *binding,
            bytes: vec![0; 16],
        })
        .collect()
}

/// A raster pass `name` drawing into the refusal list's picture and filling
/// the uniform buffers at `filled_bindings`.
fn a_raster_pass_filling(name: &str, filled_bindings: &[u32]) -> PassDeclaration {
    let (_, declared) = a_list();
    let mut pass = full_screen_raster_pass(
        name,
        a_kernel_with_a_uniform_buffer(PassStages::FRAGMENT_SHADER),
        vec![color_target_cleared(declared.picture, 0)],
    );
    if let PassKind::Raster(raster) = &mut pass.kind {
        raster.uniform_buffers = fills_of(filled_bindings);
    }
    pass
}

#[test]
fn a_uniform_fill_of_a_binding_the_kernel_declares_as_a_uniform_buffer_is_accepted() {
    let (mut list, _) = a_list();
    list.push(a_raster_pass_filling("lit", &[1]))
        .expect("binding 1 is the kernel's uniform buffer");
}

#[test]
fn a_uniform_fill_of_a_binding_the_kernel_does_not_declare_is_refused() {
    let (mut list, _) = a_list();
    let refusal = refused(&mut list, a_raster_pass_filling("filling nothing", &[7]));
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::UniformFillOfABindingTheKernelDoesNotDeclare { binding: 7, .. }
        ),
        "{refusal}"
    );
}

#[test]
fn a_uniform_fill_of_a_binding_of_another_kind_is_refused() {
    let (mut list, _) = a_list();
    let refusal = refused(&mut list, a_raster_pass_filling("filling a sampler", &[0]));
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::UniformFillOfABindingOfAnotherKind {
                declared_kind: KernelBindingKind::SampledTexture,
                ..
            }
        ),
        "{refusal}"
    );
    assert!(refusal.to_string().contains("`picture`"), "{refusal}");
}

#[test]
fn a_uniform_buffer_filled_twice_is_refused() {
    let (mut list, _) = a_list();
    let refusal = refused(&mut list, a_raster_pass_filling("filled twice", &[1, 1]));
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::UniformBufferFilledTwice { .. }
        ),
        "{refusal}"
    );
    assert!(refusal.to_string().contains("`lights`"), "{refusal}");
}

#[test]
fn a_compute_pass_s_uniform_fills_are_checked_as_a_raster_pass_s_are() {
    let (mut list, _) = a_list();
    let compute_pass = |name: &str, filled_bindings: &[u32]| PassDeclaration {
        name: name.to_owned(),
        kind: PassKind::Compute(ComputePass {
            kernel: a_kernel_with_a_uniform_buffer(PassStages::COMPUTE_SHADER),
            group_count: [1, 1, 1],
            push_constants: Vec::new(),
            uniform_buffers: fills_of(filled_bindings),
            acceleration_structures: Vec::new(),
        }),
        accesses: Vec::new(),
    };
    list.push(compute_pass("lit compute", &[1]))
        .expect("binding 1 is the kernel's uniform buffer");
    let refusal = refused(&mut list, compute_pass("compute filling a sampler", &[0]));
    assert!(
        matches!(
            refusal,
            PassDeclarationRefused::UniformFillOfABindingOfAnotherKind { .. }
        ),
        "{refusal}"
    );
}
