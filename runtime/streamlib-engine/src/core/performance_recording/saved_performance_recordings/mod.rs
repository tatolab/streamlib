// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The recordings directory: each recording's file, the facts of it kept beside it, and the
//! limits every recording is held to.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ChangeRecordingLimitsToolResult, ChangeRecordingToolResult, DeleteRecordingToolResult,
    EndOfASavedRecording, GraphicsDeviceOfARecording, ListRecordingsToolResult,
    PackageOfARecording, ProjectBeat, RecordingLimits, RecordingUnderWaySoFar,
    SavedRecordingOnTheWire, TotalOfARecordedMesh, TotalOfARecordedShaderNumber,
    WhyARecordingEndedOnTheWire,
};
use streamlib_runtime_client_contract::once_no_program_holds_it::remove_a_file_once_no_program_holds_it;
use streamlib_runtime_client_contract::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;
use streamlib_runtime_client_contract::owner_only_file_written_whole::{
    create_an_owner_only_file, write_an_owner_only_file_whole,
};

use super::graphics_work_to_count::GraphicsWorkToCount;
use super::questions_of_a_saved_recording::TraceProcessorFound;
use super::recording_read_into_memory::WhereAFileMayStop;
use super::recordings_held_in_memory::RecordingsHeldInMemory;
use crate::core::utils::free_bytes_on_the_filesystem_holding;
use crate::core::{Error, Result};

mod recordings_moved_between_runtimes;

/// The extension of a recording's file, which Perfetto opens.
const RECORDING_FILE_EXTENSION: &str = "pftrace";
/// What follows a recording's id in the name of the file its facts are kept in.
const RECORDING_FACTS_FILE_SUFFIX: &str = ".recording.json";
/// What follows a recording's id in the name of the file the input values it began with are kept
/// in: apart from its facts, which every listing reads.
const INPUT_VALUES_FILE_SUFFIX: &str = ".input_values.json";
/// What follows a recording's id in the name of the file what it counted of each mesh is kept in.
const MESHES_FILE_SUFFIX: &str = ".meshes.json";
/// What follows a recording's id in the name of the file what its shaders told is kept in.
const SHADER_NUMBERS_FILE_SUFFIX: &str = ".shader_numbers.json";
const LIMITS_FILE_NAME: &str = "limits.json";

/// The form recordings are written in: raised with each change a reader of the form before it would
/// misread or refuse, a new kind of track or event among them.
const FORM_OF_A_RECORDING: u32 = 3;

/// How many announcements a listener may fall behind by before it misses one.
const CHANGE_ANNOUNCEMENTS_HELD: usize = 256;

/// What a recording is of, known as it begins.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct WhatARecordingIsOf {
    pub(crate) project_id: String,
    pub(crate) project_name: String,
    pub(crate) comp_name: String,
    /// The beat the project runs on, when it runs.
    pub(crate) beat: Option<ProjectBeat>,
    /// The device the engine runs on, once a project has started on one.
    pub(crate) graphics_device: Option<GraphicsDeviceOfARecording>,
    /// Each installed package its nodes come from, by name; `None` where they are not known, as
    /// in a recording made before they were kept.
    #[serde(default)]
    pub(crate) packages: Option<Vec<PackageOfARecording>>,
    /// Whether what the graphics card does in each pass is counted.
    #[serde(default)]
    pub(crate) counts_graphics_work: bool,
    /// Whether each mesh of a pass is counted by itself too.
    #[serde(default)]
    pub(crate) counts_each_mesh: bool,
    /// Whether the numbers the shaders of a pass tell are added up too.
    #[serde(default)]
    pub(crate) counts_shader_numbers: bool,
    /// Every node of its comp, kept in a file of their own.
    #[serde(skip)]
    pub(crate) nodes: Vec<InputValuesOfANodeAsARecordingBegan>,
}

impl WhatARecordingIsOf {
    pub(super) fn graphics_work(&self) -> GraphicsWorkToCount {
        GraphicsWorkToCount {
            each_pass: self.counts_graphics_work,
            each_mesh: self.counts_each_mesh,
            shader_numbers: self.counts_shader_numbers,
        }
    }
}

