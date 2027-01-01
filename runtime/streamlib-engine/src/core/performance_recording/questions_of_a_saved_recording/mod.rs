// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What a saved recording is asked, and the answers: Perfetto's own reader runs as a program of its
//! own over the recording's file, once for each question, and is killed past its time.
//!
//! A query reads Perfetto's documented tables and functions alone, as the others change between
//! its releases.

mod perfetto_query_protocol;
mod read_only_query;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use perfetto_query_protocol::{
    CellOfAnAnswer, RowsAnswered, WhyNoAnswer, answer_in, question_asking,
};
use read_only_query::read_only_query_of;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    CellOfARecordingQuery, ListRecordedRunsToolResult, MOST_ROWS_A_RECORDING_ANSWERS,
    QueryRecordingToolResult, RecordedRun, RecordedRunsOfANode, TotalRecordedRunsByNodeToolResult,
};

use super::SavedPerformanceRecordings;
use super::saved_performance_recordings::there_is_no_recording;
use crate::core::compiler::compiler_ops::entry_run_in_the_projects_interpreter::{
    EntryRunBounds, command_of_a_program_the_runtime_unit_carries,
    run_an_entry_in_the_projects_interpreter,
};
use crate::core::{Error, Result};

/// The rows an answer holds when the question states no other number.
const ROWS_ANSWERED_BY_DEFAULT: u32 = 20;
/// The most bytes of an answer read.
const MOST_BYTES_ANSWERED: usize = 8 << 20;
/// Where the program that reads a recording back is, or why there is none.
pub(super) type TraceProcessorFound = std::result::Result<PathBuf, String>;

/// How long a question may take, the reading of the whole file among it.
const LONGEST_QUESTION: Duration = Duration::from_secs(60);

/// Every node's run: the slices on the tracks under the project's own. One a recording cut short
/// holds no end of lasts less than nothing.
const RUNS_OF_EVERY_NODE: &str = "\
WITH runs AS (
  SELECT
    slice.name AS node,
    extract_arg(slice.arg_set_id, 'debug.node') AS node_id,
    extract_arg(slice.arg_set_id, 'debug.tick') AS tick,
    extract_arg(slice.arg_set_id, 'debug.tick_counts') AS tick_counts,
    extract_arg(slice.arg_set_id, 'debug.beat_epoch') AS beat_epoch,
    slice.ts - trace_start() AS began_after_ns,
    slice.dur AS lasted_ns,
    extract_arg(slice.arg_set_id, 'debug.thread_processor_time_ns') AS thread_processor_time_ns
  FROM slice
    JOIN track ON slice.track_id = track.id
    JOIN track AS project_track ON track.parent_id = project_track.id
  WHERE project_track.parent_id IS NULL AND slice.dur >= 0
)";

