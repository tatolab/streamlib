// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The sounds placed in a stage: its `SpatialAudio` prims, as USD's `UsdMedia` schema has them.

use openusd::{sdf, tf, usd};

use super::{SceneStage, value_of};
use crate::scene_drawing::{is_invisible, meters_per_unit, number_at, resolved_asset_path};
use crate::scene_refusal::SceneRefusal;

/// The schema type of a prim that plays a sound.
const SPATIAL_AUDIO: &str = "SpatialAudio";
/// How far from a sound, in meters, it is as loud as its file: Tatolab's own attribute, as USD
/// has none.
const FULL_VOLUME_WITHIN: &str = "tatolab:audio:fullVolumeWithin";

/// When a sound plays, as `playbackMode` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playback {
    /// Whether it starts over at its file's end.
    pub loops: bool,
    /// Whether it plays from the stage's start, not from `startTime`.
    pub from_the_stage_start: bool,
    /// Whether it stops at `endTime`.
    pub stops_at_the_end_time: bool,
}

impl Playback {
    /// The playback a `playbackMode` token names; what the schema defaults to for any other.
    fn named(mode: &str) -> Self {
        Self {
            loops: mode.starts_with("loop"),
            from_the_stage_start: mode == "loopFromStage",
            stops_at_the_end_time: mode.ends_with("ToEnd"),
        }
    }
}

/// One sound of a stage.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedSound {
    /// Its prim's path.
    pub path: String,
    /// Its file, resolved as the layer naming it has it.
    pub file: String,
    /// Whether it is heard from where its prim is, not as it was recorded.
    pub spatial: bool,
    pub playback: Playback,
    /// When it starts and stops, in seconds on the stage's time line.
    pub start: f64,
    pub end: f64,
    /// How far into its file it starts, in seconds.
    pub media_offset: f64,
    /// How loud it is played, and whether that changes over time.
    pub gain: f64,
    pub gain_changes: bool,
    /// How far from it, in meters, it is as loud as its file, where the prim says.
    pub full_volume_within: Option<f64>,
}

fn token(prim: &usd::Prim, name: &str) -> Result<Option<String>, SceneRefusal> {
    Ok(value_of::<tf::Token>(&prim.attribute(name))?.map(|token| token.as_str().to_owned()))
}

/// A time code attribute's value, authored as a time code or a double.
fn time_code(prim: &usd::Prim, name: &str) -> Option<f64> {
    let attribute = prim.attribute(name);
    match attribute.get::<sdf::TimeCode>() {
        Ok(Some(code)) => Some(code.value()),
        _ => number_at(&attribute, None),
    }
}

impl SceneStage {
    /// Every sound of the stage that names a file, in prim order. One under an invisible or
    /// inactive prim, or one inside an instance, is left out.
    pub fn sounds(&self) -> Result<Vec<PlacedSound>, SceneRefusal> {
        let stage = self.stage()?;
        let rate = stage.time_codes_per_second();
        let mut sounds = Vec::new();
        for prim in self.visible_prims_of_type(SPATIAL_AUDIO)? {
            let Some(file) = value_of::<sdf::AssetPath>(&prim.attribute("filePath"))?
                .map(|file| resolved_asset_path(&file))
                .filter(|file| !file.is_empty())
            else {
                continue;
            };
            let playback = Playback::named(
                &token(&prim, "playbackMode")?.unwrap_or_else(|| "onceFromStart".to_owned()),
            );
            let gain = prim.attribute("gain");
            let start = if playback.from_the_stage_start {
                stage.start_time_code()
            } else {
                time_code(&prim, "startTime").unwrap_or(0.0)
            };
            sounds.push(PlacedSound {
                path: prim.path().to_string(),
                file,
                spatial: token(&prim, "auralMode")?.as_deref() != Some("nonSpatial"),
                playback,
                start: start / rate,
                end: time_code(&prim, "endTime").unwrap_or(0.0) / rate,
                media_offset: number_at(&prim.attribute("mediaOffset"), None).unwrap_or(0.0),
                gain: number_at(&gain, None).unwrap_or(1.0),
                gain_changes: !gain
                    .time_sample_times()
                    .map_err(SceneRefusal::stage)?
                    .is_empty(),
                full_volume_within: number_at(&prim.attribute(FULL_VOLUME_WITHIN), None),
            });
        }
        Ok(sounds)
    }

    /// How loud the sound at `prim_path` is played at `time_code`.
    pub fn gain_of_the_sound_at(
        &self,
        prim_path: &str,
        time_code: f64,
    ) -> Result<f64, SceneRefusal> {
        let gain = self.defined_prim(prim_path)?.attribute("gain");
        Ok(number_at(&gain, Some(usd::TimeCode::new(time_code))).unwrap_or(1.0))
    }

    /// The path of the first visible camera of the stage, or `None` for a stage without one.
    pub fn first_visible_camera(&self) -> Result<Option<String>, SceneRefusal> {
        Ok(self
            .visible_prims_of_type("Camera")?
            .first()
            .map(|prim| prim.path().to_string()))
    }

    /// How many time codes a second of the stage's time line holds, and how many meters one of
    /// its units is: a hundredth where it does not say, as USD has it.
    pub fn time_and_length_units(&self) -> Result<(f64, f64), SceneRefusal> {
        let stage = self.stage()?;
        Ok((stage.time_codes_per_second(), meters_per_unit(stage)))
    }

    /// The prims of `schema` that are defined, active and not under an invisible one.
    fn visible_prims_of_type(&self, schema: &str) -> Result<Vec<usd::Prim>, SceneRefusal> {
        let mut found = Vec::new();
        for prim in self.composed_prims()? {
            let is_one = prim
                .type_name()
                .map_err(SceneRefusal::stage)?
                .is_some_and(|name| name.as_str() == schema);
            if is_one
                && prim.is_defined().map_err(SceneRefusal::stage)?
                && prim.is_active().map_err(SceneRefusal::stage)?
                && !is_invisible(self.stage()?, prim.path())?
            {
                found.push(prim);
            }
        }
        Ok(found)
    }
}