/// A node of a recorded comp, and the value of each of its inputs no wire fed as the recording
/// began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct InputValuesOfANodeAsARecordingBegan {
    pub(crate) node_id: String,
    /// Its path of names.
    pub(crate) node: String,
    pub(crate) input_values: Map<String, Value>,
}

/// What is kept beside a recording's file, in a file named for its id.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct FactsKeptBesideARecording {
    name: String,
    is_kept: bool,
    #[serde(flatten)]
    what_it_is_of: WhatARecordingIsOf,
    runtime_version: String,
    /// The form its file is written in; the first when absent.
    #[serde(default = "the_first_form")]
    form: u32,
    began_at_unix_ms: u64,
    /// `None` until it ends, and for ever when its runtime was gone before it did.
    ended: Option<EndOfASavedRecording>,
}

fn the_first_form() -> u32 {
    1
}

/// The part of what is kept beside a recording that says whether this runtime reads the rest.
#[derive(Debug, Deserialize)]
struct FormOfARecording {
    runtime_version: String,
    #[serde(default = "the_first_form")]
    form: u32,
}

/// What a listener for the changes of the saved recordings hears of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeOfTheSavedRecordings {
    /// The recording of this id began, ended, changed or was deleted.
    Recording(String),
    /// The limits every recording is held to.
    Limits,
}

/// The limits recordings are held to.
#[derive(Debug, Clone, Copy)]
struct LimitsHeldTo {
    limits: RecordingLimits,
    /// Whether limits are kept that do not read, so nothing is deleted to fit the defaults that
    /// stand in for them.
    stand_in_for_ones_that_do_not_read: bool,
}

impl LimitsHeldTo {
    fn kept_in(directory: &Path) -> Self {
        let limits_kept = match std::fs::read(directory.join(LIMITS_FILE_NAME)) {
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {
                Ok(RecordingLimits::default())
            }
            read => read
                .and_then(|limits| serde_json::from_slice(&limits).map_err(std::io::Error::from)),
        };
        Self {
            stand_in_for_ones_that_do_not_read: limits_kept.is_err(),
            limits: limits_kept.unwrap_or_else(|failure| {
                tracing::warn!(
                    "The recording limits in {} do not read, so recordings are held to the \
                     default length and none is deleted to make room until the limits are set \
                     again: {failure}",
                    directory.display()
                );
                RecordingLimits::default()
            }),
        }
    }
}

/// Every recording in one directory, those a runtime before this one made among them.
#[derive(Debug)]
pub struct SavedPerformanceRecordings {
    directory: PathBuf,
    /// The program that answers questions of a recording.
    trace_processor: TraceProcessorFound,
    limits: Mutex<LimitsHeldTo>,
    /// What each recording under way holds so far, by its id.
    under_way: Mutex<BTreeMap<String, RecordingUnderWaySoFar>>,
    held_in_memory: RecordingsHeldInMemory,
    /// Held across each change of the directory, from its first read to its last write, and
    /// across a reading of all of it.
    one_change_at_a_time: Mutex<()>,
    changes: tokio::sync::broadcast::Sender<ChangeOfTheSavedRecordings>,
}

impl SavedPerformanceRecordings {
    /// The recordings in `directory`, which is made as the first one begins, held to the limits
    /// kept there and asked questions through `trace_processor`.
    pub(super) fn in_the_directory(
        directory: PathBuf,
        trace_processor: TraceProcessorFound,
    ) -> Self {
        Self {
            limits: Mutex::new(LimitsHeldTo::kept_in(&directory)),
            directory,
            trace_processor,
            under_way: Mutex::default(),
            held_in_memory: RecordingsHeldInMemory::default(),
            one_change_at_a_time: Mutex::default(),
            changes: tokio::sync::broadcast::Sender::new(CHANGE_ANNOUNCEMENTS_HELD),
        }
    }

    /// List the recording `recording_id` as holding `so_far` from now on, while it is under way.
    pub(super) fn note_what_it_holds_so_far(
        &self,
        recording_id: &str,
        so_far: RecordingUnderWaySoFar,
    ) {
        if let Some(noted) = self.under_way.lock().get_mut(recording_id) {
            *noted = so_far;
        }
    }

