// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn a_figure_the_card_does_not_give_is_left_out_and_the_rest_are_in_the_units_a_person_reads() {
    let figures = figures_of(
        ReadingsOfAnNvidiaCard {
            busy_percent: Some(97),
            power_milliwatts: Some(312_500),
            memory_used_bytes: Some(6_500_000_000),
            ..ReadingsOfAnNvidiaCard::default()
        },
        Some(1_250_000_000),
        CardMemoryByUse {
            pictures: 700_000_000,
            meshes: 200_000_000,
            ray_tracing_structures: 0,
            other_buffers: 50_000_000,
        },
    );
    assert_eq!(
        figures,
        [
            (FigureOfTheGraphicsCard::Busy, 97.0),
            (FigureOfTheGraphicsCard::Power, 312.5),
            (FigureOfTheGraphicsCard::MemoryOfEveryProgram, 6.5),
            (FigureOfTheGraphicsCard::MemoryOfTheRuntime, 1.25),
            (FigureOfTheGraphicsCard::MemoryOfPictures, 0.7),
            (FigureOfTheGraphicsCard::MemoryOfMeshes, 0.2),
            (FigureOfTheGraphicsCard::MemoryOfRayTracingStructures, 0.0),
            (FigureOfTheGraphicsCard::MemoryOfOtherBuffers, 0.05),
        ]
    );
}
