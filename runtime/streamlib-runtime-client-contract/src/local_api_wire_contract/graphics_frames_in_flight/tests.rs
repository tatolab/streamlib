// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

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
