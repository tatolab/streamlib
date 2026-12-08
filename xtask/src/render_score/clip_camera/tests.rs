// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn clip() -> MovingClipPlan {
    MovingClipPlan {
        frames_per_second: 2,
        seconds: 1,
        start: CameraPose {
            translate: [-1.0, 2.0, 4.0],
            rotate_xyz_degrees: [-9.0, -4.0, 0.0],
        },
        end: CameraPose {
            translate: [1.0, 2.0, 4.0],
            rotate_xyz_degrees: [-9.0, 4.0, 0.0],
        },
    }
}

#[test]
fn the_layer_holds_one_time_sample_per_frame_on_the_camera_prim() {
    let layer = clip_camera_layer(&clip(), "/Set/Shot").unwrap();

    assert_eq!(
        layer.split_once("\n)\n\n").unwrap().1,
        "over \"Set\"\n{\n    over \"Shot\"\n    {\n        \
         double3 xformOp:translate.timeSamples = {\n            \
         0: (-1, 2, 4),\n            1: (0, 2, 4),\n            2: (1, 2, 4),\n        }\n        \
         float3 xformOp:rotateXYZ.timeSamples = {\n            \
         0: (-9, -4, 0),\n            1: (-9, 0, 0),\n            2: (-9, 4, 0),\n        }\n    \
         }\n}\n"
    );
    assert!(layer.starts_with("#usda 1.0\n"));
    assert!(layer.contains("endTimeCode = 2\n"));
    assert!(!layer.contains("timeCodesPerSecond"));
}

#[test]
fn a_camera_prim_that_is_no_absolute_prim_path_is_refused() {
    for prim in ["Set/Shot", "/", "/Set/", "/Set/Sh\"ot"] {
        assert!(clip_camera_layer(&clip(), prim).is_err(), "{prim:?}");
    }
}

#[test]
fn a_clip_with_no_duration_is_refused() {
    for (frames_per_second, seconds) in [(0, 1), (2, 0)] {
        let clip = MovingClipPlan {
            frames_per_second,
            seconds,
            ..clip()
        };
        assert!(clip_camera_layer(&clip, "/Set/Shot").is_err());
    }
}