    /// Receive each change from now on.
    pub fn listen_for_each_change(
        &self,
    ) -> tokio::sync::broadcast::Receiver<ChangeOfTheSavedRecordings> {
        self.changes.subscribe()
    }

    /// Every recording, the latest first, and the limits they are held to.
    pub fn list(&self) -> Result<ListRecordingsToolResult> {
        let mut recordings = {
            let _no_change_meanwhile = self.one_change_at_a_time.lock();
            self.every_recording()?
        };
        recordings.sort_by(|one, other| {
            (other.began_at_unix_ms, &other.recording_id)
                .cmp(&(one.began_at_unix_ms, &one.recording_id))
        });
        Ok(ListRecordingsToolResult {
            recordings,
            limits: self.limits(),
        })
    }

    /// Give the recording `recording_id` the name `name`, and keep it or keep it no longer, each
    /// when it is some. Refused when neither is, and for a name that is blank or holds a control
    /// character.
    pub fn change(
        &self,
        recording_id: &str,
        name: Option<&str>,
        is_kept: Option<bool>,
    ) -> Result<ChangeRecordingToolResult> {
        if name.is_none() && is_kept.is_none() {
            return Err(Error::Configuration(format!(
                "the change of the recording `{recording_id}` names neither a name nor whether \
                 it is kept"
            )));
        }
        let name = name
            .map(|name| the_name_taken(&format!("the recording `{recording_id}`"), name))
            .transpose()?;
        let recording = {
            let _one_change = self.one_change_at_a_time.lock();
            let mut facts = self.facts_of(recording_id)?;
            if let Some(name) = name {
                facts.name = name.to_owned();
            }
            if let Some(is_kept) = is_kept {
                facts.is_kept = is_kept;
            }
            self.write_the_facts(recording_id, &facts)?;
            self.as_it_stands(recording_id, facts)?
        };
        self.announce_a_change_of(recording_id);
        Ok(ChangeRecordingToolResult { recording })
    }

    /// Delete the recording `recording_id`, a kept one and one whose facts do not read too.
    /// Refused while it is under way.
    pub fn delete(&self, recording_id: &str) -> Result<DeleteRecordingToolResult> {
        self.refuse_one_under_way(recording_id)?;
        {
            let _one_change = self.one_change_at_a_time.lock();
            refuse_an_id_that_is_not_one_file_name(recording_id)?;
            if !self.path_of(recording_id).exists()
                && !self.path_of_the_facts_of(recording_id).exists()
            {
                return Err(there_is_no_recording(recording_id));
            }
            self.delete_its_files(recording_id)?;
        }
        self.announce_a_change_of(recording_id);
        Ok(DeleteRecordingToolResult {
            recording_id: recording_id.to_owned(),
        })
    }

    /// The recording `recording_id` as it is listed.
    pub(super) fn one_as_it_stands(&self, recording_id: &str) -> Result<SavedRecordingOnTheWire> {
        let _no_change_meanwhile = self.one_change_at_a_time.lock();
        self.as_it_stands(recording_id, self.facts_of(recording_id)?)
    }

    /// Every node of the recording `recording_id`'s comp with the input values it began with;
    /// `None` for a recording that kept none, as those an earlier version made did not.
    pub(super) fn input_values_it_began_with(
        &self,
        recording_id: &str,
    ) -> Result<Option<Vec<InputValuesOfANodeAsARecordingBegan>>> {
        refuse_an_id_that_is_not_one_file_name(recording_id)?;
        read_as_json_where_there_is_one(&self.path_of_the_input_values_of(recording_id))
    }

    /// Keep `meshes`, what the recording `recording_id` counted of each, beside its file.
    pub(super) fn keep_the_meshes_of(
        &self,
        recording_id: &str,
        meshes: &[TotalOfARecordedMesh],
    ) -> Result<()> {
        write_as_json(&self.path_of_the_meshes_of(recording_id), &meshes)
    }

