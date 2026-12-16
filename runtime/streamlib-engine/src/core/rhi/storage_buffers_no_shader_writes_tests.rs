// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use rspirv_reflect::rspirv::dr::{Builder, Operand};
use rspirv_reflect::spirv::{Decoration, StorageClass};

use super::storage_buffers_no_shader_writes::storage_buffers_declared_never_written_in_set_0;

/// A storage buffer variable at `binding` of set 0, over a block of one
/// runtime array of `element`, answered with the variable and the block.
fn storage_buffer_at(builder: &mut Builder, binding: u32, element: u32) -> (u32, u32) {
    let runtime_array = builder.type_runtime_array(element);
    let block = builder.type_struct([runtime_array]);
    builder.decorate(block, Decoration::Block, []);
    let pointer = builder.type_pointer(None, StorageClass::StorageBuffer, block);
    let variable = builder.variable(pointer, None, StorageClass::StorageBuffer, None);
    builder.decorate(
        variable,
        Decoration::DescriptorSet,
        [Operand::LiteralBit32(0)],
    );
    builder.decorate(
        variable,
        Decoration::Binding,
        [Operand::LiteralBit32(binding)],
    );
    (variable, block)
}

#[test]
fn a_buffer_decorated_non_writable_on_its_variable_or_every_member_is_never_written() {
    let mut builder = Builder::new();
    let float = builder.type_float(32);
    let signed = builder.type_int(32, 1);
    let unsigned = builder.type_int(32, 0);
    let (read_through_its_variable, _) = storage_buffer_at(&mut builder, 0, float);
    builder.decorate(read_through_its_variable, Decoration::NonWritable, []);
    let (_, read_through_its_members) = storage_buffer_at(&mut builder, 1, signed);
    builder.member_decorate(read_through_its_members, 0, Decoration::NonWritable, []);
    let _written = storage_buffer_at(&mut builder, 2, unsigned);

    let never_written = storage_buffers_declared_never_written_in_set_0(&builder.module());

    assert_eq!(
        never_written.into_iter().collect::<Vec<_>>(),
        vec![0, 1],
        "a buffer decorated NonWritable on its variable (binding 0) or on every member \
         (binding 1) is never written; an undecorated one (binding 2) may be"
    );
}

#[test]
fn a_binding_two_variables_alias_is_never_written_only_when_neither_may_be_written() {
    let mut builder = Builder::new();
    let float = builder.type_float(32);
    let signed = builder.type_int(32, 1);
    let unsigned = builder.type_int(32, 0);
    let double = builder.type_float(64);
    let (only_read, _) = storage_buffer_at(&mut builder, 0, float);
    builder.decorate(only_read, Decoration::NonWritable, []);
    let _written_through_its_alias = storage_buffer_at(&mut builder, 0, signed);
    let (read_through_one, _) = storage_buffer_at(&mut builder, 1, unsigned);
    builder.decorate(read_through_one, Decoration::NonWritable, []);
    let (read_through_the_other, _) = storage_buffer_at(&mut builder, 1, double);
    builder.decorate(read_through_the_other, Decoration::NonWritable, []);

    let never_written = storage_buffers_declared_never_written_in_set_0(&builder.module());

    assert_eq!(
        never_written.into_iter().collect::<Vec<_>>(),
        vec![1],
        "binding 0 aliases a NonWritable variable and a writable one, so it may be written; \
         binding 1 aliases two NonWritable variables, so it is never written"
    );
}
