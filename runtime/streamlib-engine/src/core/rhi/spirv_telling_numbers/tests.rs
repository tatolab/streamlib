// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use rspirv_reflect::rspirv::dr::{Module, load_words};
use rspirv_reflect::spirv::{ExecutionMode, Op};

use super::{spirv_adding_up_what_it_tells, spirv_without_what_it_prints};
use crate::core::rhi::{
    DEFAULT_SHADER_ENTRY_POINT, ShaderCompilationTargetStage, SlangShaderSourceCompiler,
};

/// Tells two numbers, one of them in two places, prints a line, and tells one that is no `uint`.
const TELLS_TWO_SLANG: &str = "\
float4 main(float4 at : SV_Position) : SV_Target {
    uint across = uint(at.x);
    printf(\"tells lights: %u\", across);
    printf(\"at %u\", across);
    printf(\"tells height: %f\", at.y);
    if (at.y > 8.0) printf(\"tells low lights: %u\", across * 2);
    else printf(\"tells lights: %u\", across + 1);
    LEAVES_OUT
    return float4(across);
}
";

fn words_of(slang: &str) -> Vec<u32> {
    let spirv = SlangShaderSourceCompiler::new()
        .compile_or_reuse(
            slang,
            ShaderCompilationTargetStage::Fragment,
            DEFAULT_SHADER_ENTRY_POINT,
            "telling",
        )
        .expect("the shader compiles");
    let words = spirv.as_chunks::<4>().0;
    words.iter().map(|word| u32::from_le_bytes(*word)).collect()
}

fn how_many(module: &Module, op: Op) -> usize {
    module
        .all_inst_iter()
        .filter(|instruction| instruction.class.opcode == op)
        .count()
}

fn tests_depth_first(module: &Module) -> bool {
    module.execution_modes.iter().any(|mode| {
        mode.operands.iter().any(|operand| {
            *operand
                == rspirv_reflect::rspirv::dr::Operand::ExecutionMode(
                    ExecutionMode::EarlyFragmentTests,
                )
        })
    })
}

#[test]
fn a_shader_adds_up_each_number_it_tells_by_its_name_and_prints_nothing() {
    let spirv = words_of(&TELLS_TWO_SLANG.replace("LEAVES_OUT", ""));
    let adding_up = spirv_adding_up_what_it_tells(&spirv, true).expect("it tells numbers");
    assert_eq!(
        adding_up
            .names
            .iter()
            .map(|name| &**name)
            .collect::<Vec<_>>(),
        ["lights", "low lights"]
    );
    let module = load_words(&adding_up.spirv).expect("it parses");
    assert_eq!(how_many(&module, Op::AtomicUMax), 3);
    assert_eq!(how_many(&module, Op::AtomicIAdd), 9);
    assert!(tests_depth_first(&module));

    let printing_nothing = spirv_without_what_it_prints(&spirv).expect("it prints");
    for spirv in [&adding_up.spirv, &printing_nothing] {
        let module = load_words(spirv).expect("it parses");
        assert!(
            module
                .ext_inst_imports
                .iter()
                .all(|import| { !format!("{import:?}").contains("DebugPrintf") })
        );
        assert_eq!(how_many(&module, Op::ExtInst), 0);
    }
    assert_eq!(
        load_words(&printing_nothing).unwrap().header.unwrap().bound,
        spirv[3]
    );
}

#[test]
fn a_shader_that_leaves_pixels_out_tests_their_depth_first_only_where_it_writes_none() {
    let spirv = words_of(&TELLS_TWO_SLANG.replace("LEAVES_OUT", "if (across > 9) discard;"));
    for writes_depth in [false, true] {
        let adding_up = spirv_adding_up_what_it_tells(&spirv, writes_depth).expect("it tells");
        let module = load_words(&adding_up.spirv).expect("it parses");
        assert_eq!(tests_depth_first(&module), !writes_depth);
    }
}

#[test]
fn a_shader_that_prints_nothing_is_left_alone() {
    let spirv = words_of("float4 main() : SV_Target { return float4(1.0); }");
    assert_eq!(spirv_without_what_it_prints(&spirv), None);
    assert!(spirv_adding_up_what_it_tells(&spirv, false).is_none());
    let prints = words_of(
        "float4 main(float4 at : SV_Position) : SV_Target { printf(\"at %u\", uint(at.x)); return at; }",
    );
    assert!(spirv_without_what_it_prints(&prints).is_some());
    assert!(spirv_adding_up_what_it_tells(&prints, false).is_none());
}
