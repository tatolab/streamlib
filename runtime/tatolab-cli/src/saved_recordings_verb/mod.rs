// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab recordings`: the performance recordings the machine's runtime saved, listed, and one
//! of them renamed, kept, exported, deleted, or asked what is in it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Subcommand;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    CellOfARecordingQuery, ChangeRecordingLimitsToolResult, ChangeRecordingToolResult,
    DeleteRecordingToolResult, ExportRecordingToolResult, ImportRecordingToolResult,
    ListRecordedRunsToolResult, ListRecordingsToolResult, MOST_ROWS_A_RECORDING_ANSWERS,
    QueryRecordingToolResult, RecordingLimits, SavedRecordingOnTheWire,
    TotalRecordedMeshesToolResult, TotalRecordedRunsByNodeToolResult,
    TotalRecordedShaderNumbersToolResult, WhyARecordingEndedOnTheWire,
};

use two_recordings_compared::rendered_comparison;

use crate::TatolabCommandFailure;
use crate::local_api_mcp_tool_client::ONE_SHOT_VERB_TOOL_CALL_TIMEOUT;
use crate::project_actions_on_the_runtime::call_one_tool_reading_its_result;
use crate::verb_output_table::rendered_padded_table;
use crate::verb_standard_output::{write_verb_standard_error, write_verb_standard_output};

mod two_recordings_compared;

const BYTES_PER_GIGABYTE: f64 = 1e9;

/// The runtime answers an export or an import once the whole copy is on its disk.
const LONGEST_COPY_OF_A_RECORDING: Duration = Duration::from_secs(600);

/// The runtime kills a question of a recording before this.
const LONGEST_QUESTION: Duration = Duration::from_secs(90);

/// What `tatolab recordings` does but list them.
#[derive(Subcommand)]
pub(crate) enum SavedRecordingsSubcommand {
    /// Give a recording another name.
    Rename {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// The name it takes.
        name: String,
    },
    /// Keep a recording: it is never deleted to make room for another.
    Keep {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
    },
    /// Keep a recording no longer: it may be deleted to make room for another.
    Unkeep {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
    },
    /// Copy a recording into a new file, which holds the names of the project and its nodes.
    Export {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// The new file.
        file: PathBuf,
    },
    /// Save a recording's file, as `tatolab recordings export` wrote it here or on another machine,
    /// among the recordings, and print its id.
    Import {
        /// The file.
        file: PathBuf,
        /// The name it takes: the file's without its extension by default.
        #[arg(long)]
        name: Option<String>,
    },
    /// Delete a recording for good, a kept one too.
    Delete {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
    },
    /// Print the longest runs in a recording, or every node's in one tick.
    Slowest {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// Only the runs of this node, by its path of names or its id.
        #[arg(long)]
        node: Option<String>,
        /// Only the runs of this tick, in the order they began.
        #[arg(long)]
        tick: Option<i64>,
        /// The most to print.
        #[arg(long, value_name = "ROWS", default_value_t = 20, value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_ROWS_A_RECORDING_ANSWERS)))]
        at_most: u32,
    },
    /// Print how long each node ran in a recording in all, on average and at the longest.
    Totals {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// The most nodes to print.
        #[arg(long, value_name = "ROWS", default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_ROWS_A_RECORDING_ANSWERS)))]
        at_most: u32,
    },
    /// Print the triangles and the pixel shader runs of each mesh in each pass of a recording made
    /// with `tatolab record --count-each-mesh`, the most triangles for the fewest pixels first.
    Meshes {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// Only the meshes of this node, by its path of names or its id.
        #[arg(long)]
        node: Option<String>,
        /// Only the meshes the pass of this name drew.
        #[arg(long)]
        pass: Option<String>,
        /// The most to print.
        #[arg(long, value_name = "ROWS", default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_ROWS_A_RECORDING_ANSWERS)))]
        at_most: u32,
    },
    /// Print the numbers the pixel shaders of each pass told in a recording made with
    /// `tatolab record --count-shader-numbers`, as how many lights a pixel worked out.
    ShaderNumbers {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// Only the numbers of this node, by its path of names or its id.
        #[arg(long)]
        node: Option<String>,
        /// Only the numbers the pass of this name told.
        #[arg(long)]
        pass: Option<String>,
        /// The most to print.
        #[arg(long, value_name = "ROWS", default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_ROWS_A_RECORDING_ANSWERS)))]
        at_most: u32,
    },
    /// Compare two recordings: pictures a second, each node, step and pass, and the inputs whose
    /// value differed. Each difference is B's less A's.
    Compare {
        /// The first recording's id, as `tatolab recordings` lists it.
        #[arg(value_name = "A")]
        recording_a: String,
        /// The second recording's id.
        #[arg(value_name = "B")]
        recording_b: String,
        /// The most nodes, steps and passes to print, and the most inputs.
        #[arg(long, value_name = "ROWS", default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_ROWS_A_RECORDING_ANSWERS)))]
        at_most: u32,
    },
    /// Print what an SQL query answers over a recording, which it only reads.
    Query {
        /// The recording's id, as `tatolab recordings` lists it.
        recording: String,
        /// The query, in the SQL of Perfetto's trace processor.
        sql: String,
        /// The most rows to print.
        #[arg(long, value_name = "ROWS", default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..=i64::from(MOST_ROWS_A_RECORDING_ANSWERS)))]
        at_most: u32,
    },
    /// Print what every recording is held to, once changed to the limits given.
    Limits {
        /// The most gigabytes all of them take: past it, a new one deletes the oldest not kept.
        #[arg(long = "most-gigabytes", value_name = "GB", value_parser = bytes_of_a_gigabytes_argument)]
        most_bytes_in_all: Option<u64>,
        /// The most seconds one records for.
        #[arg(long = "longest-seconds", value_name = "SECONDS", value_parser = clap::value_parser!(u32).range(1..))]
        longest_seconds: Option<u32>,
        /// The gigabytes left free on the disk: with less, none starts and one under way ends.
        #[arg(long = "least-free-gigabytes", value_name = "GB", value_parser = bytes_of_a_gigabytes_argument)]
        least_free_bytes: Option<u64>,
    },
}