    /// What the recording `recording_id` counted of each mesh; `None` for one that counted none by
    /// itself, and for one whose runtime was gone before it ended.
    pub(super) fn meshes_it_counted(
        &self,
        recording_id: &str,
    ) -> Result<Option<Vec<TotalOfARecordedMesh>>> {
        refuse_an_id_that_is_not_one_file_name(recording_id)?;
        read_as_json_where_there_is_one(&self.path_of_the_meshes_of(recording_id))
    }

    /// Keep `numbers`, what the shaders of the recording `recording_id` told, beside its file.
    pub(super) fn keep_the_shader_numbers_of(
        &self,
        recording_id: &str,
        numbers: &[TotalOfARecordedShaderNumber],
    ) -> Result<()> {
        write_as_json(&self.path_of_the_shader_numbers_of(recording_id), &numbers)
    }

    /// What the shaders of the recording `recording_id` told; `None` for one that did not ask for
    /// it, and for one whose runtime was gone before it ended.
    pub(super) fn shader_numbers_it_counted(
        &self,
        recording_id: &str,
    ) -> Result<Option<Vec<TotalOfARecordedShaderNumber>>> {
        refuse_an_id_that_is_not_one_file_name(recording_id)?;
        read_as_json_where_there_is_one(&self.path_of_the_shader_numbers_of(recording_id))
    }

    /// Hold every recording to `limits` from now on, deleting nothing until the next one is
    /// saved. Refused for a longest recording of no time.
    pub fn change_the_limits(
        &self,
        changed_from: impl FnOnce(RecordingLimits) -> RecordingLimits,
    ) -> Result<ChangeRecordingLimitsToolResult> {
        let limits = {
            let _one_change = self.one_change_at_a_time.lock();
            let limits = changed_from(self.limits());
            if limits.longest_seconds == 0 {
                return Err(Error::Configuration(
                    "the longest recording records for at least 1 second, not 0".to_owned(),
                ));
            }
            self.make_the_directory()?;
            write_as_json(&self.directory.join(LIMITS_FILE_NAME), &limits)?;
            *self.limits.lock() = LimitsHeldTo {
                limits,
                stand_in_for_ones_that_do_not_read: false,
            };
            limits
        };
        self.announce(ChangeOfTheSavedRecordings::Limits);
        Ok(ChangeRecordingLimitsToolResult { limits })
    }

    pub(super) fn trace_processor(&self) -> std::result::Result<&Path, &str> {
        self.trace_processor
            .as_deref()
            .map_err(|why_there_is_none| why_there_is_none.as_str())
    }

    /// The file of the recording `recording_id`. Refused while it is under way.
    pub(super) fn path_of_one_that_ended(&self, recording_id: &str) -> Result<PathBuf> {
        self.refuse_one_under_way(recording_id)?;
        refuse_an_id_that_is_not_one_file_name(recording_id)?;
        let path = self.path_of(recording_id);
        if !path.is_file() {
            return Err(there_is_no_recording(recording_id));
        }
        Ok(path)
    }

    pub(super) fn held_in_memory(&self) -> &RecordingsHeldInMemory {
        &self.held_in_memory
    }

    /// Where the file of the recording `recording_id` may stop. Refused for one in a newer form
    /// than this runtime's.
    pub(super) fn where_the_file_may_stop_of_one_in_a_form_read(
        &self,
        recording_id: &str,
    ) -> Result<WhereAFileMayStop> {
        refuse_a_newer_form(
            &format!("the recording `{recording_id}`"),
            self.kept_beside(recording_id)?,
        )?;
        let facts = self.facts_of(recording_id)?;
        Ok(if its_file_has_its_end(&facts) {
            WhereAFileMayStop::AtItsEnd
        } else {
            WhereAFileMayStop::Anywhere
        })
    }

    pub(super) fn limits(&self) -> RecordingLimits {
        self.limits.lock().limits
    }

    /// Whether the disk holding the recordings has less free than the limits leave; one whose
    /// free space does not read is taken to have enough.
    pub(super) fn the_disk_is_nearly_full(&self) -> bool {
        self.the_disk_would_be_nearly_full_with(0)
    }

