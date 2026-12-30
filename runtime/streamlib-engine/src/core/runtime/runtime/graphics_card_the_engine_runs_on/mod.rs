// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;

use crate::core::nvidia_management_library::{NvidiaManagementLibrary, ReadingsOfAnNvidiaCard};
use crate::core::performance_recording::{FigureOfTheGraphicsCard, ReadsTheGraphicsCard};
use crate::vulkan::rhi::HostVulkanDevice;

/// The graphics card the engine runs on, read for a recording: every program's work on it where it
/// is NVIDIA's, and the memory this process holds on any.
pub(super) struct GraphicsCardTheEngineRunsOn {
    device: Arc<HostVulkanDevice>,
    /// Opened at the first reading, on the thread that reads.
    management_library: Option<Option<NvidiaManagementLibrary>>,
}

impl GraphicsCardTheEngineRunsOn {
    pub(super) fn of(device: Arc<HostVulkanDevice>) -> Self {
        Self {
            device,
            management_library: None,
        }
    }
}

impl ReadsTheGraphicsCard for GraphicsCardTheEngineRunsOn {
    fn read(&mut self) -> Vec<(FigureOfTheGraphicsCard, f64)> {
        let readings = self
            .management_library
            .get_or_insert_with(|| {
                NvidiaManagementLibrary::open().unwrap_or_else(|no_answer| {
                    tracing::warn!(
                        %no_answer,
                        "The NVIDIA driver does not say how busy or hot its card is, so \
                         recordings leave that out"
                    );
                    None
                })
            })
            .as_ref()
            .map(|library| library.readings_of_the_card(self.device.physical_device_uuid()))
            .unwrap_or_default();
        figures_of(
            readings,
            self.device
                .bytes_this_process_holds_on_the_card()
                .inspect_err(|failure| tracing::debug!("{failure}"))
                .ok(),
        )
    }
}

fn figures_of(
    readings: ReadingsOfAnNvidiaCard,
    bytes_of_the_runtime: Option<u64>,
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
    ]
    .into_iter()
    .filter_map(|(figure, value)| Some((figure, value?)))
    .collect()
}

#[cfg(test)]
mod tests;