fn bytes_of_a_gigabytes_argument(gigabytes: &str) -> Result<u64, String> {
    gigabytes
        .parse()
        .ok()
        .map(|gigabytes: f64| gigabytes * BYTES_PER_GIGABYTE)
        .filter(|bytes| (0.0..u64::MAX as f64).contains(bytes))
        .map(|bytes| bytes as u64)
        .ok_or_else(|| format!("`{gigabytes}` is not a number of gigabytes"))
}

/// `tatolab recordings`, listing them, or doing `subcommand` to them.
pub(crate) fn list_or_change_the_saved_recordings(
    subcommand: Option<SavedRecordingsSubcommand>,
) -> Result<u8, TatolabCommandFailure> {
    let printed = match subcommand {
        None => rendered_recordings(&every_recording()?, &TimeZone::system()),
        Some(SavedRecordingsSubcommand::Rename { recording, name }) => {
            let ChangeRecordingToolResult { recording } = call(
                "change_recording",
                [("recording_id", recording.into()), ("name", name.into())],
            )?;
            format!(
                "{} is named {}\n",
                recording.recording_id,
                printable(&recording.name)
            )
        }
        Some(SavedRecordingsSubcommand::Keep { recording }) => {
            set_whether_it_is_kept(recording, true)?
        }
        Some(SavedRecordingsSubcommand::Unkeep { recording }) => {
            set_whether_it_is_kept(recording, false)?
        }
        Some(SavedRecordingsSubcommand::Export { recording, file }) => {
            let exported: ExportRecordingToolResult = call_answered_within(
                LONGEST_COPY_OF_A_RECORDING,
                "export_recording",
                [
                    ("recording_id", recording.into()),
                    ("to", absolute_path_of(&file)?.into()),
                ],
            )?;
            format!(
                "Exported {} into {}. {}\n",
                rendered_bytes(exported.bytes),
                exported.path.display(),
                exported.notice
            )
        }
        Some(SavedRecordingsSubcommand::Import { file, name }) => {
            let ImportRecordingToolResult { recording } = call_answered_within(
                LONGEST_COPY_OF_A_RECORDING,
                "import_recording",
                [
                    ("from", absolute_path_of(&file)?.into()),
                    ("name", name.into()),
                ],
            )?;
            format!(
                "Imported {} as {}\n",
                printable(&recording.name),
                recording.recording_id
            )
        }
        Some(SavedRecordingsSubcommand::Delete { recording }) => {
            let deleted: DeleteRecordingToolResult =
                call("delete_recording", [("recording_id", recording.into())])?;
            format!("Deleted {}\n", deleted.recording_id)
        }
        Some(SavedRecordingsSubcommand::Slowest {
            recording,
            node,
            tick,
            at_most,
        }) => rendered_runs(&call_answered_within(
            LONGEST_QUESTION,
            "list_recorded_runs",
            [
                ("recording_id", recording.into()),
                ("node", node.into()),
                ("tick", tick.into()),
                ("at_most", at_most.into()),
            ],
        )?),
        Some(SavedRecordingsSubcommand::Totals { recording, at_most }) => {
            rendered_totals(&call_answered_within(
                LONGEST_QUESTION,
                "total_recorded_runs_by_node",
                [
                    ("recording_id", recording.into()),
                    ("at_most", at_most.into()),
                ],
            )?)
        }
        Some(SavedRecordingsSubcommand::Meshes {
            recording,
            node,
            pass,
            at_most,
        }) => rendered_meshes(&call_answered_within(
            LONGEST_QUESTION,
            "total_recorded_meshes",
            [
                ("recording_id", recording.into()),
                ("node", node.into()),
                ("pass", pass.into()),
                ("at_most", at_most.into()),
            ],
        )?),
        Some(SavedRecordingsSubcommand::ShaderNumbers {
            recording,
            node,
            pass,
            at_most,
        }) => {
            let listed: TotalRecordedShaderNumbersToolResult = call_answered_within(
                LONGEST_QUESTION,
                "total_recorded_shader_numbers",
                [
                    ("recording_id", recording.into()),
                    ("node", node.into()),
                    ("pass", pass.into()),
                    ("at_most", at_most.into()),
                ],
            )?;
            if listed.numbers.is_empty() {
                write_verb_standard_error(NO_SHADER_NUMBERS);
            }
            rendered_shader_numbers(&listed)
        }
        Some(SavedRecordingsSubcommand::Compare {
            recording_a,
            recording_b,
            at_most,
        }) => rendered_comparison(&call_answered_within(
            LONGEST_QUESTION,
            "compare_recordings",
            [
                ("recording_id_a", recording_a.into()),
                ("recording_id_b", recording_b.into()),
                ("at_most", at_most.into()),
            ],
        )?),
        Some(SavedRecordingsSubcommand::Query {
            recording,
            sql,
            at_most,
        }) => rendered_answer(call_answered_within(
            LONGEST_QUESTION,
            "query_recording",
            [
                ("recording_id", recording.into()),
                ("sql", sql.into()),
                ("at_most", at_most.into()),
            ],
        )?),
        Some(SavedRecordingsSubcommand::Limits {
            most_bytes_in_all: None,
            longest_seconds: None,
            least_free_bytes: None,
        }) => rendered_limits(&every_recording()?.limits),
        Some(SavedRecordingsSubcommand::Limits {
            most_bytes_in_all,
            longest_seconds,
            least_free_bytes,
        }) => {
            let ChangeRecordingLimitsToolResult { limits } = call(
                "change_recording_limits",
                [
                    ("most_bytes_in_all", most_bytes_in_all.into()),
                    ("longest_seconds", longest_seconds.into()),
                    ("least_free_bytes", least_free_bytes.into()),
                ],
            )?;
            rendered_limits(&limits)
        }
    };
    write_verb_standard_output(&printed)
}

