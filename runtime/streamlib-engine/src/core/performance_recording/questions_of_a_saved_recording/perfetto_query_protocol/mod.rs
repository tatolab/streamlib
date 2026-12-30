// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The messages Perfetto's `trace_processor_shell server stdio` takes a question in and answers it
//! in, from `protos/perfetto/trace_processor/trace_processor.proto` in Perfetto's repository.

use super::super::protobuf_message::{
    ProtobufFieldValue, ProtobufMessage, packed_varints_of, protobuf_fields_of,
};

/// `TraceProcessorRpcStream.msg`.
const MESSAGE_OF_THE_STREAM: u64 = 1;

/// `TraceProcessorRpc`.
mod rpc_field {
    pub(super) const FATAL_ERROR: u64 = 5;
    pub(super) const REQUEST: u64 = 2;
    pub(super) const QUERY_ARGS: u64 = 103;
    pub(super) const QUERY_RESULT: u64 = 203;
}

/// `TraceProcessorRpc.TraceProcessorMethod.TPM_QUERY_STREAMING`.
const METHOD_QUERY: u64 = 3;

/// `QueryArgs.sql_query`.
const SQL_OF_A_QUERY: u64 = 1;

/// `QueryResult`.
mod query_result_field {
    pub(super) const COLUMN_NAMES: u64 = 1;
    pub(super) const ERROR: u64 = 2;
    pub(super) const BATCH: u64 = 3;
}

/// `QueryResult.CellsBatch`.
mod cells_batch_field {
    pub(super) const CELLS: u64 = 1;
    pub(super) const VARINT_CELLS: u64 = 2;
    pub(super) const FLOAT64_CELLS: u64 = 3;
    pub(super) const STRING_CELLS: u64 = 5;
    pub(super) const IS_LAST_BATCH: u64 = 6;
}

/// `QueryResult.CellsBatch.CellType`.
mod cell_type {
    pub(super) const NULL: u64 = 1;
    pub(super) const VARINT: u64 = 2;
    pub(super) const FLOAT64: u64 = 3;
    pub(super) const STRING: u64 = 4;
    pub(super) const BLOB: u64 = 5;
}

/// One value a query answered. Bytes are answered as nothing.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CellOfAnAnswer {
    Nothing,
    Integer(i64),
    Real(f64),
    Text(String),
}

/// What a query answered.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct RowsAnswered {
    pub(super) columns: Vec<String>,
    pub(super) rows: Vec<Vec<CellOfAnAnswer>>,
}

/// Why a query has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum WhyNoAnswer {
    /// The query is wrong, in the words of Perfetto.
    Refused(String),
    /// What was answered is not a whole answer.
    CutShort,
}

/// The bytes that ask `sql`.
pub(super) fn question_asking(sql: &str) -> Vec<u8> {
    let question = ProtobufMessage::new()
        .with_unsigned(rpc_field::REQUEST, METHOD_QUERY)
        .with_message(
            rpc_field::QUERY_ARGS,
            &ProtobufMessage::new().with_text(SQL_OF_A_QUERY, sql),
        );
    let mut bytes = Vec::new();
    ProtobufMessage::new()
        .with_message(MESSAGE_OF_THE_STREAM, &question)
        .append_to(&mut bytes);
    bytes
}

/// The answer in `bytes`, everything answered to one question.
pub(super) fn answer_in(bytes: &[u8]) -> Result<RowsAnswered, WhyNoAnswer> {
    let mut columns = Vec::new();
    let mut cells = Vec::new();
    let mut is_whole = false;
    for (field, message) in fields_of(bytes)? {
        let (MESSAGE_OF_THE_STREAM, ProtobufFieldValue::Bytes(message)) = (field, message) else {
            continue;
        };
        for part in fields_of(message)? {
            match part {
                (rpc_field::FATAL_ERROR, ProtobufFieldValue::Bytes(failure)) => {
                    return Err(WhyNoAnswer::Refused(text_of(failure)));
                }
                (rpc_field::QUERY_RESULT, ProtobufFieldValue::Bytes(result)) => {
                    is_whole |= append_the_result(result, &mut columns, &mut cells)?;
                }
                _ => {}
            }
        }
    }
    if !is_whole || !cells.len().is_multiple_of(columns.len()) {
        return Err(WhyNoAnswer::CutShort);
    }
    let mut rows = Vec::with_capacity(cells.len() / columns.len().max(1));
    let mut cells = cells.into_iter();
    while cells.len() > 0 {
        rows.push(cells.by_ref().take(columns.len()).collect());
    }
    Ok(RowsAnswered { columns, rows })
}

