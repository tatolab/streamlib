// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A recording exported into a file of its own, and one imported from such a file, which another
//! runtime may have made.

use std::fs::File;
use std::io::Write;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    EndOfASavedRecording, EventsOfASavedRecording, ExportRecordingToolResult,
    GraphicsDeviceOfARecording, ImportRecordingToolResult, ProjectBeat, TotalOfARecordedMesh,
    TotalOfARecordedShaderNumber, WhyARecordingEndedOnTheWire,
};
use streamlib_runtime_client_contract::once_no_program_holds_it::remove_a_file_once_no_program_holds_it;
use streamlib_runtime_client_contract::owner_only_file_written_whole::create_an_owner_only_file;

use super::super::perfetto_trace_encoding::{FactName, packet_an_export_puts_first};
use super::super::performance_recordings_of_this_runtime::an_id_for_a_recording_of;
use super::super::recording_read_into_memory::{
    MOST_BYTES_READ, RecordingInMemory, WhatAFileSaysOfItsRecording, WhereAFileMayStop,
    WhyARecordingDoesNotRead, read_a_recording_into_memory,
};
use super::{
    FORM_OF_A_RECORDING, FactsKeptBesideARecording, FormOfARecording, SavedPerformanceRecordings,
    WhatARecordingIsOf, refuse_a_newer_form, the_name_taken, unix_ms, write_as_json,
};
use crate::core::{Error, Result};

/// What an export's answer says of what the copy holds.
const NOTICE_OF_THE_NAMES_IN_AN_EXPORTED_RECORDING: &str = "The file names the project, its comp and each node that ran, private ones too, the packages they come from with the folder of each installed from one, and this machine's graphics device: whoever is handed it can read them.";

/// What an exported file holds before its recording: what was kept beside it, but for the input
/// values it began with, which a person handing the file over may not know it would hold.
#[derive(Debug, Serialize, Deserialize)]
struct PutInAnExportedFile {
    #[serde(flatten)]
    facts: FactsKeptBesideARecording,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    meshes: Option<Vec<TotalOfARecordedMesh>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shader_numbers: Option<Vec<TotalOfARecordedShaderNumber>>,
}

impl SavedPerformanceRecordings {
    /// Copy the recording `recording_id`, with what is kept beside it but its input values, into
    /// the new file `to`. Refused while it is under way, and for a `to` that is relative or there
    /// already.
    pub fn export(&self, recording_id: &str, to: &Path) -> Result<ExportRecordingToolResult> {
        self.refuse_one_under_way(recording_id)?;
        refuse_a_relative_path("exported to", to)?;
        let put_first = PutInAnExportedFile {
            facts: self.facts_of(recording_id)?,
            meshes: self.meshes_it_counted(recording_id)?,
            shader_numbers: self.shader_numbers_it_counted(recording_id)?,
        };
        let could_not_be_exported = |failure: std::io::Error| {
            Error::Runtime(format!(
                "the recording `{recording_id}` could not be exported to {}: {failure}",
                to.display()
            ))
        };
        let put_first = serde_json::to_string(&put_first)
            .map_err(|failure| could_not_be_exported(failure.into()))?;
        // First, as the file of a recording whose runtime was gone may stop inside a packet.
        let put_first = packet_an_export_puts_first(&put_first);
        let mut recorded = File::open(self.path_of(recording_id)).map_err(could_not_be_exported)?;
        let mut copy = create_an_owner_only_file(to).map_err(could_not_be_exported)?;
        let bytes = copy
            .write_all(&put_first)
            .and_then(|()| std::io::copy(&mut recorded, &mut copy))
            .and_then(|bytes| copy.sync_all().map(|()| bytes + put_first.len() as u64))
            .map_err(|failure| {
                let _ = remove_a_file_once_no_program_holds_it(to);
                could_not_be_exported(failure)
            })?;
        Ok(ExportRecordingToolResult {
            recording_id: recording_id.to_owned(),
            path: to.to_path_buf(),
            bytes,
            notice: NOTICE_OF_THE_NAMES_IN_AN_EXPORTED_RECORDING.to_owned(),
        })
    }

