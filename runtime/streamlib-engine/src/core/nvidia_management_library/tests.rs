// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::ffi::CStr;
use std::ptr::without_provenance_mut;

use super::*;

const NVML_ERROR_NOT_SUPPORTED: c_int = 3;
const NVML_ERROR_NOT_FOUND: c_int = 6;
const UUID_OF_THE_CARD: [u8; 16] = [
    0x1e, 0x62, 0x50, 0xb5, 0x3f, 0x8f, 0x2a, 0xc1, 0x79, 0x44, 0x95, 0x2f, 0x01, 0x5c, 0x61, 0x0d,
];
const THE_CARD: usize = 0x30;

unsafe extern "C" fn answers() -> c_int {
    NVML_SUCCESS
}

unsafe extern "C" fn finds_two_cards(count: *mut c_uint) -> c_int {
    // SAFETY: the caller hands a live local, here and below.
    unsafe { *count = 2 };
    NVML_SUCCESS
}

unsafe extern "C" fn gives_the_card_at(index: c_uint, device: *mut NvmlDevice) -> c_int {
    // SAFETY: as above.
    unsafe { *device = NvmlDevice(without_provenance_mut(THE_CARD + index as usize)) };
    NVML_SUCCESS
}

/// The first card is of compute capability 6.1, and the second does not say.
unsafe extern "C" fn says_the_compute_capability_of_the_first(
    device: NvmlDevice,
    major: *mut c_int,
    minor: *mut c_int,
) -> c_int {
    if device.0.addr() != THE_CARD {
        return NVML_ERROR_NOT_SUPPORTED;
    }
    // SAFETY: as above.
    unsafe {
        *major = 6;
        *minor = 1;
    }
    NVML_SUCCESS
}

unsafe extern "C" fn gives_the_card_of_its_uuid(
    name: *const c_char,
    device: *mut NvmlDevice,
) -> c_int {
    // SAFETY: the caller hands text that ends in a zero byte, and a live local.
    unsafe {
        if CStr::from_ptr(name) != c"GPU-1e6250b5-3f8f-2ac1-7944-952f015c610d" {
            return NVML_ERROR_NOT_FOUND;
        }
        *device = NvmlDevice(without_provenance_mut(THE_CARD));
    }
    NVML_SUCCESS
}

unsafe extern "C" fn is_97_percent_busy(
    device: NvmlDevice,
    utilization: *mut NvmlUtilization,
) -> c_int {
    assert_eq!(device.0.addr(), THE_CARD);
    // SAFETY: as above.
    unsafe {
        *utilization = NvmlUtilization {
            percent_of_the_time_busy: 97,
            percent_of_the_time_its_memory_was_read_or_written: 41,
        }
    };
    NVML_SUCCESS
}

unsafe extern "C" fn runs_at_1905_mhz(_: NvmlDevice, clock: c_uint, mhz: *mut c_uint) -> c_int {
    assert_eq!(clock, CLOCK_OF_THE_GRAPHICS_CORES);
    // SAFETY: as above.
    unsafe { *mhz = 1905 };
    NVML_SUCCESS
}

unsafe extern "C" fn is_at_71_degrees(
    _: NvmlDevice,
    sensor: c_uint,
    celsius: *mut c_uint,
) -> c_int {
    assert_eq!(sensor, TEMPERATURE_OF_THE_CARD);
    // SAFETY: as above.
    unsafe { *celsius = 71 };
    NVML_SUCCESS
}

unsafe extern "C" fn does_not_say_its_power(_: NvmlDevice, milliwatts: *mut c_uint) -> c_int {
    // SAFETY: as above.
    unsafe { *milliwatts = 12 };
    NVML_ERROR_NOT_SUPPORTED
}

unsafe extern "C" fn has_6_gb_in_use(_: NvmlDevice, memory: *mut NvmlMemory) -> c_int {
    // SAFETY: as above.
    unsafe {
        *memory = NvmlMemory {
            total_bytes: 24_000_000_000,
            free_bytes: 18_000_000_000,
            used_bytes: 6_000_000_000,
        }
    };
    NVML_SUCCESS
}

fn entry_points_of_a_machine_with_two_cards() -> NvmlEntryPoints {
    NvmlEntryPoints {
        init: answers,
        shutdown: answers,
        device_count: finds_two_cards,
        device_at: gives_the_card_at,
        compute_capability_of: says_the_compute_capability_of_the_first,
        device_of_uuid: Some(gives_the_card_of_its_uuid),
        utilization_of: Some(is_97_percent_busy),
        clock_of: Some(runs_at_1905_mhz),
        temperature_of: Some(is_at_71_degrees),
        power_of: Some(does_not_say_its_power),
        memory_of: Some(has_6_gb_in_use),
    }
}

fn the_library(entry_points: NvmlEntryPoints) -> NvidiaManagementLibrary {
    NvidiaManagementLibrary::ready(entry_points, None)
        .unwrap()
        .expect("the machine has a card")
}

#[test]
fn a_card_is_found_by_the_uuid_vulkan_gives_and_a_figure_it_does_not_give_is_absent() {
    let library = the_library(entry_points_of_a_machine_with_two_cards());
    assert_eq!(
        library.readings_of_the_card(UUID_OF_THE_CARD),
        Some(ReadingsOfAnNvidiaCard {
            busy_percent: Some(97),
            clock_mhz: Some(1905),
            temperature_celsius: Some(71),
            power_milliwatts: None,
            memory_used_bytes: Some(6_000_000_000),
        })
    );
    assert_eq!(
        library.readings_of_the_card([7; 16]),
        None,
        "a card of another maker is none the library knows"
    );
}

#[test]
fn a_driver_without_one_of_the_figures_leaves_out_that_figure_alone() {
    let library = the_library(NvmlEntryPoints {
        temperature_of: None,
        ..entry_points_of_a_machine_with_two_cards()
    });
    let readings = library.readings_of_the_card(UUID_OF_THE_CARD).unwrap();
    assert_eq!(readings.temperature_celsius, None);
    assert_eq!(readings.clock_mhz, Some(1905));
}

#[test]
fn the_newest_compute_capability_is_of_the_cards_that_say_one() {
    let library = the_library(entry_points_of_a_machine_with_two_cards());
    assert_eq!(library.newest_compute_capability(), Ok(Some((6, 1))));
}

#[test]
fn a_driver_with_no_card_left_is_no_library_and_any_other_refusal_is_told() {
    unsafe extern "C" fn finds_no_driver_loaded() -> c_int {
        NVML_ERROR_DRIVER_NOT_LOADED
    }
    unsafe extern "C" fn is_refused() -> c_int {
        4
    }
    let opened_with = |init| {
        NvidiaManagementLibrary::ready(
            NvmlEntryPoints {
                init,
                ..entry_points_of_a_machine_with_two_cards()
            },
            None,
        )
        .map(|library| library.is_some())
    };
    assert_eq!(opened_with(finds_no_driver_loaded), Ok(false));
    assert_eq!(
        opened_with(is_refused),
        Err("nvmlInit answered 4".to_owned())
    );
}