impl SavedPerformanceRecordings {
    /// The runs in the recording `recording_id`, of the node of name or id `node` and in the tick
    /// `tick` alone when each is some: those of one tick in the order they began, and otherwise
    /// the longest first.
    pub fn runs_recorded(
        &self,
        recording_id: &str,
        node: Option<&str>,
        tick: Option<i64>,
        at_most: Option<u32>,
    ) -> Result<ListRecordedRunsToolResult> {
        let node_condition = node.map(as_an_sql_text).transpose()?.map_or_else(
            || "TRUE".to_owned(),
            |node| format!("{node} IN (node, node_id)"),
        );
        let (tick_condition, order) = match tick {
            Some(tick) => (format!("tick = {tick}"), "began_after_ns"),
            None => ("TRUE".to_owned(), "lasted_ns DESC, began_after_ns"),
        };
        let query = format!(
            "{RUNS_OF_EVERY_NODE} SELECT node, node_id, tick, tick_counts, beat_epoch, \
             began_after_ns, lasted_ns, thread_processor_time_ns FROM runs WHERE {node_condition} AND {tick_condition} \
             ORDER BY {order}"
        );
        let (answered, more) = self.rows_answered(recording_id, &query, at_most)?;
        let runs = answered
            .rows
            .into_iter()
            .map(|row| {
                let mut cells = CellsOfARow::of(row);
                Some(RecordedRun {
                    node: cells.text()?,
                    node_id: cells.text(),
                    tick: cells.integer(),
                    tick_counts: cells
                        .text()
                        .and_then(|counts| serde_json::from_value(counts.into()).ok()),
                    beat_epoch: cells.count(),
                    began_after_ns: cells.count()?,
                    lasted_ns: cells.count()?,
                    thread_processor_time_ns: cells.count(),
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(|| the_answer_does_not_read(recording_id))?;
        Ok(ListRecordedRunsToolResult { runs, more })
    }

    /// The runs of each node in the recording `recording_id` together, the node that ran longest
    /// in all first.
    pub fn total_runs_of_each_node(
        &self,
        recording_id: &str,
        at_most: Option<u32>,
    ) -> Result<TotalRecordedRunsByNodeToolResult> {
        let query = format!(
            "{RUNS_OF_EVERY_NODE} SELECT node, node_id, count(*), sum(lasted_ns), \
             CAST(avg(lasted_ns) AS INT), max(lasted_ns), sum(thread_processor_time_ns) \
             FROM runs GROUP BY node, node_id ORDER BY sum(lasted_ns) DESC, node"
        );
        let (answered, more) = self.rows_answered(recording_id, &query, at_most)?;
        let nodes = answered
            .rows
            .into_iter()
            .map(|row| {
                let mut cells = CellsOfARow::of(row);
                Some(RecordedRunsOfANode {
                    node: cells.text()?,
                    node_id: cells.text(),
                    runs: cells.count()?,
                    lasted_ns_in_all: cells.count()?,
                    mean_lasted_ns: cells.count()?,
                    longest_lasted_ns: cells.count()?,
                    thread_processor_time_ns_in_all: cells.count(),
                })
            })
            .collect::<Option<_>>()
            .ok_or_else(|| the_answer_does_not_read(recording_id))?;
        Ok(TotalRecordedRunsByNodeToolResult { nodes, more })
    }

    /// What `sql`, one query that only reads, answers over the recording `recording_id`.
    pub fn query(
        &self,
        recording_id: &str,
        sql: &str,
        at_most: Option<u32>,
    ) -> Result<QueryRecordingToolResult> {
        let (RowsAnswered { columns, rows }, more) =
            self.rows_answered(recording_id, sql, at_most)?;
        let rows = rows
            .into_iter()
            .map(|row| row.into_iter().map(as_the_wire_holds_it).collect())
            .collect();
        Ok(QueryRecordingToolResult {
            columns,
            rows,
            more,
        })
    }

    /// The first `at_most` rows `query` answers, and whether there are more.
    fn rows_answered(
        &self,
        recording_id: &str,
        query: &str,
        at_most: Option<u32>,
    ) -> Result<(RowsAnswered, bool)> {
        let at_most = how_many_rows_to_answer(at_most)?;
        let query = read_only_query_of(query, at_most as u32 + 1)?;
        let recording = self.path_of_one_that_ended(recording_id)?;
        let trace_processor = self.trace_processor().map_err(|why| {
            Error::Configuration(format!("no recording can be asked anything: {why}"))
        })?;
        let mut answered = answer_of_the_trace_processor(trace_processor, &recording, &query)
            .map_err(|failure| {
                if recording.is_file() {
                    failure
                } else {
                    there_is_no_recording(recording_id)
                }
            })?;
        let more = answered.rows.len() > at_most;
        answered.rows.truncate(at_most);
        Ok((answered, more))
    }
}

/// How many rows an answer asked for with `at_most` holds; refused for none and for more than one may.
pub(super) fn how_many_rows_to_answer(at_most: Option<u32>) -> Result<usize> {
    let at_most = at_most.unwrap_or(ROWS_ANSWERED_BY_DEFAULT);
    if !(1..=MOST_ROWS_A_RECORDING_ANSWERS).contains(&at_most) {
        return Err(Error::Configuration(format!(
            "a recording answers from 1 to {MOST_ROWS_A_RECORDING_ANSWERS} rows, not {at_most}"
        )));
    }
    Ok(at_most as usize)
}

/// What `trace_processor` answers `query`, a read-only one, over the file `recording`.
fn answer_of_the_trace_processor(
    trace_processor: &Path,
    recording: &Path,
    query: &str,
) -> Result<RowsAnswered> {
    let (Some(directory), Some(file_name)) = (recording.parent(), recording.file_name()) else {
        return Err(Error::Runtime(format!(
            "{} names no recording",
            recording.display()
        )));
    };
    let run = run_an_entry_in_the_projects_interpreter(
        &mut command_of_a_program_the_runtime_unit_carries(
            trace_processor,
            // On Windows it opens no path the ANSI code page cannot spell, such as a user's name.
            directory,
            &[
                OsStr::new("server"),
                OsStr::new("--quiet"),
                OsStr::new("stdio"),
                file_name,
            ],
        ),
        question_asking(query),
        &EntryRunBounds {
            bound: LONGEST_QUESTION,
            standard_output_kept_bytes: MOST_BYTES_ANSWERED,
            standard_error_log_label: "recording question",
            what_runs: "a question of a performance recording",
        },
    )
    .map_err(|unstarted| {
        Error::Runtime(format!(
            "{} could not be started: {unstarted}",
            trace_processor.display()
        ))
    })?;
    if run.ran_past_its_bound {
        return Err(Error::Runtime(format!(
            "the recording did not answer within {} seconds; ask for less of it",
            LONGEST_QUESTION.as_secs()
        )));
    }
    match answer_in(&run.standard_output) {
        Ok(answered) => Ok(answered),
        Err(WhyNoAnswer::Refused(why)) => {
            // Perfetto points at the place in the query first, which holds ours around it.
            let why = why.rsplit_once("error: ").map_or(&*why, |(_, why)| why);
            Err(Error::Configuration(format!("the query is not run: {why}")))
        }
        Err(WhyNoAnswer::CutShort) if run.standard_output.len() >= MOST_BYTES_ANSWERED => {
            Err(Error::Configuration(format!(
                "the query answers more than {MOST_BYTES_ANSWERED} bytes; ask for fewer rows or \
                 columns"
            )))
        }
        Err(WhyNoAnswer::CutShort) => Err(Error::Runtime(format!(
            "the recording was not read: {} ended with {}. {}",
            trace_processor.display(),
            run.exit_status_rendered,
            run.quoted_standard_error
        ))),
    }
}

/// `text` as SQL writes it.
fn as_an_sql_text(text: &str) -> Result<String> {
    if text.contains('\0') {
        return Err(Error::Configuration(
            "a node's name holds no null character".to_owned(),
        ));
    }
    Ok(format!("'{}'", text.replace('\'', "''")))
}

fn as_the_wire_holds_it(cell: CellOfAnAnswer) -> Option<CellOfARecordingQuery> {
    match cell {
        CellOfAnAnswer::Nothing => None,
        CellOfAnAnswer::Integer(integer) => Some(CellOfARecordingQuery::Integer(integer)),
        // JSON holds no infinity and no not-a-number.
        CellOfAnAnswer::Real(real) => real
            .is_finite()
            .then_some(CellOfARecordingQuery::Number(real)),
        CellOfAnAnswer::Text(text) => Some(CellOfARecordingQuery::Text(text)),
    }
}

fn the_answer_does_not_read(recording_id: &str) -> Error {
    Error::Runtime(format!(
        "what the recording `{recording_id}` answered does not read"
    ))
}

/// The cells of one row, taken in order, each `None` where it holds nothing or another type.
struct CellsOfARow(std::vec::IntoIter<CellOfAnAnswer>);

impl CellsOfARow {
    fn of(row: Vec<CellOfAnAnswer>) -> Self {
        Self(row.into_iter())
    }

    fn text(&mut self) -> Option<String> {
        match self.0.next()? {
            CellOfAnAnswer::Text(text) => Some(text),
            _ => None,
        }
    }

    fn integer(&mut self) -> Option<i64> {
        match self.0.next()? {
            CellOfAnAnswer::Integer(integer) => Some(integer),
            _ => None,
        }
    }

    fn count(&mut self) -> Option<u64> {
        self.integer()?.try_into().ok()
    }
}

#[cfg(test)]
mod tests;