    /// Save the recording in the file `from` among these, under an id of its own, as `name` or the
    /// file's name without its extension. Refused for a `from` that is relative or no whole
    /// recording of Tatolab's, and while the disk is nearly full.
    pub fn import(&self, from: &Path, name: Option<&str>) -> Result<ImportRecordingToolResult> {
        refuse_a_relative_path("imported from", from)?;
        let name = name
            .map(|name| the_name_taken("an imported recording", name))
            .transpose()?;
        let could_not_be_imported = |failure: std::io::Error| {
            Error::Configuration(format!(
                "no recording could be imported from {}: {failure}",
                from.display()
            ))
        };
        // Before it is opened: a pipe opened to be read waits for a writer.
        let file = from.metadata().map_err(could_not_be_imported)?;
        if !file.is_file() {
            return Err(Error::Configuration(format!(
                "no recording is imported from {}, which is no file",
                from.display()
            )));
        }
        if file.len() > MOST_BYTES_READ {
            return Err(Error::Configuration(format!(
                "the recording in {} is too large to read; open it in Perfetto",
                from.display()
            )));
        }
        self.make_the_directory()?;
        self.refuse_while_the_disk_is_nearly_full("nothing is imported")?;
        // Read in place, so a file that is no recording is never copied.
        let recording = read_what_may_be_a_recording(from)?;
        let last_written_at_unix_ms = file.modified().map_or(0, unix_ms);
        let PutInAnExportedFile {
            mut facts,
            meshes,
            shader_numbers,
        } = what_was_kept_beside(&recording, from, last_written_at_unix_ms)?;
        if let Some(name) = name.or_else(|| from.file_stem()?.to_str()) {
            facts.name = name.to_owned();
        }
        facts.is_kept = false;
        let recording_id = an_id_for_a_recording_of(&facts.what_it_is_of.comp_name);
        let copied = File::open(from)
            .and_then(|mut recorded| {
                let mut copy = create_an_owner_only_file(&self.path_of(&recording_id))?;
                std::io::copy(&mut recorded, &mut copy)?;
                copy.sync_all()
            })
            .map_err(could_not_be_imported);
        let imported = {
            let _one_change = self.one_change_at_a_time.lock();
            copied
                .and_then(|()| match &meshes {
                    Some(meshes) => self.keep_the_meshes_of(&recording_id, meshes),
                    None => Ok(()),
                })
                .and_then(|()| match &shader_numbers {
                    Some(numbers) => self.keep_the_shader_numbers_of(&recording_id, numbers),
                    None => Ok(()),
                })
                // Last: it is listed once its facts are there.
                .and_then(|()| {
                    write_as_json(&self.path_of_the_facts_of(&recording_id), &facts)?;
                    self.as_it_stands(&recording_id, facts)
                })
                .inspect_err(|_| {
                    // It is refused either way.
                    let _ = self.delete_its_files(&recording_id);
                })?
        };
        {
            let _one_change = self.one_change_at_a_time.lock();
            if let Err(failure) = self.delete_the_oldest_until_all_fit_sparing(&recording_id) {
                tracing::error!("The recordings are not held to their limit: {failure}");
            }
        }
        self.announce_a_change_of(&recording_id);
        Ok(ImportRecordingToolResult {
            recording: imported,
        })
    }
}

fn refuse_a_relative_path(what_is_done: &str, path: &Path) -> Result<()> {
    if path.is_absolute() {
        return Ok(());
    }
    Err(Error::Configuration(format!(
        "a recording is {what_is_done} an absolute path, not `{}`",
        path.display()
    )))
}

fn read_what_may_be_a_recording(from: &Path) -> Result<RecordingInMemory> {
    read_a_recording_into_memory(from, WhereAFileMayStop::Anywhere).map_err(|why| {
        let why = match why {
            WhyARecordingDoesNotRead::TheFile(failure) => failure.to_string(),
            WhyARecordingDoesNotRead::TooLarge => "it is too large".to_owned(),
            WhyARecordingDoesNotRead::Damaged {
                what_is_wrong,
                at_byte,
            } => format!("byte {at_byte} has {what_is_wrong}"),
        };
        Error::Configuration(format!(
            "{} does not read as a recording of Tatolab's: {why}",
            from.display()
        ))
    })
}

