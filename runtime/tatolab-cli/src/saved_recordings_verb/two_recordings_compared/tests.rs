// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::{
    GraphicsCardDuringARecording, GraphicsDeviceOfARecording, InputValueThatDiffers,
};

use super::*;
use crate::saved_recordings_verb::tests::a_recording;

fn times(median_lasted_ns: u64) -> TimesOfRecordedBlocks {
    TimesOfRecordedBlocks {
        block_count: 150,
        lasted_ns_in_all: 600_000_000,
        median_lasted_ns,
        ninety_ninth_lasted_ns: 6_000_000,
        longest_lasted_ns: 9_000_000,
        median_graphics_work: None,
        graphics_work_in_all: None,
        median_pixel_shader_runs_for_each_million_pixels: None,
    }
}

fn pictures(per_second: f64, median_gap_ns: u64) -> PicturesOfANodeTogether {
    PicturesOfANodeTogether {
        node: "render".to_owned(),
        row: 2,
        picture_count: 150,
        per_second,
        median_gap_ns,
        ninety_ninth_gap_ns: 40_000_000,
        longest_gap_ns: 50_000_000,
    }
}

fn a_comparison() -> CompareRecordingsToolResult {
    let mut b = a_recording("show-2");
    b.name = "After".to_owned();
    b.graphics_device = Some(GraphicsDeviceOfARecording {
        name: "A Card".to_owned(),
        driver: "its driver 2".to_owned(),
    });
    if let Some(ended) = &mut b.ended {
        ended.graphics_card = Some(GraphicsCardDuringARecording {
            clock_mhz: Some(LowestAndHighestReading {
                lowest: 1_695,
                highest: 1_905,
            }),
            temperature_celsius: None,
        });
    }
    CompareRecordingsToolResult {
        a: a_recording("show-1"),
        b,
        pictures: ComparedPictures {
            a: Some(pictures(30.0, 33_000_000)),
            b: Some(pictures(59.94, 16_500_000)),
            per_second_difference: Some(29.94),
            median_gap_ns_difference: Some(-16_500_000),
            ninety_ninth_gap_ns_difference: Some(0),
        },
        times: vec![
            ComparedTimesOfRecordedBlocks {
                name: "render".to_owned(),
                kind: KindOfARecordedRow::Node,
                node: Some("render".to_owned()),
                inside_of: None,
                a: Some(times(4_000_000)),
                b: Some(times(3_500_000)),
                median_lasted_ns_difference: Some(-500_000),
                ninety_ninth_lasted_ns_difference: Some(0),
                taken_together: vec![],
                drawn_only_in_a: vec![],
                drawn_only_in_b: vec![],
            },
            ComparedTimesOfRecordedBlocks {
                name: "sort\u{1b}[2J".to_owned(),
                kind: KindOfARecordedRow::Blocks,
                node: Some("render".to_owned()),
                inside_of: Some(0),
                a: None,
                b: Some(times(1_000_000)),
                median_lasted_ns_difference: None,
                ninety_ninth_lasted_ns_difference: None,
                taken_together: vec![],
                drawn_only_in_a: vec![],
                drawn_only_in_b: vec![],
            },
        ],
        more_times: false,
        shader_builds: Some(ComparedShaderBuilds {
            a: ShaderBuildsOfARecording {
                build_count: 3,
                under_way_ns: 2_629_000_000,
            },
            b: ShaderBuildsOfARecording {
                build_count: 0,
                under_way_ns: 0,
            },
        }),
        input_values: Some(ComparedInputValues {
            that_differ: vec![InputValueThatDiffers {
                node: "render".to_owned(),
                input: "draw_scale".to_owned(),
                a: Some("1.0".to_owned()),
                b: Some("0.67".to_owned()),
            }],
            nodes_only_in_a: vec![],
            nodes_only_in_b: vec!["titles".to_owned(), "logo".to_owned()],
            more: false,
        }),
        packages_that_differ: Some(vec![
            PackageThatDiffers {
                name: "acme-blur".to_owned(),
                a: None,
                b: Some(a_package("2.0.0")),
            },
            PackageThatDiffers {
                name: "tatolab-scene".to_owned(),
                a: Some(a_package("0.68.1")),
                b: Some(PackageOfARecording {
                    commit: Some("0123456789abcdef0123".to_owned()),
                    changed_since_its_commit: true,
                    folder: Some("/src/tatolab-scene".into()),
                    ..a_package("0.68.1")
                }),
            },
        ]),
    }
}

fn a_package(version: &str) -> PackageOfARecording {
    PackageOfARecording {
        name: "tatolab-scene".to_owned(),
        version: version.to_owned(),
        commit: None,
        changed_since_its_commit: false,
        folder: None,
    }
}

#[test]
fn a_comparison_states_each_side_and_the_difference_between_them() {
    assert_eq!(
        format!("\n{}", rendered_comparison(&a_comparison())),
        "
                   A               B                 DIFFERENCE
Recording          Before the fix  After
Pictures of        render          render
Pictures a second  30.00           59.94             +29.94
Median gap         33.000 ms       16.500 ms         -16.500 ms
99th gap           40.000 ms       40.000 ms         +0.000 ms
Runtime            1.2.3           1.2.3
Graphics card                      A Card
Driver                             its driver 2
Clock                              1695 to 1905 MHz
Temperature

Shaders: 3 shaders were built during A, for 2629.000 ms; no shader was built during B. Building slows every node, so the times below may differ for that alone.

NAME       KIND  NODE    MEDIAN A  MEDIAN B  DIFFERENCE  99TH A    99TH B    DIFFERENCE  COUNT A  COUNT B
render     node  render  4.000 ms  3.500 ms  -0.500 ms   6.000 ms  6.000 ms  +0.000 ms   150      150
  sort[2J  step  render            1.000 ms                        6.000 ms                       150

NODE    INPUT       A    B
render  draw_scale  1.0  0.67
Only in B: titles, logo

PACKAGE        A       B
acme-blur              2.0.0
tatolab-scene  0.68.1  0.68.1 at 0123456789ab with changes in /src/tatolab-scene
"
    );
}

#[test]
fn input_values_that_did_not_differ_or_were_not_kept_are_said_to() {
    let mut compared = a_comparison();
    compared.input_values = Some(ComparedInputValues {
        that_differ: vec![],
        nodes_only_in_a: vec![],
        nodes_only_in_b: vec![],
        more: false,
    });
    compared.packages_that_differ = Some(vec![]);
    let printed = rendered_comparison(&compared);
    assert!(
        printed.ends_with(
            "\nNo input's value differed as they began.\n\nBoth ran the same packages.\n"
        ),
        "{printed}"
    );
    if let Some(input_values) = &mut compared.input_values {
        input_values.nodes_only_in_a = vec!["titles".to_owned()];
        input_values.more = true;
    }
    let printed = rendered_comparison(&compared);
    assert!(
        printed.contains("\nOnly in A: titles\nThere are more."),
        "{printed}"
    );
    compared.input_values = None;
    compared.packages_that_differ = None;
    let printed = rendered_comparison(&compared);
    assert!(printed.contains("kept no input values"), "{printed}");
    assert!(
        printed.contains("What packages one of the two ran is not known."),
        "{printed}"
    );
}
