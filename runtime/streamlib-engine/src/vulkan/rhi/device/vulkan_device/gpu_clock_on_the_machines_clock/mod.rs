// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! When, on the machine's monotonic clock, the GPU's own clock read what a timestamp holds.
//!
//! The two are read together at most ten times a second, as timestamps are asked about, and a
//! timestamp is placed from the latest reading by the length the device gives a tick. The machine's clock
//! is read around the GPU's rather than asked of the driver beside it: which of the machine's
//! clocks a driver offers differs by platform, and none on a Mac is the one the engine times by.

use std::ffi::{CStr, c_char};
use std::time::Duration;

use parking_lot::Mutex;
use vulkanalia::prelude::v1_4::*;
use vulkanalia::vk;
use vulkanalia::vk::{
    ExtCalibratedTimestampsExtensionDeviceCommands,
    ExtCalibratedTimestampsExtensionInstanceCommands,
    KhrCalibratedTimestampsExtensionDeviceCommands,
    KhrCalibratedTimestampsExtensionInstanceCommands,
};

use super::HostVulkanDevice;
use crate::core::media_clock::MediaClock;

/// How long one reading of the two clocks places timestamps for.
const LONGEST_A_READING_IS_USED_FOR: Duration = Duration::from_millis(100);

/// How far the two clocks may drift apart, in millionths of the time that passes: as fast as Linux
/// lets the machine's be steered, which is past what either's crystal is off by.
const MOST_DRIFT_PARTS_PER_MILLION: u64 = 500;

/// How often the two are read for one reading, the closest pair kept: a thread put aside between
/// two of its reads tells them further apart than they were.
const TRIES_FOR_ONE_READING: usize = 4;

/// The extension the device reads its GPU's clock through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExtensionReadingTheGpuClock {
    Khr,
    Ext,
}

impl ExtensionReadingTheGpuClock {
    /// Push the extension onto `device_extensions` where `available_device_ext_names` offers one
    /// and `physical_device` reads its GPU's clock through it.
    pub(super) fn enable_where_the_device_reads_its_gpus_clock(
        instance: &vulkanalia::Instance,
        physical_device: vk::PhysicalDevice,
        available_device_ext_names: &[&CStr],
        device_extensions: &mut Vec<*const c_char>,
    ) -> Option<Self> {
        let offered = [
            (c"VK_KHR_calibrated_timestamps", Self::Khr),
            (c"VK_EXT_calibrated_timestamps", Self::Ext),
        ]
        .into_iter()
        .find(|(name, _)| available_device_ext_names.contains(name));
        let read_through = offered.and_then(|(name, extension)| {
            // SAFETY: the extension the command belongs to is offered by the device.
            let clocks_it_reads =
                unsafe {
                    match extension {
                        Self::Khr => instance
                            .get_physical_device_calibrateable_time_domains_khr(physical_device),
                        Self::Ext => instance
                            .get_physical_device_calibrateable_time_domains_ext(physical_device),
                    }
                };
            clocks_it_reads
                .is_ok_and(|clocks| clocks.contains(&vk::TimeDomainKHR::DEVICE))
                .then(|| {
                    device_extensions.push(name.as_ptr());
                    extension
                })
        });
        tracing::info!(
            ?read_through,
            "whether a recording can place GPU work on the machine's clock"
        );
        read_through
    }
}

/// The GPU's clock and the machine's, read at one moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BothClocksRead {
    gpu_ticks: u64,
    machine_ns: u64,
    /// How far apart the two may have been read.
    off_by_at_most_ns: u64,
}

/// The latest reading of the GPU's clock beside the machine's.
#[derive(Debug, Default)]
pub(super) struct LatestReadingOfBothClocks(Mutex<Option<BothClocksRead>>);

/// Moments of GPU work on the machine's monotonic clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GpuMomentsOnTheMachinesClock {
    pub(crate) at_ns: Vec<u64>,
    pub(crate) off_by_at_most_ns: u64,
}