pub(crate) fn every_recording() -> Result<ListRecordingsToolResult, TatolabCommandFailure> {
    call("list_recordings", [])
}

/// `file` from the root of its disk, as the runtime, which runs in another folder, is told it.
fn absolute_path_of(file: &Path) -> Result<String, TatolabCommandFailure> {
    let file = std::path::absolute(file).map_err(|failure| {
        TatolabCommandFailure::refused(format!("{} names no file: {failure}", file.display()))
    })?;
    file.into_os_string()
        .into_string()
        .map_err(|file| TatolabCommandFailure::refused(format!("{} is not UTF-8", file.display())))
}

fn set_whether_it_is_kept(
    recording_id: String,
    is_kept: bool,
) -> Result<String, TatolabCommandFailure> {
    let ChangeRecordingToolResult { recording } = call(
        "change_recording",
        [
            ("recording_id", recording_id.into()),
            ("is_kept", is_kept.into()),
        ],
    )?;
    Ok(format!(
        "{} is {}\n",
        recording.recording_id,
        if recording.is_kept {
            "kept"
        } else {
            "kept no longer"
        }
    ))
}

fn call<ToolResult: DeserializeOwned, const PARAMS: usize>(
    operation: &str,
    params: [(&str, Value); PARAMS],
) -> Result<ToolResult, TatolabCommandFailure> {
    call_answered_within(ONE_SHOT_VERB_TOOL_CALL_TIMEOUT, operation, params)
}