/// Append the names and cells in the `QueryResult` `result` to `columns` and `cells`, and answer
/// whether it holds the last batch.
fn append_the_result(
    result: &[u8],
    columns: &mut Vec<String>,
    cells: &mut Vec<CellOfAnAnswer>,
) -> Result<bool, WhyNoAnswer> {
    let mut is_last = false;
    for part in fields_of(result)? {
        match part {
            (query_result_field::COLUMN_NAMES, ProtobufFieldValue::Bytes(name)) => {
                columns.push(text_of(name));
            }
            (query_result_field::ERROR, ProtobufFieldValue::Bytes(failure))
                if !failure.is_empty() =>
            {
                return Err(WhyNoAnswer::Refused(text_of(failure)));
            }
            (query_result_field::BATCH, ProtobufFieldValue::Bytes(batch)) => {
                is_last |= append_the_cells_of(batch, cells)?;
            }
            _ => {}
        }
    }
    Ok(is_last)
}

/// Append the cells of `batch` to `cells`, and answer whether it is the last.
fn append_the_cells_of(batch: &[u8], cells: &mut Vec<CellOfAnAnswer>) -> Result<bool, WhyNoAnswer> {
    let mut cell_types = Vec::new();
    let mut integers = Vec::new();
    let mut reals = Vec::new();
    let mut texts: &[u8] = &[];
    let mut is_last = false;
    for part in fields_of(batch)? {
        match part {
            (cells_batch_field::CELLS, ProtobufFieldValue::Bytes(packed)) => {
                cell_types.extend(packed_varints_of(packed).ok_or(WhyNoAnswer::CutShort)?);
            }
            (cells_batch_field::VARINT_CELLS, ProtobufFieldValue::Bytes(packed)) => {
                integers.extend(packed_varints_of(packed).ok_or(WhyNoAnswer::CutShort)?);
            }
            (cells_batch_field::FLOAT64_CELLS, ProtobufFieldValue::Bytes(packed)) => {
                let (packed, _rest) = packed.as_chunks();
                reals.extend(packed.iter().copied().map(f64::from_le_bytes));
            }
            (cells_batch_field::STRING_CELLS, ProtobufFieldValue::Bytes(joined)) => texts = joined,
            (cells_batch_field::IS_LAST_BATCH, ProtobufFieldValue::Varint(last)) => {
                is_last = last != 0;
            }
            _ => {}
        }
    }
    let mut integers = integers.into_iter();
    let mut reals = reals.into_iter();
    // Each text is ended by a null byte.
    let mut texts = texts.split(|byte| *byte == 0);
    for cell_type in cell_types {
        let cell = match cell_type {
            cell_type::NULL | cell_type::BLOB => Some(CellOfAnAnswer::Nothing),
            cell_type::VARINT => integers
                .next()
                .map(|integer| CellOfAnAnswer::Integer(integer as i64)),
            cell_type::FLOAT64 => reals.next().map(CellOfAnAnswer::Real),
            cell_type::STRING => texts.next().map(|text| CellOfAnAnswer::Text(text_of(text))),
            _ => None,
        };
        cells.push(cell.ok_or(WhyNoAnswer::CutShort)?);
    }
    Ok(is_last)
}

fn fields_of(message: &[u8]) -> Result<Vec<(u64, ProtobufFieldValue<'_>)>, WhyNoAnswer> {
    protobuf_fields_of(message).ok_or(WhyNoAnswer::CutShort)
}

/// `text` with no control character: whoever wrote a project named what is in it, and an agent or
/// a terminal reads it.
fn text_of(text: &[u8]) -> String {
    String::from_utf8_lossy(text)
        .chars()
        .map(|character| if character == '\n' { ' ' } else { character })
        .filter(|character| !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests;