    fn the_disk_would_be_nearly_full_with(&self, more_bytes: u64) -> bool {
        free_bytes_on_the_filesystem_holding(&self.directory).is_some_and(|free_bytes| {
            free_bytes < self.limits().least_free_bytes.saturating_add(more_bytes)
        })
    }

    /// Refuse what needs `bytes_it_needs` on the disk holding the recordings where that would leave
    /// less free than the limits do.
    fn refuse_where_the_disk_would_be_nearly_full(
        &self,
        what_is_refused: &str,
        bytes_it_needs: u64,
    ) -> Result<()> {
        if self.the_disk_would_be_nearly_full_with(bytes_it_needs) {
            return Err(Error::Runtime(format!(
                "{what_is_refused}: the disk holding {} would have less than the {} MB free that \
                 recordings leave free; make room on it or change the limit",
                self.directory.display(),
                self.limits().least_free_bytes.div_ceil(1_000_000)
            )));
        }
        Ok(())
    }

    /// Make the new, empty file of the recording `recording_id` of `what_it_is_of`, under way
    /// from now on, its `nodes` kept beside it. Refused while the disk is nearly full.
    pub(super) fn begin(
        &self,
        recording_id: &str,
        what_it_is_of: &WhatARecordingIsOf,
        nodes: &[InputValuesOfANodeAsARecordingBegan],
    ) -> Result<(PathBuf, File)> {
        self.make_the_directory()?;
        self.refuse_where_the_disk_would_be_nearly_full("nothing is recorded", 0)?;
        let path = self.path_of(recording_id);
        let could_not_be_made = |failure: std::io::Error| {
            Error::Runtime(format!(
                "the recording's file {} could not be made: {failure}",
                path.display()
            ))
        };
        let file = create_an_owner_only_file(&path).map_err(could_not_be_made)?;
        self.under_way
            .lock()
            .insert(recording_id.to_owned(), RecordingUnderWaySoFar::default());
        let began = file
            .metadata()
            .and_then(|made| made.modified())
            .map_err(could_not_be_made)
            .and_then(|made_at| {
                let facts = FactsKeptBesideARecording {
                    name: what_it_is_of.comp_name.clone(),
                    is_kept: false,
                    what_it_is_of: what_it_is_of.clone(),
                    runtime_version: env!("CARGO_PKG_VERSION").to_owned(),
                    form: FORM_OF_A_RECORDING,
                    began_at_unix_ms: unix_ms(made_at),
                    ended: None,
                };
                write_as_json(&self.path_of_the_input_values_of(recording_id), &nodes)?;
                self.write_the_facts(recording_id, &facts)
            });
        if let Err(refusal) = began {
            self.under_way.lock().remove(recording_id);
            // The recording that never began is refused either way.
            let _ = self.delete_its_files(recording_id);
            return Err(refusal);
        }
        self.announce_a_change_of(recording_id);
        Ok((path, file))
    }

    /// Keep how the recording `recording_id` ended, `None` when its file could not be written to
    /// its end, then delete the oldest that are not kept until all fit the limit, this one spared.
    pub(super) fn end(&self, recording_id: &str, ended: Option<EndOfASavedRecording>) {
        {
            let _one_change = self.one_change_at_a_time.lock();
            let kept = match ended {
                Some(ended) => self.facts_of(recording_id).and_then(|facts| {
                    let facts = FactsKeptBesideARecording {
                        ended: Some(ended),
                        ..facts
                    };
                    self.write_the_facts(recording_id, &facts)
                }),
                None => Ok(()),
            };
            if let Err(failure) = kept {
                tracing::error!("How the recording {recording_id} ended is not kept: {failure}");
            }
            self.under_way.lock().remove(recording_id);
            self.hold_all_to_the_limit_sparing(recording_id);
        }
        self.announce_a_change_of(recording_id);
    }

    /// Delete the oldest not kept until all fit the limit, this one spared; a failure is logged, as
    /// what was saved stays so.
    fn hold_all_to_the_limit_sparing(&self, spared_recording_id: &str) {
        if let Err(failure) = self.delete_the_oldest_until_all_fit_sparing(spared_recording_id) {
            tracing::error!("The recordings are not held to their limit: {failure}");
        }
    }

