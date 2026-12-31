// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::cell::OnceCell;
use std::sync::Weak;

use super::EngineResourcesSharedByEveryProject;
use crate::core::nvidia_management_library::{NvidiaManagementLibrary, ReadingsOfAnNvidiaCard};
use crate::core::performance_recording::{FigureOfTheGraphicsCard, ReadsTheGraphicsCard};
use crate::vulkan::rhi::CardMemoryByUse;

/// The graphics card the engine runs on, read for a recording: every program's work on it where it
/// is NVIDIA's, and the memory this process holds on any. It has no figures until a project has
/// started on the card.
pub(super) struct GraphicsCardTheEngineRunsOn {
    engine: Weak<EngineResourcesSharedByEveryProject>,
    /// Opened at the first reading, on the thread that reads; `None` where it does not know the card.
    management_library: OnceCell<Option<NvidiaManagementLibrary>>,
}

impl GraphicsCardTheEngineRunsOn {
    pub(super) fn of(engine: Weak<EngineResourcesSharedByEveryProject>) -> Self {
        Self {
            engine,
            management_library: OnceCell::new(),
        }
    }
}

/// The library, open, where this machine has one that knows the card of `uuid`.
fn library_that_knows_the_card(uuid: [u8; 16]) -> Option<NvidiaManagementLibrary> {
    let library = NvidiaManagementLibrary::open().unwrap_or_else(|no_answer| {
        tracing::warn!(
            %no_answer,
            "The NVIDIA driver does not say how busy or hot its card is, so recordings leave that \
             out"
        );
        None
    })?;
    let it_knows_the_card = library.readings_of_the_card(uuid).is_some();
    if !it_knows_the_card {
        tracing::info!(
            "The NVIDIA driver does not know the graphics card in use, so recordings leave out how \
             busy and hot it is"
        );
    }
    it_knows_the_card.then_some(library)
}

impl ReadsTheGraphicsCard for GraphicsCardTheEngineRunsOn {
    fn read(&mut self) -> Vec<(FigureOfTheGraphicsCard, f64)> {
        let Some(device) = self
            .engine
            .upgrade()
            .and_then(|engine| engine.graphics_device_in_use())
        else {
            return Vec::new();
        };
        let uuid = device.physical_device_uuid();
        let readings = self
            .management_library
            .get_or_init(|| library_that_knows_the_card(uuid))
            .as_ref()
            .and_then(|library| library.readings_of_the_card(uuid))
            .unwrap_or_default();
        figures_of(
            readings,
            device
                .bytes_this_process_holds_on_the_card()
                .inspect_err(|failure| tracing::debug!("{failure}"))
                .ok(),
            device.allocator().card_memory_by_use(),
        )
    }
}

fn figures_of(
    readings: ReadingsOfAnNvidiaCard,
    bytes_of_the_runtime: Option<u64>,
    by_use: CardMemoryByUse,
) -> Vec<(FigureOfTheGraphicsCard, f64)> {
    let gigabytes = |bytes: u64| bytes as f64 / 1e9;
    let ReadingsOfAnNvidiaCard {
        busy_percent,
        clock_mhz,
        temperature_celsius,
        power_milliwatts,
        memory_used_bytes,
    } = readings;
    [
        (FigureOfTheGraphicsCard::Busy, busy_percent.map(f64::from)),
        (FigureOfTheGraphicsCard::Clock, clock_mhz.map(f64::from)),
        (
            FigureOfTheGraphicsCard::Temperature,
            temperature_celsius.map(f64::from),
        ),
        (
            FigureOfTheGraphicsCard::Power,
            power_milliwatts.map(|milliwatts| f64::from(milliwatts) / 1e3),
        ),
        (
            FigureOfTheGraphicsCard::MemoryOfEveryProgram,
            memory_used_bytes.map(gigabytes),
        ),
        (
            FigureOfTheGraphicsCard::MemoryOfTheRuntime,
            bytes_of_the_runtime.map(gigabytes),
        ),
        (
            FigureOfTheGraphicsCard::MemoryOfPictures,
            Some(gigabytes(by_use.pictures)),
        ),
        (
            FigureOfTheGraphicsCard::MemoryOfMeshes,
            Some(gigabytes(by_use.meshes)),
        ),
        (
            FigureOfTheGraphicsCard::MemoryOfRayTracingStructures,
            Some(gigabytes(by_use.ray_tracing_structures)),
        ),
        (
            FigureOfTheGraphicsCard::MemoryOfOtherBuffers,
            Some(gigabytes(by_use.other_buffers)),
        ),
    ]
    .into_iter()
    .filter_map(|(figure, value)| Some((figure, value?)))
    .collect()
}

#[cfg(test)]
mod tests;