fn call_answered_within<ToolResult: DeserializeOwned, const PARAMS: usize>(
    longest_wait: Duration,
    operation: &str,
    params: [(&str, Value); PARAMS],
) -> Result<ToolResult, TatolabCommandFailure> {
    let params = Map::from_iter(params.map(|(name, value)| (name.to_owned(), value)));
    call_one_tool_reading_its_result(operation, params, longest_wait)
}

/// The table of `listed`, each time in `time_zone`, and a line saying how much of the limit they
/// take.
fn rendered_recordings(listed: &ListRecordingsToolResult, time_zone: &TimeZone) -> String {
    if listed.recordings.is_empty() {
        return "No recordings. `tatolab record` makes one.\n".to_owned();
    }
    let header = [
        "NAME",
        "PROJECT",
        "BEGAN",
        "LENGTH",
        "SIZE",
        "STATE",
        "RECORDING",
    ]
    .map(str::to_owned);
    let rows: Vec<_> = std::iter::once(header)
        .chain(
            listed
                .recordings
                .iter()
                .map(|recording| row_of_a_recording(recording, time_zone)),
        )
        .collect();
    let bytes_in_all = listed
        .recordings
        .iter()
        .map(|recording| recording.bytes)
        .sum();
    format!(
        "{}{} of the {} all may take\n",
        rendered_padded_table(&rows),
        rendered_bytes(bytes_in_all),
        rendered_bytes(listed.limits.most_bytes_in_all)
    )
}