    fn delete_the_oldest_until_all_fit_sparing(&self, spared_recording_id: &str) -> Result<()> {
        let LimitsHeldTo {
            limits: RecordingLimits {
                most_bytes_in_all, ..
            },
            stand_in_for_ones_that_do_not_read,
        } = *self.limits.lock();
        if stand_in_for_ones_that_do_not_read {
            return Ok(());
        }
        let mut bytes_in_all = self.bytes_of_every_recording_file()?;
        let mut recordings = self.every_recording()?;
        recordings.retain(|recording| {
            !recording.is_kept
                && recording.ended.is_some()
                && recording.recording_id != spared_recording_id
        });
        recordings.sort_by_key(|recording| recording.began_at_unix_ms);
        for oldest in recordings {
            if bytes_in_all <= most_bytes_in_all {
                break;
            }
            if let Err(failure) = self.delete_its_files(&oldest.recording_id) {
                tracing::warn!("A recording deleted to make room is passed over: {failure}");
                continue;
            }
            bytes_in_all = bytes_in_all.saturating_sub(oldest.bytes);
            tracing::info!(
                "Deleted the recording {} to hold every recording to {most_bytes_in_all} bytes",
                oldest.recording_id
            );
            self.announce_a_change_of(&oldest.recording_id);
        }
        Ok(())
    }

    /// The name of every file in the directory, none while it is not made yet.
    fn every_file_name(&self) -> Result<Vec<String>> {
        match std::fs::read_dir(&self.directory) {
            Ok(entries) => Ok(entries
                .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
                .collect()),
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(failure) => Err(Error::Runtime(format!(
                "the recordings directory {} does not read: {failure}",
                self.directory.display()
            ))),
        }
    }

