// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::super::super::protobuf_message::ProtobufMessage;
use super::*;

fn streamed(messages: &[ProtobufMessage]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for message in messages {
        ProtobufMessage::new()
            .with_message(MESSAGE_OF_THE_STREAM, message)
            .append_to(&mut bytes);
    }
    bytes
}

fn a_result(part: ProtobufMessage) -> ProtobufMessage {
    ProtobufMessage::new().with_message(rpc_field::QUERY_RESULT, &part)
}

/// A batch of `cells`, each a single-byte varint, with one integer and `texts`.
fn a_batch(cells: &[u64], integer: u64, texts: &str, is_last: bool) -> ProtobufMessage {
    let packed: String = cells.iter().map(|cell| *cell as u8 as char).collect();
    let mut batch = ProtobufMessage::new()
        .with_text(cells_batch_field::CELLS, &packed)
        .with_unsigned(cells_batch_field::IS_LAST_BATCH, is_last.into());
    if cells.contains(&cell_type::VARINT) {
        batch = batch.with_text(
            cells_batch_field::VARINT_CELLS,
            &(integer as u8 as char).to_string(),
        );
    }
    ProtobufMessage::new().with_message(
        query_result_field::BATCH,
        &batch.with_text(cells_batch_field::STRING_CELLS, texts),
    )
}

/// Perfetto answers in several messages, each batch of cells holding any number of rows.
#[test]
fn rows_are_read_across_the_messages_they_are_answered_in() {
    let answer = streamed(&[
        a_result(
            ProtobufMessage::new()
                .with_text(query_result_field::COLUMN_NAMES, "name")
                .with_text(query_result_field::COLUMN_NAMES, "runs"),
        ),
        a_result(a_batch(
            &[cell_type::STRING, cell_type::VARINT, cell_type::STRING],
            7,
            "blur\0sha\u{1b}[31mrpen\n2\0",
            false,
        )),
        a_result(a_batch(&[cell_type::NULL], 0, "", true)),
    ]);

    assert_eq!(
        answer_in(&answer),
        Ok(RowsAnswered {
            columns: vec!["name".to_owned(), "runs".to_owned()],
            rows: vec![
                vec![
                    CellOfAnAnswer::Text("blur".to_owned()),
                    CellOfAnAnswer::Integer(7)
                ],
                vec![
                    CellOfAnAnswer::Text("sha[31mrpen 2".to_owned()),
                    CellOfAnAnswer::Nothing
                ],
            ],
        })
    );
    for cut_short in [&answer[..answer.len() - 1], &[]] {
        assert_eq!(answer_in(cut_short), Err(WhyNoAnswer::CutShort));
    }
}

#[test]
fn an_answer_whose_last_batch_never_came_or_whose_last_row_is_not_whole_is_cut_short() {
    let columns = ProtobufMessage::new()
        .with_text(query_result_field::COLUMN_NAMES, "runs")
        .with_text(query_result_field::COLUMN_NAMES, "name");
    let without_the_last_batch = a_batch(&[cell_type::VARINT, cell_type::NULL], 7, "", false);
    let without_a_whole_row = a_batch(&[cell_type::VARINT], 7, "", true);
    for batch in [without_the_last_batch, without_a_whole_row] {
        let answer = streamed(&[a_result(columns.clone()), a_result(batch)]);
        assert_eq!(answer_in(&answer), Err(WhyNoAnswer::CutShort));
    }
}

#[test]
fn a_query_perfetto_refuses_is_refused_in_its_words() {
    let answer = streamed(&[a_result(
        ProtobufMessage::new().with_text(query_result_field::ERROR, "error: no such table: slices"),
    )]);
    assert_eq!(
        answer_in(&answer),
        Err(WhyNoAnswer::Refused(
            "error: no such table: slices".to_owned()
        ))
    );
}
