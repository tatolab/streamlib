// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What NVIDIA's management library, NVML, which its driver installs, tells of this machine's
//! NVIDIA cards.

use std::ffi::{CString, c_char, c_int, c_uint, c_void};

use libloading::Library;

const NVML_SUCCESS: c_int = 0;
/// What a machine whose NVIDIA GPU was taken out answers, its driver still installed.
const NVML_ERROR_DRIVER_NOT_LOADED: c_int = 9;
/// `NVML_CLOCK_GRAPHICS`.
const CLOCK_OF_THE_GRAPHICS_CORES: c_uint = 0;
/// `NVML_TEMPERATURE_GPU`.
const TEMPERATURE_OF_THE_CARD: c_uint = 0;

/// `nvmlDevice_t`, the library's own handle of a card.
#[repr(transparent)]
#[derive(Clone, Copy)]
struct NvmlDevice(*mut c_void);

impl Default for NvmlDevice {
    fn default() -> Self {
        Self(std::ptr::null_mut())
    }
}

/// `nvmlUtilization_t`.
#[repr(C)]
#[derive(Default)]
struct NvmlUtilization {
    percent_of_the_time_busy: c_uint,
    percent_of_the_time_its_memory_was_read_or_written: c_uint,
}

/// `nvmlMemory_t`.
#[repr(C)]
#[derive(Default)]
struct NvmlMemory {
    total_bytes: u64,
    free_bytes: u64,
    used_bytes: u64,
}

/// The entry points of the library this calls, each with the signature `nvml.h` declares.
struct NvmlEntryPoints {
    init: unsafe extern "C" fn() -> c_int,
    shutdown: unsafe extern "C" fn() -> c_int,
    #[cfg_attr(
        not(any(windows, test)),
        expect(dead_code, reason = "only Windows picks a PyTorch build")
    )]
    device_count: unsafe extern "C" fn(*mut c_uint) -> c_int,
    #[cfg_attr(
        not(any(windows, test)),
        expect(dead_code, reason = "only Windows picks a PyTorch build")
    )]
    device_at: unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> c_int,
    #[cfg_attr(
        not(any(windows, test)),
        expect(dead_code, reason = "only Windows picks a PyTorch build")
    )]
    compute_capability_of: unsafe extern "C" fn(NvmlDevice, *mut c_int, *mut c_int) -> c_int,
    // One a driver lacks leaves out its figure alone.
    device_of_uuid: Option<unsafe extern "C" fn(*const c_char, *mut NvmlDevice) -> c_int>,
    utilization_of: Option<unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> c_int>,
    clock_of: Option<unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> c_int>,
    temperature_of: Option<unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> c_int>,
    power_of: Option<unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> c_int>,
    memory_of: Option<unsafe extern "C" fn(NvmlDevice, *mut NvmlMemory) -> c_int>,
}

impl NvmlEntryPoints {
    fn of(library: &Library) -> Result<Self, String> {
        macro_rules! entry_point {
            ($name:literal) => {
                // SAFETY: the field it is put in has the signature `nvml.h` declares for it, and
                // the library is held for as long as the entry points are.
                *unsafe { library.get($name) }
                    .map_err(|not_there| format!("NVIDIA's management library: {not_there}"))?
            };
        }
        macro_rules! figure_entry_point {
            ($name:literal) => {
                // SAFETY: as above.
                unsafe { library.get($name) }
                    .ok()
                    .map(|entry_point| *entry_point)
            };
        }
        Ok(Self {
            init: entry_point!(b"nvmlInit_v2\0"),
            shutdown: entry_point!(b"nvmlShutdown\0"),
            device_count: entry_point!(b"nvmlDeviceGetCount_v2\0"),
            device_at: entry_point!(b"nvmlDeviceGetHandleByIndex_v2\0"),
            compute_capability_of: entry_point!(b"nvmlDeviceGetCudaComputeCapability\0"),
            device_of_uuid: figure_entry_point!(b"nvmlDeviceGetHandleByUUID\0"),
            utilization_of: figure_entry_point!(b"nvmlDeviceGetUtilizationRates\0"),
            clock_of: figure_entry_point!(b"nvmlDeviceGetClockInfo\0"),
            temperature_of: figure_entry_point!(b"nvmlDeviceGetTemperature\0"),
            power_of: figure_entry_point!(b"nvmlDeviceGetPowerUsage\0"),
            memory_of: figure_entry_point!(b"nvmlDeviceGetMemoryInfo\0"),
        })
    }
}

/// What an NVIDIA card says of itself at one moment, every program's work on it together. A figure
/// the card does not give is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ReadingsOfAnNvidiaCard {
    /// How much of the last while it was busy, which the driver picks the length of: up to a second.
    pub(crate) busy_percent: Option<u32>,
    pub(crate) clock_mhz: Option<u32>,
    pub(crate) temperature_celsius: Option<u32>,
    pub(crate) power_milliwatts: Option<u32>,
    pub(crate) memory_used_bytes: Option<u64>,
}

/// NVIDIA's management library, open.
pub(crate) struct NvidiaManagementLibrary {
    entry_points: NvmlEntryPoints,
    /// Holds the entry points in memory; `None` for a test's.
    _library: Option<Library>,
}