    /// The bytes every recording's file takes, one whose facts do not read too.
    fn bytes_of_every_recording_file(&self) -> Result<u64> {
        Ok(self
            .every_file_name()?
            .iter()
            .map(|file_name| self.directory.join(file_name))
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == RECORDING_FILE_EXTENSION)
            })
            .filter_map(|path| Some(path.metadata().ok()?.len()))
            .sum())
    }

    /// Every recording whose facts read, in no order, for a caller holding
    /// `one_change_at_a_time`, so none ends between the reading of its facts and of whether it is
    /// under way.
    fn every_recording(&self) -> Result<Vec<SavedRecordingOnTheWire>> {
        Ok(self
            .every_file_name()?
            .iter()
            .filter_map(|file_name| {
                let recording_id = file_name.strip_suffix(RECORDING_FACTS_FILE_SUFFIX)?;
                let recording = self
                    .facts_of(recording_id)
                    .and_then(|facts| self.as_it_stands(recording_id, facts));
                match recording {
                    Ok(recording) => Some(recording),
                    // Facts whose recording's file is gone.
                    Err(Error::NotFound(_)) => None,
                    Err(failure) => {
                        tracing::warn!("A recording is left out: {failure}");
                        None
                    }
                }
            })
            .collect())
    }

    fn as_it_stands(
        &self,
        recording_id: &str,
        facts: FactsKeptBesideARecording,
    ) -> Result<SavedRecordingOnTheWire> {
        let path = self.path_of(recording_id);
        let file = path
            .metadata()
            .map_err(|failure| the_recording_does_not_read(recording_id, &failure))?;
        let so_far = self.under_way.lock().get(recording_id).copied();
        let ended = facts.ended.or_else(|| {
            so_far.is_none().then(|| {
                the_end_of_one_interrupted(file.modified().map_or(0, |last_written_at| {
                    unix_ms(last_written_at).saturating_sub(facts.began_at_unix_ms)
                }))
            })
        });
        let WhatARecordingIsOf {
            project_id,
            project_name,
            comp_name,
            beat,
            graphics_device,
            packages,
            counts_graphics_work,
            counts_each_mesh,
            counts_shader_numbers,
            nodes: _,
        } = facts.what_it_is_of;
        Ok(SavedRecordingOnTheWire {
            recording_id: recording_id.to_owned(),
            name: facts.name,
            is_kept: facts.is_kept,
            project_id,
            project_name,
            comp_name,
            beat,
            runtime_version: facts.runtime_version,
            packages,
            graphics_device,
            counts_graphics_work,
            counts_each_mesh,
            counts_shader_numbers,
            began_at_unix_ms: facts.began_at_unix_ms,
            path,
            bytes: file.len(),
            so_far,
            ended,
        })
    }

    fn facts_of(&self, recording_id: &str) -> Result<FactsKeptBesideARecording> {
        self.kept_beside(recording_id)
    }

    /// `Kept` of what is kept beside the recording `recording_id`.
    fn kept_beside<Kept: DeserializeOwned>(&self, recording_id: &str) -> Result<Kept> {
        refuse_an_id_that_is_not_one_file_name(recording_id)?;
        let facts = std::fs::read(self.path_of_the_facts_of(recording_id))
            .map_err(|failure| the_recording_does_not_read(recording_id, &failure))?;
        serde_json::from_slice(&facts).map_err(|failure| {
            Error::Runtime(format!(
                "what is kept of the recording `{recording_id}` does not read: {failure}"
            ))
        })
    }

    fn write_the_facts(&self, recording_id: &str, facts: &FactsKeptBesideARecording) -> Result<()> {
        write_as_json(&self.path_of_the_facts_of(recording_id), facts)
    }

    /// Delete the recording's file, then what is kept beside it. What could not be deleted of that
    /// is logged and left: the recording is gone, and it takes next to no space.
    fn delete_its_files(&self, recording_id: &str) -> Result<()> {
        remove_a_file_that_may_be_gone(&self.path_of(recording_id))?;
        for beside_it in [
            self.path_of_the_facts_of(recording_id),
            self.path_of_the_input_values_of(recording_id),
            self.path_of_the_meshes_of(recording_id),
            self.path_of_the_shader_numbers_of(recording_id),
        ] {
            if let Err(failure) = remove_a_file_that_may_be_gone(&beside_it) {
                tracing::warn!(
                    "What was kept beside the deleted recording {recording_id} is left: {failure}"
                );
            }
        }
        Ok(())
    }

    fn refuse_one_under_way(&self, recording_id: &str) -> Result<()> {
        if self.under_way.lock().contains_key(recording_id) {
            return Err(Error::Configuration(format!(
                "the recording `{recording_id}` is under way; stop it first"
            )));
        }
        Ok(())
    }

    fn make_the_directory(&self) -> Result<()> {
        create_an_owner_only_directory_and_its_missing_parents(&self.directory).map_err(|failure| {
            Error::Runtime(format!(
                "the recordings directory {} could not be made: {failure}",
                self.directory.display()
            ))
        })
    }

    fn path_of(&self, recording_id: &str) -> PathBuf {
        self.directory
            .join(format!("{recording_id}.{RECORDING_FILE_EXTENSION}"))
    }

    fn path_of_the_facts_of(&self, recording_id: &str) -> PathBuf {
        self.directory
            .join(format!("{recording_id}{RECORDING_FACTS_FILE_SUFFIX}"))
    }

    fn path_of_the_input_values_of(&self, recording_id: &str) -> PathBuf {
        self.directory
            .join(format!("{recording_id}{INPUT_VALUES_FILE_SUFFIX}"))
    }

    fn path_of_the_shader_numbers_of(&self, recording_id: &str) -> PathBuf {
        self.directory
            .join(format!("{recording_id}{SHADER_NUMBERS_FILE_SUFFIX}"))
    }

    fn path_of_the_meshes_of(&self, recording_id: &str) -> PathBuf {
        self.directory
            .join(format!("{recording_id}{MESHES_FILE_SUFFIX}"))
    }

    fn announce_a_change_of(&self, recording_id: &str) {
        self.announce(ChangeOfTheSavedRecordings::Recording(
            recording_id.to_owned(),
        ));
    }

    fn announce(&self, change: ChangeOfTheSavedRecordings) {
        let _no_listener_is_fine = self.changes.send(change);
    }
}

