// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Value, json};

use super::{PROJECT_ID, PROJECT_NAME};
use crate::control_operation::ControlOperationExample;

const RECORDING: &str = "night-show-ck3f8a1b2c4d5e6f7g8h9i0j";
const RECORDING_FILE: &str =
    "/home/ada/.local/state/tatolab/recordings/night-show-ck3f8a1b2c4d5e6f7g8h9i0j.pftrace";

pub(in crate::control_operations) const START_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "project_id": PROJECT_ID, "seconds": 30 }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "project_id": PROJECT_ID,
                "path": RECORDING_FILE,
                "ends_by_itself_after_seconds": 30,
                "counts_graphics_work": false,
                "counts_each_mesh": false,
                "counts_shader_numbers": false,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const ADD_RECORDING_MARKER: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "name": "Turned the bloom up" }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "name": "Turned the bloom up",
                "after_ns": 2_140_033_512_u64,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const STOP_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "project_id": PROJECT_ID,
                "path": RECORDING_FILE,
                "recorded_for_ms": 5012,
                "events_recorded": 602,
                "events_lost": 0,
                "ended_because": "stopped",
            })
        }),
        refusal: None,
    };

/// The recording as `list_recordings` lists it, named `name` and kept or not.
fn the_recording(name: &str, is_kept: bool) -> Value {
    json!({
        "recording_id": RECORDING,
        "name": name,
        "is_kept": is_kept,
        "project_id": PROJECT_ID,
        "project_name": PROJECT_NAME,
        "comp_name": "main",
        "beat": { "frames": 60, "per_seconds": 1 },
        "runtime_version": "0.68.82",
        "graphics_device": {
            "name": "NVIDIA GeForce RTX 3090",
            "driver": "NVIDIA 595.112.07",
        },
        "began_at_unix_ms": 1_798_600_000_000_u64,
        "path": RECORDING_FILE,
        "bytes": 48_213,
        "ended": {
            "recorded_for_ms": 5012,
            "events": { "recorded": 602, "lost": 0 },
            "because": "stopped",
            "graphics_card": {
                "clock_mhz": { "lowest": 1_695, "highest": 1_905 },
                "temperature_celsius": { "lowest": 64, "highest": 71 },
            },
        },
    })
}

/// A second recording of the same project, as `list_recordings` lists it while it is under way.
fn the_recording_under_way() -> Value {
    let mut recording = the_recording("main again", false);
    recording["recording_id"] = json!("main-r7d2k9x4c1v8b5n3m6q0w2e5");
    recording["path"] = json!(RECORDING_FILE.replace(RECORDING, "main-r7d2k9x4c1v8b5n3m6q0w2e5"));
    recording["so_far"] = json!({
        "recorded_for_ms": 2_310,
        "events": { "recorded": 278, "lost": 0 },
    });
    if let Some(fields) = recording.as_object_mut() {
        fields.remove("ended");
    }
    recording
}

pub(in crate::control_operations) const LIST_RECORDINGS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({}),
        answer: Some(|| {
            json!({
                "recordings": [the_recording_under_way(), the_recording("main", false)],
                "limits": {
                    "most_bytes_in_all": 10_000_000_000_u64,
                    "longest_seconds": 300,
                    "least_free_bytes": 1_000_000_000,
                },
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const CHANGE_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "name": "Before the fix", "is_kept": true }),
        answer: Some(|| json!({ "recording": the_recording("Before the fix", true) })),
        refusal: None,
    };

pub(in crate::control_operations) const EXPORT_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "to": "/home/ada/before-the-fix.pftrace" }),
        answer: Some(|| {
            json!({
                "recording_id": RECORDING,
                "path": "/home/ada/before-the-fix.pftrace",
                "bytes": 48_213,
                "notice": "The file names the project, its comp and each node that ran, private ones too, the packages they come from with the folder of each installed from one, and this machine's graphics device: whoever is handed it can read them.",
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const IMPORT_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "from": "/home/ada/before-the-fix.pftrace" }),
        answer: Some(|| json!({ "recording": the_recording("before-the-fix", false) })),
        refusal: None,
    };

pub(in crate::control_operations) const DELETE_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING }),
        answer: Some(|| json!({ "recording_id": RECORDING })),
        refusal: None,
    };

pub(in crate::control_operations) const CHANGE_RECORDING_LIMITS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "most_bytes_in_all": 2_000_000_000 }),
        answer: Some(|| {
            json!({
                "limits": {
                    "most_bytes_in_all": 2_000_000_000,
                    "longest_seconds": 300,
                    "least_free_bytes": 1_000_000_000,
                },
            })
        }),
        refusal: None,
    };

const NODE_ID: &str = "9b2f6c1e-4a53-4d0b-8f39-1c7e5a2d6b84";