impl NvidiaManagementLibrary {
    /// The library of this machine's NVIDIA driver; `Ok(None)` where it has none, or no NVIDIA card.
    pub(crate) fn open() -> Result<Option<Self>, String> {
        let Some(library) = the_library_the_driver_installs() else {
            return Ok(None);
        };
        Self::ready(NvmlEntryPoints::of(&library)?, Some(library))
    }

    fn ready(
        entry_points: NvmlEntryPoints,
        library: Option<Library>,
    ) -> Result<Option<Self>, String> {
        // SAFETY: called with nothing, as nvml.h declares it.
        match unsafe { (entry_points.init)() } {
            NVML_ERROR_DRIVER_NOT_LOADED => Ok(None),
            answer => refusal_of("nvmlInit", answer).map(|()| {
                Some(Self {
                    entry_points,
                    _library: library,
                })
            }),
        }
    }

    /// The highest CUDA compute capability among this machine's cards, major then minor; `Err`
    /// where the library answers for none of them.
    #[cfg(any(windows, test))]
    pub(crate) fn newest_compute_capability(&self) -> Result<Option<(i32, i32)>, String> {
        let mut count: c_uint = 0;
        // SAFETY: each pointer passed is to a live local, here and below.
        refusal_of("nvmlDeviceGetCount", unsafe {
            (self.entry_points.device_count)(&mut count)
        })?;
        let (answered, refused): (Vec<_>, Vec<_>) = (0..count)
            .map(|index| {
                let mut device = NvmlDevice::default();
                let (mut major, mut minor): (c_int, c_int) = (0, 0);
                // SAFETY: as above.
                refusal_of("nvmlDeviceGetHandleByIndex", unsafe {
                    (self.entry_points.device_at)(index, &mut device)
                })?;
                // SAFETY: as above, and the library just gave the device.
                refusal_of("nvmlDeviceGetCudaComputeCapability", unsafe {
                    (self.entry_points.compute_capability_of)(device, &mut major, &mut minor)
                })?;
                Ok::<_, String>((major, minor))
            })
            .partition(Result::is_ok);
        match answered.into_iter().flatten().max() {
            Some(newest) => Ok(Some(newest)),
            None => refused.into_iter().next().transpose(),
        }
    }

    /// What the card of `uuid`, as Vulkan and CUDA give it too, says of itself now; `None` where the
    /// library knows no such card.
    pub(crate) fn readings_of_the_card(&self, uuid: [u8; 16]) -> Option<ReadingsOfAnNvidiaCard> {
        let name = CString::new(format!("GPU-{}", uuid::Uuid::from_bytes(uuid))).ok()?;
        let entry_points = &self.entry_points;
        // SAFETY: `name` ends in a zero byte and outlives the call, which writes to the live local
        // `answered` hands it, here and below.
        let device = unsafe {
            answered(entry_points.device_of_uuid, |of_uuid, device| {
                of_uuid(name.as_ptr(), device)
            })
        }?;
        // SAFETY: as above, and the library just gave the device.
        unsafe {
            Some(ReadingsOfAnNvidiaCard {
                busy_percent: answered(entry_points.utilization_of, |of, utilization| {
                    of(device, utilization)
                })
                .map(|utilization: NvmlUtilization| utilization.percent_of_the_time_busy),
                clock_mhz: answered(entry_points.clock_of, |of, mhz| {
                    of(device, CLOCK_OF_THE_GRAPHICS_CORES, mhz)
                }),
                temperature_celsius: answered(entry_points.temperature_of, |of, celsius| {
                    of(device, TEMPERATURE_OF_THE_CARD, celsius)
                }),
                power_milliwatts: answered(entry_points.power_of, |of, milliwatts| {
                    of(device, milliwatts)
                }),
                memory_used_bytes: answered(entry_points.memory_of, |of, memory| {
                    of(device, memory)
                })
                .map(|memory: NvmlMemory| memory.used_bytes),
            })
        }
    }
}

impl Drop for NvidiaManagementLibrary {
    fn drop(&mut self) {
        // SAFETY: `init` answered, and nothing calls the library after this.
        unsafe { (self.entry_points.shutdown)() };
    }
}

/// What `ask` had `entry_point` write, where the driver has it and it succeeded.
fn answered<EntryPoint, Answer: Default>(
    entry_point: Option<EntryPoint>,
    ask: impl FnOnce(EntryPoint, *mut Answer) -> c_int,
) -> Option<Answer> {
    let mut answer = Answer::default();
    (ask(entry_point?, &mut answer) == NVML_SUCCESS).then_some(answer)
}

fn refusal_of(call: &str, answer: c_int) -> Result<(), String> {
    if answer == NVML_SUCCESS {
        Ok(())
    } else {
        Err(format!("{call} answered {answer}"))
    }
}

/// The library as the driver installs it: on Windows in the system folder, the only one it is
/// looked for in.
#[cfg(windows)]
fn the_library_the_driver_installs() -> Option<Library> {
    use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WindowsLibrary};

    // SAFETY: the driver's own library, whose loading runs nothing that touches this process.
    unsafe { WindowsLibrary::load_with_flags("nvml.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }
        .ok()
        .map(Library::from)
}

/// The library as the driver installs it. No driver for macOS has one.
#[cfg(unix)]
fn the_library_the_driver_installs() -> Option<Library> {
    // SAFETY: the driver's own library, whose loading runs nothing that touches this process.
    unsafe { Library::new("libnvidia-ml.so.1") }.ok()
}

#[cfg(test)]
mod tests;