/// Whether the file of the recording `facts` are of goes on to the recording's end, as its runtime
/// wrote it.
fn its_file_has_its_end(facts: &FactsKeptBesideARecording) -> bool {
    facts
        .ended
        .as_ref()
        .is_some_and(|ended| ended.because != WhyARecordingEndedOnTheWire::Interrupted)
}

/// The end of a recording whose runtime was gone before it ended.
fn the_end_of_one_interrupted(recorded_for_ms: u64) -> EndOfASavedRecording {
    EndOfASavedRecording {
        recorded_for_ms,
        events: None,
        because: WhyARecordingEndedOnTheWire::Interrupted,
        graphics_card: None,
        threads_on_cores: None,
    }
}

/// Refuse `what_is_read` in a form newer than this runtime's.
fn refuse_a_newer_form(
    what_is_read: &str,
    FormOfARecording {
        runtime_version,
        form,
    }: FormOfARecording,
) -> Result<()> {
    if form > FORM_OF_A_RECORDING {
        return Err(Error::Configuration(format!(
            "{what_is_read} is from a newer version, Tatolab {runtime_version}, in a form this \
             one, {}, does not read; update Tatolab to read it",
            env!("CARGO_PKG_VERSION")
        )));
    }
    Ok(())
}

/// `name` as `who_takes_it` is named from now on. Refused for one that is blank or holds a control
/// character.
fn the_name_taken<'name>(who_takes_it: &str, name: &'name str) -> Result<&'name str> {
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_control) {
        return Err(Error::Configuration(format!(
            "{who_takes_it} takes a name that is not blank and holds no control character"
        )));
    }
    Ok(name)
}

fn refuse_an_id_that_is_not_one_file_name(recording_id: &str) -> Result<()> {
    match Path::new(recording_id).components().collect::<Vec<_>>()[..] {
        [Component::Normal(name)] if name == recording_id => Ok(()),
        _ => Err(there_is_no_recording(recording_id)),
    }
}

pub(super) fn there_is_no_recording(recording_id: &str) -> Error {
    Error::NotFound(format!("there is no recording `{recording_id}`"))
}

pub(super) fn the_recording_does_not_read(recording_id: &str, failure: &std::io::Error) -> Error {
    if failure.kind() == std::io::ErrorKind::NotFound {
        there_is_no_recording(recording_id)
    } else {
        Error::Runtime(format!(
            "the recording `{recording_id}` does not read: {failure}"
        ))
    }
}

fn remove_a_file_that_may_be_gone(path: &Path) -> Result<()> {
    match remove_a_file_once_no_program_holds_it(path) {
        Err(failure) if failure.kind() != std::io::ErrorKind::NotFound => {
            Err(Error::Runtime(format!(
                "the recording's file {} could not be deleted: {failure}",
                path.display()
            )))
        }
        _ => Ok(()),
    }
}

/// What [`write_as_json`] wrote at `path`; `None` where nothing is.
fn read_as_json_where_there_is_one<Kept: DeserializeOwned>(path: &Path) -> Result<Option<Kept>> {
    let does_not_read = |failure: std::io::Error| {
        Error::Runtime(format!("{} does not read: {failure}", path.display()))
    };
    match std::fs::read(path) {
        Ok(kept) => serde_json::from_slice(&kept)
            .map(Some)
            .map_err(|failure| does_not_read(failure.into())),
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(failure) => Err(does_not_read(failure)),
    }
}

fn write_as_json(path: &Path, written: &impl Serialize) -> Result<()> {
    serde_json::to_vec_pretty(written)
        .map_err(std::io::Error::from)
        .and_then(|json| write_an_owner_only_file_whole(path, &json))
        .map_err(|failure| {
            Error::Runtime(format!(
                "{} could not be written: {failure}",
                path.display()
            ))
        })
}

/// `at` in milliseconds since 1970 began, zero for a time before it.
fn unix_ms(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since_1970| since_1970.as_millis() as u64)
}

#[cfg(test)]
pub(super) mod tests;