fn row_of_a_recording(recording: &SavedRecordingOnTheWire, time_zone: &TimeZone) -> [String; 7] {
    let began = i64::try_from(recording.began_at_unix_ms)
        .ok()
        .and_then(|began_at_unix_ms| Timestamp::from_millisecond(began_at_unix_ms).ok())
        .map_or_else(
            || "unknown".to_owned(),
            |began| {
                began
                    .to_zoned(time_zone.clone())
                    .strftime("%Y-%m-%d %H:%M:%S")
                    .to_string()
            },
        );
    let recorded_for_ms = recording
        .ended
        .as_ref()
        .map(|ended| ended.recorded_for_ms)
        .or(recording.so_far.map(|so_far| so_far.recorded_for_ms));
    let length = recorded_for_ms.map_or_else(String::new, |recorded_for_ms| {
        format!("{:.1} s", recorded_for_ms as f64 / 1000.0)
    });
    let state = [
        recording.is_kept.then_some("kept"),
        match recording.ended.as_ref().map(|ended| ended.because) {
            None => Some("recording"),
            Some(WhyARecordingEndedOnTheWire::DiskNearlyFull) => Some("ended as the disk filled"),
            Some(WhyARecordingEndedOnTheWire::Interrupted) => Some("interrupted"),
            Some(_) => None,
        },
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    [
        printable(&recording.name),
        printable(&recording.project_name),
        began,
        length,
        rendered_bytes(recording.bytes),
        state,
        recording.recording_id.clone(),
    ]
}

fn rendered_runs(listed: &ListRecordedRunsToolResult) -> String {
    let header = [
        "NODE",
        "TICK",
        "BEGAN AFTER",
        "LASTED",
        "PROCESSOR TIME",
        "NODE ID",
    ]
    .map(str::to_owned);
    let rows = listed.runs.iter().map(|run| {
        [
            printable(&run.node),
            match (run.tick, run.tick_counts) {
                (Some(tick), Some(counts)) => format!("{} {tick}", counts.as_str()),
                _ => String::new(),
            },
            rendered_milliseconds(run.began_after_ns),
            rendered_milliseconds(run.lasted_ns),
            run.thread_processor_time_ns
                .map_or_else(String::new, rendered_milliseconds),
            run.node_id.clone().unwrap_or_default(),
        ]
    });
    rendered_rows_answered(header, rows, listed.more)
}

fn rendered_meshes(listed: &TotalRecordedMeshesToolResult) -> String {
    let header = [
        "MESH",
        "PASS",
        "NODE",
        "TRIANGLES",
        "AFTER CLIPPING",
        "PIXEL SHADER RUNS",
        "PASSES",
        "INSTANCES",
    ]
    .map(str::to_owned);
    let rows = listed.meshes.iter().map(|total| {
        [
            total.mesh.as_deref().map(printable).unwrap_or_default(),
            printable(&total.pass),
            printable(&total.node),
            total.triangles.to_string(),
            total.triangles_after_clipping.to_string(),
            total.pixel_shader_runs.to_string(),
            total.counted_in_passes.to_string(),
            total.instances.to_string(),
        ]
    });
    rendered_rows_answered(header, rows, listed.more)
}

/// What to do about a recording that asked for the numbers its shaders tell and has none.
const NO_SHADER_NUMBERS: &str = "No shader told a number. The first recording that asks has the \
     shaders built for it as the project runs, which can take a minute or more: record again.\n";

fn rendered_shader_numbers(listed: &TotalRecordedShaderNumbersToolResult) -> String {
    let header = [
        "NUMBER",
        "PASS",
        "NODE",
        "AVERAGE",
        "MOST",
        "TIMES TOLD",
        "PASSES",
    ]
    .map(str::to_owned);
    let rows = listed.numbers.iter().map(|total| {
        let average = total.average_in_thousandths;
        [
            printable(&total.number),
            printable(&total.pass),
            printable(&total.node),
            format!("{}.{:03}", average / 1000, average % 1000),
            total.most.to_string(),
            total.told.to_string(),
            total.counted_in_passes.to_string(),
        ]
    });
    rendered_rows_answered(header, rows, listed.more)
}

fn rendered_totals(listed: &TotalRecordedRunsByNodeToolResult) -> String {
    let header = [
        "NODE",
        "RUNS",
        "IN ALL",
        "ON AVERAGE",
        "LONGEST",
        "PROCESSOR TIME",
        "NODE ID",
    ]
    .map(str::to_owned);
    let rows = listed.nodes.iter().map(|node| {
        [
            printable(&node.node),
            node.runs.to_string(),
            rendered_milliseconds(node.lasted_ns_in_all),
            rendered_milliseconds(node.mean_lasted_ns),
            rendered_milliseconds(node.longest_lasted_ns),
            node.thread_processor_time_ns_in_all
                .map_or_else(String::new, rendered_milliseconds),
            node.node_id.clone().unwrap_or_default(),
        ]
    });
    rendered_rows_answered(header, rows, listed.more)
}

fn rendered_answer(answered: QueryRecordingToolResult) -> String {
    let header = answered.columns.iter().map(|column| printable(column));
    let rows = answered.rows.iter().map(|row| {
        row.iter()
            .map(|cell| match cell {
                None => "null".to_owned(),
                Some(CellOfARecordingQuery::Integer(integer)) => integer.to_string(),
                Some(CellOfARecordingQuery::Number(number)) => number.to_string(),
                Some(CellOfARecordingQuery::Text(text)) => printable(text),
            })
            .collect::<Vec<_>>()
    });
    rendered_rows_answered(header.collect(), rows, answered.more)
}

/// The table of `rows` under `header`, and a line when there are more.
fn rendered_rows_answered<Row: AsRef<[String]>>(
    header: Row,
    rows: impl Iterator<Item = Row>,
    more: bool,
) -> String {
    let rows: Vec<_> = std::iter::once(header).chain(rows).collect();
    let mut rendered = rendered_padded_table(&rows);
    if more {
        rendered.push_str(&line_saying_there_are_more());
    }
    rendered
}

fn line_saying_there_are_more() -> String {
    format!("There are more. `--at-most` prints up to {MOST_ROWS_A_RECORDING_ANSWERS}.\n")
}

fn rendered_milliseconds(nanoseconds: u64) -> String {
    format!("{:.3} ms", nanoseconds as f64 / 1e6)
}

fn rendered_limits(limits: &RecordingLimits) -> String {
    format!(
        "All recordings take at most {}, one records for at most {} seconds, and {} stay free on \
         the disk\n",
        rendered_bytes(limits.most_bytes_in_all),
        limits.longest_seconds,
        rendered_bytes(limits.least_free_bytes)
    )
}

fn rendered_bytes(bytes: u64) -> String {
    let (unit_bytes, unit) = match bytes {
        0..1_000 => return format!("{bytes} B"),
        1_000..1_000_000 => (1e3, "kB"),
        1_000_000..1_000_000_000 => (1e6, "MB"),
        _ => (BYTES_PER_GIGABYTE, "GB"),
    };
    format!("{:.1} {unit}", bytes as f64 / unit_bytes)
}

/// `name`, which whoever wrote the project chose, with no control character a terminal would obey.
fn printable(name: &str) -> String {
    name.chars()
        .filter(|character| !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests;