/// What the ticks of a queue's timestamps are worth, and how many of their bits count.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct TicksOfAQueuesTimestamps {
    pub(crate) nanoseconds_per_tick: f64,
    /// The bits of a timestamp the queue writes; the rest are undefined.
    pub(crate) valid_bits_mask: u64,
}

impl TicksOfAQueuesTimestamps {
    /// The nanoseconds from `from` to `to`, less than nothing for a `to` before it, the nearer way
    /// around where the ticks wrapped between them.
    fn signed_nanoseconds_between(self, from: u64, to: u64) -> i64 {
        let forwards = to.wrapping_sub(from) & self.valid_bits_mask;
        let backwards = from.wrapping_sub(to) & self.valid_bits_mask;
        if forwards <= backwards {
            (forwards as f64 * self.nanoseconds_per_tick) as i64
        } else {
            -((backwards as f64 * self.nanoseconds_per_tick) as i64)
        }
    }

    /// Whether a timestamp written at most `ago` is nearer to now one way around than the other,
    /// so that there is no doubt which it is.
    fn place_a_timestamp_written_within(self, ago: Duration) -> bool {
        let half_way_around_ns = (self.valid_bits_mask / 2) as f64 * self.nanoseconds_per_tick;
        ((ago + LONGEST_A_READING_IS_USED_FOR).as_nanos() as f64) < half_way_around_ns
    }
}

impl BothClocksRead {
    fn machine_ns_at(&self, gpu_ticks: u64, ticks: TicksOfAQueuesTimestamps) -> u64 {
        self.machine_ns
            .saturating_add_signed(ticks.signed_nanoseconds_between(self.gpu_ticks, gpu_ticks))
    }

    /// How far off a moment placed at `at_ns` from this reading may be.
    fn off_by_at_most_ns_at(&self, at_ns: u64) -> u64 {
        let drifted_ns =
            (at_ns.abs_diff(self.machine_ns) / 1_000_000 + 1) * MOST_DRIFT_PARTS_PER_MILLION;
        self.off_by_at_most_ns.saturating_add(drifted_ns)
    }
}

impl HostVulkanDevice {
    /// Whether the device reads its GPU's clock.
    pub(crate) fn reads_its_gpus_clock(&self) -> bool {
        self.extension_reading_the_gpu_clock.is_some()
    }

    /// What the timestamps of a queue of the family are worth; `None` where it writes none.
    pub(crate) fn ticks_of_a_queue_family(
        &self,
        queue_family_index: u32,
    ) -> Option<TicksOfAQueuesTimestamps> {
        let instance = self.instance();
        // SAFETY: the physical device is one of the instance's.
        let (properties, queue_families) = unsafe {
            (
                instance.get_physical_device_properties(self.physical_device),
                instance.get_physical_device_queue_family_properties(self.physical_device),
            )
        };
        let nanoseconds_per_tick = f64::from(properties.limits.timestamp_period);
        let valid_bits = queue_families
            .get(queue_family_index as usize)
            .map_or(0, |family| family.timestamp_valid_bits);
        (valid_bits > 0 && nanoseconds_per_tick > 0.0).then(|| TicksOfAQueuesTimestamps {
            nanoseconds_per_tick,
            valid_bits_mask: u64::MAX >> (64 - valid_bits.min(64)),
        })
    }

    /// The first `count` timestamps of `query_pool`, `ticks` of the queue that wrote them; `None`
    /// until every one is written.
    pub(crate) fn timestamps_written_in(
        &self,
        query_pool: vk::QueryPool,
        count: u32,
        ticks: TicksOfAQueuesTimestamps,
    ) -> Option<Vec<u64>> {
        let mut written = self.u64s_written_in(query_pool, count, 1)?;
        for timestamp in &mut written {
            *timestamp &= ticks.valid_bits_mask;
        }
        Some(written)
    }