pub(in crate::control_operations) const LIST_RECORDED_RUNS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "at_most": 1 }),
        answer: Some(|| {
            json!({
                "runs": [{
                    "node": "scene_render",
                    "node_id": NODE_ID,
                    "tick": 214,
                    "tick_counts": "beat",
                    "beat_epoch": 1,
                    "began_after_ns": 3_566_912_004_u64,
                    "lasted_ns": 21_480_113,
                    "thread_processor_time_ns": 2_310_442,
                }],
                "more": true,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const TOTAL_RECORDED_BLOCKS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "from_ns": 2_000_000_000_u64, "at_most": 2 }),
        answer: Some(|| {
            json!({
                "totals": [
                    {
                        "name": "scene_render",
                        "kind": "node",
                        "row": 4,
                        "node": "scene_render",
                        "block_count": 180,
                        "lasted_ns_in_all": 720_198_440,
                        "lasted_ns_outside_of_those_inside": 97_310_020,
                        "median_lasted_ns": 3_998_310,
                        "longest_lasted_ns": 21_480_113,
                    },
                    {
                        "name": "sort splats",
                        "kind": "blocks",
                        "row": 5,
                        "node": "scene_render",
                        "inside_of": 0,
                        "block_count": 180,
                        "lasted_ns_in_all": 622_888_420,
                        "lasted_ns_outside_of_those_inside": 622_888_420,
                        "median_lasted_ns": 3_450_070,
                        "longest_lasted_ns": 20_015_602,
                    },
                ],
                "more": true,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const TOTAL_RECORDED_MESHES: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "at_most": 1 }),
        answer: Some(|| {
            json!({
                "meshes": [{
                    "mesh": "/Root/Street/WetPebbles",
                    "pass": "material: Pebble",
                    "node": "scene_render",
                    "node_id": NODE_ID,
                    "counted_in_passes": 180,
                    "instances": 5_000,
                    "triangles": 10_008_000_000_u64,
                    "triangles_after_clipping": 3_911_220,
                    "pixel_shader_runs": 0,
                }],
                "more": true,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const TOTAL_RECORDED_SHADER_NUMBERS: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "pass": "material: Road", "at_most": 1 }),
        answer: Some(|| {
            json!({
                "numbers": [{
                    "number": "rect and disk lights to choose from",
                    "pass": "material: Road",
                    "node": "scene_render",
                    "node_id": NODE_ID,
                    "counted_in_passes": 180,
                    "told": 211_680_000,
                    "average_in_thousandths": 57_000,
                    "most": 57,
                }],
                "more": true,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const LIST_LATE_PICTURES: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "at_most": 1 }),
        answer: Some(|| {
            json!({
                "row": 4,
                "node": "scene_render",
                "picture_count": 180,
                "median_gap_ns": 16_667_020,
                "late_after_ns": 25_000_530,
                "late_picture_count": 3,
                "late_pictures": [
                    {
                        "finished_after_ns": 2_450_118_300_u64,
                        "gap_ns": 66_702_110,
                        "tick": 8_412,
                        "tick_counts": "beat",
                        "beat_epoch": 1,
                        "its_tick_began_after_ns": 2_391_004_120_u64,
                        "nodes_ran_for_ns": 58_120_400,
                        "processor_time_of_the_runs_that_ended_ns": 13_020_450,
                        "graphics_card_ran_passes_for_ns": 9_870_200,
                        "waited_on_the_graphics_card_for_ns": 1_204_000,
                        "shaders_compiled_for_ns": 41_300_870,
                        "ran_the_longest": [
                            {
                                "name": "scene_render",
                                "kind": "node",
                                "row": 4,
                                "node": "scene_render",
                                "block_count": 4,
                                "lasted_ns_in_all": 55_480_113,
                            },
                            {
                                "name": "material: Road",
                                "kind": "shader_compiles",
                                "row": 9,
                                "node": "scene_render",
                                "block_count": 1,
                                "lasted_ns_in_all": 41_300_870,
                            },
                            {
                                "name": "material: Road",
                                "kind": "graphics_passes",
                                "row": 6,
                                "node": "scene_render",
                                "block_count": 1,
                                "lasted_ns_in_all": 9_870_200,
                            },
                            {
                                "name": "wait",
                                "kind": "waits",
                                "row": 8,
                                "node": "scene_render",
                                "block_count": 1,
                                "lasted_ns_in_all": 1_204_000,
                            },
                        ],
                    },
                ],
            })
        }),
        refusal: None,
    };

/// The id of a recording [`RECORDING`] is compared with.
const RECORDING_AFTER_A_CHANGE: &str = "night-show-ck3f9b2c3d4e5f6g7h8i9j0k";

pub(in crate::control_operations) const COMPARE_RECORDINGS: ControlOperationExample =
    ControlOperationExample {
        params: || {
            json!({
                "recording_id_a": RECORDING,
                "recording_id_b": RECORDING_AFTER_A_CHANGE,
                "at_most": 2,
            })
        },
        answer: Some(|| {
            let mut after_a_change = the_recording("Draw scale 0.67", false);
            after_a_change["recording_id"] = RECORDING_AFTER_A_CHANGE.into();
            after_a_change["path"] = RECORDING_FILE
                .replace(RECORDING, RECORDING_AFTER_A_CHANGE)
                .into();
            json!({
                "a": the_recording("main", false),
                "b": after_a_change,
                "pictures": {
                    "a": {
                        "node": "scene_render",
                        "row": 2,
                        "picture_count": 151,
                        "per_second": 30.0,
                        "median_gap_ns": 33_335_120,
                        "ninety_ninth_gap_ns": 50_012_004,
                        "longest_gap_ns": 66_700_310,
                    },
                    "b": {
                        "node": "scene_render",
                        "row": 2,
                        "picture_count": 301,
                        "per_second": 60.0,
                        "median_gap_ns": 16_667_020,
                        "ninety_ninth_gap_ns": 17_104_880,
                        "longest_gap_ns": 33_340_016,
                    },
                    "per_second_difference": 30.0,
                    "median_gap_ns_difference": -16_668_100,
                    "ninety_ninth_gap_ns_difference": -32_907_124,
                },
                "times": [
                    {
                        "name": "scene_render",
                        "kind": "node",
                        "node": "scene_render",
                        "a": {
                            "block_count": 151,
                            "lasted_ns_in_all": 604_002_310_u64,
                            "median_lasted_ns": 3_998_310,
                            "ninety_ninth_lasted_ns": 6_120_400,
                            "longest_lasted_ns": 21_480_113,
                        },
                        "b": {
                            "block_count": 301,
                            "lasted_ns_in_all": 1_201_880_002_u64,
                            "median_lasted_ns": 3_991_204,
                            "ninety_ninth_lasted_ns": 5_980_117,
                            "longest_lasted_ns": 9_402_118,
                        },
                        "median_lasted_ns_difference": -7_106,
                        "ninety_ninth_lasted_ns_difference": -140_283,
                    },
                    {
                        "name": "upscale",
                        "kind": "graphics_passes",
                        "node": "scene_render",
                        "b": {
                            "block_count": 301,
                            "lasted_ns_in_all": 270_900_000_u64,
                            "median_lasted_ns": 899_840,
                            "ninety_ninth_lasted_ns": 911_020,
                            "longest_lasted_ns": 940_118,
                        },
                    },
                ],
                "shader_builds": {
                    "a": { "build_count": 3, "under_way_ns": 2_410_300_112_u64 },
                    "b": { "build_count": 0, "under_way_ns": 0 },
                },
                "more_times": true,
                "input_values": {
                    "that_differ": [
                        {
                            "node": "scene_render",
                            "input": "draw_scale",
                            "a": "1.0",
                            "b": "0.67",
                        },
                    ],
                    "nodes_only_in_a": [],
                    "nodes_only_in_b": [],
                    "more": false,
                },
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const FIND_RECORDED_BLOCK: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING, "words": "find people", "number": 2 }),
        answer: Some(|| {
            json!({
                "block_count": 300,
                "block": {
                    "number": 2,
                    "row": 14,
                    "kind": "blocks",
                    "depth": 0,
                    "name": "find people",
                    "node": "camera_people",
                    "began_after_ns": 34_118_204,
                    "lasted_ns": 6_201_339,
                },
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const LIST_RECORDED_LOG_LINES: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING }),
        answer: Some(|| {
            json!({
                "log_lines": [{
                    "written_after_ns": 1_204_331_870,
                    "level": "warn",
                    "words": "the camera sent no frame for 40 ms",
                    "node": "camera",
                    "row": 9,
                }],
                "more": false,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const TOTAL_RECORDED_RUNS_BY_NODE: ControlOperationExample =
    ControlOperationExample {
        params: || json!({ "recording_id": RECORDING }),
        answer: Some(|| {
            json!({
                "nodes": [{
                    "node": "scene_render",
                    "node_id": NODE_ID,
                    "runs": 301,
                    "lasted_ns_in_all": 1_204_331_870,
                    "mean_lasted_ns": 4_001_102,
                    "longest_lasted_ns": 21_480_113,
                    "thread_processor_time_ns_in_all": 402_118_365,
                }],
                "more": false,
            })
        }),
        refusal: None,
    };

pub(in crate::control_operations) const QUERY_RECORDING: ControlOperationExample =
    ControlOperationExample {
        params: || {
            json!({
                "recording_id": RECORDING,
                "sql": "SELECT name, count(*) AS runs_over_16_ms FROM slice WHERE dur > 16000000 AND track_id IN (SELECT id FROM track WHERE parent_id IN (SELECT id FROM track WHERE parent_id IS NULL)) GROUP BY name",
            })
        },
        answer: Some(|| {
            json!({
                "columns": ["name", "runs_over_16_ms"],
                "rows": [["scene_render", 4]],
                "more": false,
            })
        }),
        refusal: None,
    };
