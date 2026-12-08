// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::{KernelBindingSamplerChoice, SamplerDescriptor, apply_kernel_binding_sampler_choices};

/// A binding as the helper sees one: its shader name, whether it reads
/// through a sampler, and the sampler it reads through.
struct Binding {
    name: Option<&'static str>,
    samples: bool,
    sampler: SamplerDescriptor,
}

fn bindings() -> Vec<Binding> {
    vec![
        Binding {
            name: Some("floor_texture"),
            samples: true,
            sampler: SamplerDescriptor::LINEAR_CLAMP,
        },
        Binding {
            name: Some("output_image"),
            samples: false,
            sampler: SamplerDescriptor::LINEAR_CLAMP,
        },
    ]
}

fn nearest_for(binding_name: &str) -> KernelBindingSamplerChoice {
    KernelBindingSamplerChoice {
        binding_name: binding_name.to_string(),
        sampler: SamplerDescriptor::NEAREST_CLAMP,
    }
}

fn applied(
    bindings: &mut [Binding],
    choices: &[KernelBindingSamplerChoice],
) -> crate::core::Result<()> {
    apply_kernel_binding_sampler_choices(
        "graphics",
        bindings,
        choices,
        |binding| binding.name,
        |binding| binding.samples,
        |binding, sampler| binding.sampler = sampler,
    )
}

#[test]
fn a_choice_sets_the_sampler_of_the_binding_it_names_and_no_other() {
    let mut bindings = bindings();
    applied(&mut bindings, &[nearest_for("floor_texture")]).unwrap();
    assert_eq!(bindings[0].sampler, SamplerDescriptor::NEAREST_CLAMP);
    assert_eq!(bindings[1].sampler, SamplerDescriptor::LINEAR_CLAMP);
}

#[test]
fn a_choice_for_an_undeclared_binding_a_binding_twice_or_a_storage_binding_is_refused() {
    let refusal = |choices: &[KernelBindingSamplerChoice]| {
        applied(&mut bindings(), choices).unwrap_err().to_string()
    };
    let undeclared = refusal(&[nearest_for("wall_texture")]);
    assert!(
        undeclared.contains("`wall_texture`") && undeclared.contains("do not declare"),
        "{undeclared}"
    );
    let twice = refusal(&[nearest_for("floor_texture"), nearest_for("floor_texture")]);
    assert!(twice.contains("twice"), "{twice}");
    let storage = refusal(&[nearest_for("output_image")]);
    assert!(
        storage.contains("`output_image`") && storage.contains("only a Sampler2D binding"),
        "{storage}"
    );
}
