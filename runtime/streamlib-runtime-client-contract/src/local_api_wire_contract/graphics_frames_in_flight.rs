// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! How many frames each node of a project may have on the GPU at once, as its project file
//! writes it and `graph` answers it.

use serde::{Deserialize, Serialize};

/// The most frames each node of a project may have submitted to the GPU and not yet finished:
/// 1 or 2, and 2 for a project that names none. Two keep the GPU busy while the next frame is
/// prepared; one is the least delay from input to picture, and the slower where the GPU is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct GraphicsFramesInFlight(u32);

impl GraphicsFramesInFlight {
    /// The most any project may name: as many as each kernel holds descriptor sets for, past
    /// which a frame would wait for the GPU.
    pub const MOST: u32 = 2;
    /// What a project that names none runs with.
    pub const DEFAULT: Self = Self(Self::MOST);

    /// `frames` in flight; refused for none and for more than [`Self::MOST`].
    pub fn of(frames: u32) -> Result<Self, String> {
        if (1..=Self::MOST).contains(&frames) {
            Ok(Self(frames))
        } else {
            Err(format!(
                "a project's graphics frames in flight are 1 or {}, not {frames}",
                Self::MOST
            ))
        }
    }

    /// How many frames.
    pub const fn frames(self) -> u32 {
        self.0
    }

    /// Whether this is what a project that names none runs with.
    pub fn is_the_default(&self) -> bool {
        *self == Self::DEFAULT
    }
}

impl Default for GraphicsFramesInFlight {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl TryFrom<u32> for GraphicsFramesInFlight {
    type Error = String;

    fn try_from(frames: u32) -> Result<Self, Self::Error> {
        Self::of(frames)
    }
}

impl From<GraphicsFramesInFlight> for u32 {
    fn from(frames: GraphicsFramesInFlight) -> Self {
        frames.0
    }
}

#[cfg(feature = "json-schema")]
impl schemars::JsonSchema for GraphicsFramesInFlight {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "GraphicsFramesInFlight".into()
    }

    fn json_schema(_generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "oneOf": (1..=Self::MOST)
                .map(|frames| serde_json::json!({ "type": "integer", "const": frames }))
                .collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_names_one_or_two_frames_and_no_other_count() {
        for frames in 1..=GraphicsFramesInFlight::MOST {
            let named: GraphicsFramesInFlight = serde_json::from_value(frames.into()).unwrap();
            assert_eq!(serde_json::to_value(named).unwrap(), frames);
        }
        for refused in [0, GraphicsFramesInFlight::MOST + 1] {
            let why = serde_json::from_value::<GraphicsFramesInFlight>(refused.into())
                .expect_err("no such count")
                .to_string();
            assert!(why.contains("1 or 2"), "{why}");
        }
    }
}