    /// What the first `count` queries of `query_pool` hold, `u64s_of_each` of them; `None` until
    /// every one is written.
    pub(crate) fn u64s_written_in(
        &self,
        query_pool: vk::QueryPool,
        count: u32,
        u64s_of_each: usize,
    ) -> Option<Vec<u64>> {
        // Read as u64s, so the results land 8-byte aligned as `_64` requires.
        let mut written = vec![0u64; count as usize * u64s_of_each];
        // SAFETY: `written` holds as many u64s as are read.
        let outcome = unsafe {
            self.device.get_query_pool_results(
                query_pool,
                0,
                count,
                std::slice::from_raw_parts_mut(
                    written.as_mut_ptr().cast::<u8>(),
                    std::mem::size_of_val(written.as_slice()),
                ),
                (u64s_of_each * std::mem::size_of::<u64>()) as vk::DeviceSize,
                vk::QueryResultFlags::_64,
            )
        }
        .ok()?;
        (outcome != vk::SuccessCode::NOT_READY).then_some(written)
    }

    /// When the GPU wrote each of `timestamps`, `ticks` of one of the device's queues, on the
    /// machine's monotonic clock, all of them `written_within` that long. `None` on a device that
    /// does not read its GPU's clock, and where the ticks may have wrapped past telling since.
    pub(crate) fn gpu_timestamps_on_the_machines_clock(
        &self,
        timestamps: &[u64],
        ticks: TicksOfAQueuesTimestamps,
        written_within: Duration,
    ) -> Option<GpuMomentsOnTheMachinesClock> {
        let extension = self.extension_reading_the_gpu_clock?;
        if !ticks.place_a_timestamp_written_within(written_within) {
            return None;
        }
        let mut latest = self.latest_reading_of_both_clocks.0.lock();
        let now_ns = MediaClock::now().as_nanos() as u64;
        let read = match *latest {
            Some(read)
                if now_ns.saturating_sub(read.machine_ns)
                    < LONGEST_A_READING_IS_USED_FOR.as_nanos() as u64 =>
            {
                read
            }
            _ => *latest.insert(self.read_both_clocks(extension)?),
        };
        drop(latest);
        let at_ns: Vec<u64> = timestamps
            .iter()
            .map(|timestamp| read.machine_ns_at(*timestamp, ticks))
            .collect();
        let off_by_at_most_ns = at_ns
            .iter()
            .map(|at_ns| read.off_by_at_most_ns_at(*at_ns))
            .max()?;
        Some(GpuMomentsOnTheMachinesClock {
            at_ns,
            off_by_at_most_ns,
        })
    }

    fn read_both_clocks(&self, extension: ExtensionReadingTheGpuClock) -> Option<BothClocksRead> {
        let the_gpus_clock = [vk::CalibratedTimestampInfoKHR::builder()
            .time_domain(vk::TimeDomainKHR::DEVICE)
            .build()];
        (0..TRIES_FOR_ONE_READING)
            .filter_map(|_| {
                let before_ns = MediaClock::now().as_nanos() as u64;
                // SAFETY: the device was made with the extension the command belongs to, which
                // offers the clock asked for.
                let read = unsafe {
                    match extension {
                        ExtensionReadingTheGpuClock::Khr => {
                            self.device.get_calibrated_timestamps_khr(&the_gpus_clock)
                        }
                        ExtensionReadingTheGpuClock::Ext => {
                            self.device.get_calibrated_timestamps_ext(&the_gpus_clock)
                        }
                    }
                };
                let after_ns = MediaClock::now().as_nanos() as u64;
                let (gpu_ticks, deviation_ns) = read.ok()?;
                let half_ns = after_ns.saturating_sub(before_ns).div_ceil(2);
                Some(BothClocksRead {
                    gpu_ticks: *gpu_ticks.first()?,
                    machine_ns: before_ns + half_ns,
                    off_by_at_most_ns: half_ns.saturating_add(deviation_ns),
                })
            })
            .min_by_key(|read| read.off_by_at_most_ns)
    }
}

#[cfg(test)]
mod tests;
