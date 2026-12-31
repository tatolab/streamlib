// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use rspirv_reflect::rspirv::binary::Assemble;
use rspirv_reflect::rspirv::dr::{Builder, Instruction, Module, Operand, load_words};
use rspirv_reflect::spirv::{
    AddressingModel, Decoration, ExecutionModel, FunctionControl, MemoryModel, Op, StorageClass,
};

use super::spirv_counting_the_rays_it_traces::{
    DESCRIPTOR_SET_OF_THE_RAY_COUNT, spirv_counting_the_rays_it_traces,
};
use super::spirv_module_rewriting_for_tests::move_binding_to_another_descriptor_set_in_spirv_module;
use super::{DEFAULT_SHADER_ENTRY_POINT, ShaderCompilationTargetStage, SlangShaderSourceCompiler};

/// Starts a ray query in two places, one of them in a loop.
const TRACES_IN_TWO_PLACES_SLANG: &str = "\
[[vk::binding(0, 0)]] RaytracingAccelerationStructure scene;
[[vk::binding(1, 0)]] RWStructuredBuffer<float> met;
float along(float3 from, float3 way) {
    RayDesc ray = { from, 0.0, way, 10.0 };
    RayQuery<RAY_FLAG_FORCE_OPAQUE> query;
    query.TraceRayInline(scene, RAY_FLAG_NONE, 0xff, ray);
    query.Proceed();
    return query.CommittedRayT();
}
[numthreads(4, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) {
    float sum = along(float3(0.0), float3(0.0, 0.0, 1.0));
    RayQuery<RAY_FLAG_NONE> query;
    for (uint index = 0; index < invocation.x; index++) {
        RayDesc ray = { float3(index), 0.0, float3(0.0, 1.0, 0.0), 10.0 };
        query.TraceRayInline(scene, RAY_FLAG_NONE, 0xff, ray);
        while (query.Proceed()) query.CommitNonOpaqueTriangleHit();
        sum += query.CommittedRayT();
    }
    met[invocation.x] = sum;
}
";

const TRACES_NONE_SLANG: &str = "\
[[vk::binding(0, 0)]] RWStructuredBuffer<uint> doubled;
[numthreads(4, 1, 1)]
void main(uint3 invocation : SV_DispatchThreadID) { doubled[invocation.x] *= 2; }
";

fn compiled(source: &str) -> Vec<u8> {
    SlangShaderSourceCompiler::new()
        .compile_or_reuse(
            source,
            ShaderCompilationTargetStage::Compute,
            DEFAULT_SHADER_ENTRY_POINT,
            "counted",
        )
        .expect("the shader compiles")
        .to_vec()
}

fn words_of(spirv: &[u8]) -> Vec<u32> {
    let words = spirv.as_chunks::<4>().0;
    words.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

fn instructions_in_the_functions_of(module: &Module) -> Vec<&Instruction> {
    let blocks = module
        .functions
        .iter()
        .flat_map(|function| &function.blocks);
    blocks.flat_map(|block| &block.instructions).collect()
}

/// Fail-without-fix: count a query where it goes on, and not where it starts, and the loop's
/// `Proceed` counts one ray more than once.
#[test]
fn every_ray_query_adds_one_to_the_count_right_before_it_starts() {
    let spirv = words_of(&compiled(TRACES_IN_TWO_PLACES_SLANG));
    let counting = spirv_counting_the_rays_it_traces(&spirv).expect("the shader traces rays");
    let [before, after] = [&spirv, &counting].map(|words| load_words(words).expect("it parses"));

    let instructions = instructions_in_the_functions_of(&after);
    let starts: Vec<_> = (0..instructions.len())
        .filter(|&at| instructions[at].class.opcode == Op::RayQueryInitializeKHR)
        .collect();
    assert!(starts.len() >= 2, "{} queries", starts.len());
    for start in &starts {
        assert_eq!(instructions[start - 1].class.opcode, Op::AtomicIAdd);
        assert_eq!(instructions[start - 2].class.opcode, Op::AccessChain);
    }
    assert_eq!(
        instructions.len(),
        instructions_in_the_functions_of(&before).len() + 2 * starts.len(),
        "nothing else is added to what the shader does"
    );
}

#[test]
fn the_count_is_one_variable_the_entry_point_names_and_the_module_declares_its_word_once() {
    let spirv = words_of(&compiled(TRACES_IN_TWO_PLACES_SLANG));
    let counting = spirv_counting_the_rays_it_traces(&spirv).expect("the shader traces rays");
    let module = load_words(&counting).expect("it parses");

    let count = module
        .types_global_values
        .iter()
        .rev()
        .find(|global| global.class.opcode == Op::Variable)
        .expect("the count is a variable");
    assert_eq!(
        count.operands[0],
        Operand::StorageClass(StorageClass::StorageBuffer)
    );
    let named = Operand::IdRef(count.result_id.expect("a variable has an id"));
    assert!(module.entry_points[0].operands.contains(&named));
    let unsigned_words = module
        .types_global_values
        .iter()
        .filter(|global| {
            global.class.opcode == Op::TypeInt
                && global.operands == [Operand::LiteralBit32(32), Operand::LiteralBit32(0)]
        })
        .count();
    assert_eq!(unsigned_words, 1);
    let highest_id = module
        .all_inst_iter()
        .filter_map(|instruction| instruction.result_id)
        .max();
    assert!(module.header.expect("a header").bound > highest_id.expect("ids"));
}

#[test]
fn a_shader_that_traces_none_or_has_something_in_the_count_s_set_is_left_alone() {
    let traces_none = words_of(&compiled(TRACES_NONE_SLANG));
    assert_eq!(spirv_counting_the_rays_it_traces(&traces_none), None);
    let in_the_way = words_of(&move_binding_to_another_descriptor_set_in_spirv_module(
        &compiled(TRACES_IN_TWO_PLACES_SLANG),
        0,
        DESCRIPTOR_SET_OF_THE_RAY_COUNT,
    ));
    assert_eq!(spirv_counting_the_rays_it_traces(&in_the_way), None);
}

/// A module that starts one ray query, declares no 32-bit unsigned type and has
/// `memory_model`, of SPIR-V 1.`minor`.
fn a_module_without_an_unsigned_word(minor: u8, memory_model: MemoryModel) -> Vec<u32> {
    let mut builder = Builder::new();
    builder.set_version(1, minor);
    builder.memory_model(AddressingModel::Logical, memory_model);
    let nothing = builder.type_void();
    let scene = builder.type_acceleration_structure_khr();
    let pointer = builder.type_pointer(None, StorageClass::UniformConstant, scene);
    let scene = builder.variable(pointer, None, StorageClass::UniformConstant, None);
    builder.decorate(scene, Decoration::Binding, [Operand::LiteralBit32(0)]);
    let takes_nothing = builder.type_function(nothing, []);
    let main = builder
        .begin_function(nothing, None, FunctionControl::NONE, takes_nothing)
        .unwrap();
    builder.entry_point(ExecutionModel::GLCompute, main, "main", []);
    builder.begin_block(None).unwrap();
    // What the query is given is not read here, so one id stands for it all.
    let given = scene;
    builder
        .ray_query_initialize_khr(given, given, given, given, given, given, given, given)
        .unwrap();
    builder.ret().unwrap();
    builder.end_function().unwrap();
    builder.module().assemble()
}

/// Fail-without-fix: name the count in an entry point before SPIR-V 1.4, or count at the device's
/// scope under the Vulkan memory model, and a driver may refuse the module.
#[test]
fn the_count_follows_the_module_s_version_and_memory_model() {
    const DEVICE_SCOPE: u32 = 1;
    const QUEUE_FAMILY_SCOPE: u32 = 5;
    for (minor, memory_model, named_by_the_entry_point, scope) in [
        (3, MemoryModel::GLSL450, 0, DEVICE_SCOPE),
        (4, MemoryModel::GLSL450, 1, DEVICE_SCOPE),
        (6, MemoryModel::Vulkan, 1, QUEUE_FAMILY_SCOPE),
    ] {
        let module = a_module_without_an_unsigned_word(minor, memory_model);
        let counting = spirv_counting_the_rays_it_traces(&module).expect("it traces rays");
        let counting = load_words(&counting).expect("it parses");
        let given = counting.entry_points[0].operands.len()
            - load_words(&module).unwrap().entry_points[0].operands.len();
        assert_eq!(given, named_by_the_entry_point, "SPIR-V 1.{minor}");
        let add = instructions_in_the_functions_of(&counting)
            .into_iter()
            .find(|instruction| instruction.class.opcode == Op::AtomicIAdd)
            .expect("the ray is counted");
        let globals = &counting.types_global_values;
        let defined_by = |id| globals.iter().find(|global| global.result_id == Some(id));
        let word = defined_by(add.result_type.unwrap()).expect("the word is declared");
        assert_eq!(word.class.opcode, Op::TypeInt);
        let Operand::IdScope(at) = add.operands[1] else {
            panic!("an atomic's scope is an id: {add:?}");
        };
        assert_eq!(
            defined_by(at).unwrap().operands,
            [Operand::LiteralBit32(scope)]
        );
    }
    let too_old = a_module_without_an_unsigned_word(2, MemoryModel::GLSL450);
    assert_eq!(spirv_counting_the_rays_it_traces(&too_old), None);
}
