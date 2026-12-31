// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The figures the graphics card gave of itself, each a number on a track of its own.

use super::super::readings_of_the_graphics_card::{ReadingsOfTheGraphicsCard, take_into};
use super::*;

impl FigureOfTheGraphicsCard {
    fn track_name(self) -> &'static str {
        match self {
            Self::Busy => "busy, all programs, %",
            Self::Clock => "clock, MHz",
            Self::Temperature => "temperature, °C",
            Self::Power => "power, W",
            Self::MemoryOfEveryProgram => "memory, all programs, GB",
            Self::MemoryOfTheRuntime => "memory, runtime only, GB",
            Self::MemoryOfPictures => "memory, runtime's pictures, GB",
            Self::MemoryOfMeshes => "memory, runtime's meshes, GB",
            Self::MemoryOfRayTracingStructures => "memory, runtime's ray tracing structures, GB",
            Self::MemoryOfOtherBuffers => "memory, runtime's other buffers, GB",
        }
    }
}

impl PerfettoTraceEncoder {
    /// Append `readings` to `file_bytes`, each figure a number on its track.
    pub(super) fn append_the_cards_figures(
        &mut self,
        readings: &ReadingsOfTheGraphicsCard,
        file_bytes: &mut Vec<u8>,
    ) {
        if self.tracks_of_the_cards_figures_written.is_empty() {
            append_a_track(
                file_bytes,
                TRACK_OF_THE_GRAPHICS_CARD,
                TRACK_NAME_OF_THE_GRAPHICS_CARD,
                Some(TRACK_OF_THE_PROJECT),
            );
        }
        take_into(&mut self.graphics_card, readings);
        let at_ns = readings.at_ns.saturating_sub(self.began_at_monotonic_ns);
        for &(figure, value) in &readings.figures {
            let track = track_written(
                &mut self.tracks_of_the_cards_figures_written,
                FIRST_TRACK_OF_A_FIGURE_OF_THE_GRAPHICS_CARD,
                figure,
                |figure, track| {
                    append_a_track_holding(
                        WhatATrackHolds::Numbers,
                        file_bytes,
                        track,
                        figure.track_name(),
                        Some(TRACK_OF_THE_GRAPHICS_CARD),
                    );
                },
            );
            append_a_number(file_bytes, track, at_ns, value);
        }
    }

    /// What the card said of itself in the recording so far.
    pub(in super::super) fn graphics_card_so_far(&self) -> Option<GraphicsCardDuringARecording> {
        self.graphics_card
    }
}