/// What the runtime that made `recording`, read from `from`, kept beside it: what its export put in
/// the file, or what the end of a file exported before exports did says.
fn what_was_kept_beside(
    recording: &RecordingInMemory,
    from: &Path,
    last_written_at_unix_ms: u64,
) -> Result<PutInAnExportedFile> {
    let recorded_for_ms = recording.lasted_ns / 1_000_000;
    let Some(put_there) = &recording.says_of_itself.put_there_by_an_export else {
        let facts = facts_its_end_states(
            &recording.says_of_itself,
            recorded_for_ms,
            last_written_at_unix_ms,
        );
        return facts
            .map(|facts| PutInAnExportedFile {
                facts,
                meshes: None,
                shader_numbers: None,
            })
            .ok_or_else(|| {
                Error::Configuration(format!(
                    "{} does not say what it is a recording of: it is none of Tatolab's, or its \
                     runtime was gone before it ended",
                    from.display()
                ))
            });
    };
    refuse_a_newer_form(
        &format!("the recording in {}", from.display()),
        read_as_json::<FormOfARecording>(put_there, from)?,
    )?;
    let mut kept: PutInAnExportedFile = read_as_json(put_there, from)?;
    // Told by when its file was last written otherwise, which for the copy is now.
    kept.facts
        .ended
        .get_or_insert_with(|| EndOfASavedRecording {
            recorded_for_ms,
            events: None,
            because: WhyARecordingEndedOnTheWire::Interrupted,
            graphics_card: None,
            threads_on_cores: None,
        });
    Ok(kept)
}

fn read_as_json<Kept: DeserializeOwned>(json: &[u8], from: &Path) -> Result<Kept> {
    serde_json::from_slice(json).map_err(|failure| {
        Error::Configuration(format!(
            "what {} says of its recording does not read: {failure}",
            from.display()
        ))
    })
}

/// The facts the end of a file states, `says`; `None` for one that has no such end.
fn facts_its_end_states(
    says: &WhatAFileSaysOfItsRecording,
    recorded_for_ms: u64,
    last_written_at_unix_ms: u64,
) -> Option<FactsKeptBesideARecording> {
    let text = |fact| says.text(fact).map(str::to_owned);
    let beat_part = |fact| u32::try_from(says.number(fact)?).ok();
    let comp_name = text(FactName::CompName)?;
    Some(FactsKeptBesideARecording {
        name: comp_name.clone(),
        is_kept: false,
        what_it_is_of: WhatARecordingIsOf {
            project_id: text(FactName::ProjectId)?,
            project_name: text(FactName::ProjectName)?,
            comp_name,
            beat: beat_part(FactName::BeatFrames)
                .zip(beat_part(FactName::BeatPerSeconds))
                .and_then(|(frames, per_seconds)| ProjectBeat::new(frames, per_seconds)),
            graphics_device: text(FactName::GraphicsDevice)
                .zip(text(FactName::GraphicsDriver))
                .map(|(name, driver)| GraphicsDeviceOfARecording { name, driver }),
            packages: None,
            counts_graphics_work: says.number(FactName::CountsGraphicsWork) == Some(1),
            counts_each_mesh: false,
            counts_shader_numbers: false,
            nodes: Vec::new(),
        },
        runtime_version: text(FactName::RuntimeVersion)?,
        form: FORM_OF_A_RECORDING,
        began_at_unix_ms: last_written_at_unix_ms.saturating_sub(recorded_for_ms),
        ended: Some(EndOfASavedRecording {
            recorded_for_ms,
            events: says
                .number(FactName::EventsRecorded)
                .zip(says.number(FactName::EventsLost))
                .map(|(recorded, lost)| EventsOfASavedRecording { recorded, lost }),
            because: serde_json::from_value(Value::String(text(FactName::EndedBecause)?)).ok()?,
            graphics_card: None,
            threads_on_cores: None,
        }),
    })
}

#[cfg(test)]
mod tests;
