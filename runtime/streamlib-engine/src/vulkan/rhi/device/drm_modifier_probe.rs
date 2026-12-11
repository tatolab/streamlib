// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! EGL probe for DRM format modifiers (render-target-capable and
//! sampler-only).
//!
//! Queries `eglQueryDmaBufModifiersEXT` on the EGL device whose DRM render
//! node is the Vulkan device's, and partitions
//! the returned modifiers by the `external_only` flag — `external_only=FALSE`
//! lands in the render-target list (safe to bind as `GL_TEXTURE_2D` and use
//! as an FBO color attachment), `external_only=TRUE` lands in the
//! sampler-only list (must be bound as `GL_TEXTURE_EXTERNAL_OES` and consumed
//! through `samplerExternalOES`).
//!
//! On NVIDIA, linear DMA-BUFs
//! are sampler-only on NVIDIA Linux; tiled modifiers from this probe are
//! render-target-capable.
//!
//! `libEGL.so.1` is loaded dynamically. When EGL is unavailable (headless CI,
//! systems without `libEGL`, or display servers that decline to initialize),
//! the probe returns an error and the caller is responsible for picking
//! a fallback path (typically: refuse to allocate a render-target image and
//! surface a `GpuError`).
//!
//! `EGL_DEFAULT_DISPLAY` is only the fallback, for a device with no render node
//! or an EGL without `EGL_EXT_device_enumeration` / `EGL_EXT_platform_device`:
//! in a desktop session GLVND can resolve it to another vendor's EGL than the
//! one driving the device, whose modifiers the device cannot allocate (Mesa's
//! software EGL beside NVIDIA's driver reports LINEAR alone, as render-target).
//!
//! The probe runs once per process per render node and every caller shares its
//! answer. It never terminates a display, and it keeps libEGL loaded.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::os::unix::fs::MetadataExt;
use std::sync::{Arc, Mutex, OnceLock};

use libloading::Library;
use thiserror::Error;

/// DRM FOURCC codes for the surface formats the runtime cares about.
///
/// `fourcc::DRM_FORMAT_*` values from `<drm/drm_fourcc.h>` — packed little-
/// endian ASCII so e.g. `'A'|'R'<<8|'2'<<16|'4'<<24` = `AR24` = `ARGB8888`.
/// We list the constants here rather than depending on a `drm-fourcc` crate
/// because the set is small and stable.
pub mod fourcc {
    /// `'A'|'R'<<8|'2'<<16|'4'<<24` — `XRGB8888` packed.
    pub const DRM_FORMAT_ARGB8888: u32 = 0x3432_5241;
    /// `'A'|'B'<<8|'2'<<16|'4'<<24` — `ABGR8888` packed.
    pub const DRM_FORMAT_ABGR8888: u32 = 0x3432_4241;
    /// `'N'|'V'<<8|'1'<<16|'2'<<24` — NV12 (Y plane + interleaved UV).
    pub const DRM_FORMAT_NV12: u32 = 0x3231_564E;
    /// `'A'|'B'<<8|'4'<<16|'H'<<24` — `ABGR16161616F`, four half floats
    /// red first, the layout of `VK_FORMAT_R16G16B16A16_SFLOAT` and of
    /// Chromium's `rgbaf16` shared texture.
    pub const DRM_FORMAT_ABGR16161616F: u32 = 0x4834_4241;

    /// The DRM FOURCC an engine [`TextureFormat`] maps to, or `None` for
    /// formats no DMA-BUF image carries here (the one- and two-channel
    /// formats and `rgba32_float` cross processes as OPAQUE_FD, and a depth
    /// texture never crosses). `rgba16_float` maps so a display can import
    /// a float picture; between nodes it still crosses as OPAQUE_FD.
    ///
    /// [`TextureFormat`]: crate::core::rhi::TextureFormat
    pub fn drm_fourcc_for_texture_format(format: crate::core::rhi::TextureFormat) -> Option<u32> {
        use crate::core::rhi::TextureFormat;
        match format {
            TextureFormat::Bgra8Unorm | TextureFormat::Bgra8UnormSrgb => Some(DRM_FORMAT_ARGB8888),
            TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb => Some(DRM_FORMAT_ABGR8888),
            TextureFormat::Nv12 => Some(DRM_FORMAT_NV12),
            TextureFormat::Rgba16Float => Some(DRM_FORMAT_ABGR16161616F),
            TextureFormat::Rgba32Float
            | TextureFormat::R8Unorm
            | TextureFormat::R16Float
            | TextureFormat::R32Float
            | TextureFormat::Rg16Float
            | TextureFormat::Depth32Float => None,
        }
    }
}

/// `DRM_FORMAT_MOD_LINEAR` — sampler-only on NVIDIA Linux; included as the
/// universally-supported but non-render-target fallback.
pub const DRM_FORMAT_MOD_LINEAR: u64 = 0;

/// Reasons the EGL probe couldn't enumerate render-target modifiers.
///
/// All variants are fall-back-to-linear conditions, not hard failures —
/// the runtime keeps booting even when EGL is missing.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProbeError {
    #[error("libEGL.so.1 not loadable: {0}")]
    LibraryNotFound(String),
    #[error("required EGL symbol '{0}' missing")]
    SymbolMissing(&'static str),
    #[error("eglGetDisplay returned EGL_NO_DISPLAY")]
    NoDisplay,
    #[error("eglInitialize failed (EGL error 0x{0:04x})")]
    InitFailed(u32),
    #[error("EGL_EXT_image_dma_buf_import_modifiers extension not advertised")]
    ExtensionMissing,
    #[error("eglQueryDmaBufModifiersEXT failed for fourcc 0x{0:08x} (EGL error 0x{1:04x})")]
    QueryFailed(u32, u32),
}

/// A DRM render node's device number (`/dev/dri/renderD*`), as
/// `VK_EXT_physical_device_drm` states it for a Vulkan device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DrmRenderNodeNumber {
    pub major: i64,
    pub minor: i64,
}

/// DRM modifiers reported by the EGL probe, partitioned by binding capability.
///
/// `rt_modifiers` holds modifiers EGL flagged `external_only=FALSE` — safe
/// to import as `GL_TEXTURE_2D` and use as an FBO color attachment.
/// `sampler_only_modifiers` holds modifiers EGL flagged `external_only=TRUE`
/// — must be imported as `GL_TEXTURE_EXTERNAL_OES` and consumed through
/// `samplerExternalOES`. The two lists are disjoint and together cover every
/// modifier EGL returned for the format.
///
/// Callers asking for a format that isn't in the table get an empty slice.
/// The convention for the RT list is: empty ⇒ no render-target path is
/// available for this format on this driver, fall back to linear with a
/// `tracing::warn!`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrmModifierTable {
    rt_modifiers: HashMap<u32, Vec<u64>>,
    sampler_only_modifiers: HashMap<u32, Vec<u64>>,
}

impl DrmModifierTable {
    /// Empty table — used when EGL probing failed and the caller falls back
    /// to linear-only allocation.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Render-target-capable modifiers for a DRM FOURCC, in the order EGL
    /// returned them. Vulkan's `VkImageDrmFormatModifierListCreateInfoEXT`
    /// will pick from this list at image-create time.
    pub fn rt_modifiers(&self, fourcc: u32) -> &[u64] {
        self.rt_modifiers
            .get(&fourcc)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether the probe found at least one RT-capable modifier for `fourcc`.
    pub fn has_rt_modifier(&self, fourcc: u32) -> bool {
        !self.rt_modifiers(fourcc).is_empty()
    }

    /// Number of probed formats with at least one RT-capable modifier.
    pub fn formats_with_rt_modifier(&self) -> usize {
        self.rt_modifiers.values().filter(|v| !v.is_empty()).count()
    }

    /// Sampler-only modifiers for a DRM FOURCC (EGL `external_only=TRUE`),
    /// in probe order. Imports against these must use
    /// `GL_TEXTURE_EXTERNAL_OES`; binding as `GL_TEXTURE_2D` produces a
    /// `GL_INVALID_OPERATION` (see
    /// NVIDIA EGL's sampler-only linear DMA-BUFs).
    pub fn sampler_only_modifiers(&self, fourcc: u32) -> &[u64] {
        self.sampler_only_modifiers
            .get(&fourcc)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Whether the probe found at least one sampler-only modifier for
    /// `fourcc`.
    pub fn has_sampler_only_modifier(&self, fourcc: u32) -> bool {
        !self.sampler_only_modifiers(fourcc).is_empty()
    }
}

/// EGL constants and types the probe needs.
///
/// We dlopen libEGL and call extension functions via `eglGetProcAddress`, so
/// no `khronos-egl` dep is required and a missing libEGL becomes a graceful
/// `ProbeError::LibraryNotFound` rather than a link-time failure.
#[allow(non_camel_case_types, reason = "the EGL bindings keep the C names")]
mod egl {
    use std::ffi::c_void;

    pub(super) type EGLDisplay = *mut c_void;
    pub(super) type EGLDeviceEXT = *mut c_void;
    pub(super) type EGLenum = u32;
    pub(super) type EGLBoolean = u32;
    pub(super) type EGLint = i32;
    pub(super) type EGLuint64KHR = u64;
    pub(super) type EGLNativeDisplayType = *mut c_void;

    pub(super) const EGL_NO_DISPLAY: EGLDisplay = std::ptr::null_mut();
    pub(super) const EGL_DEFAULT_DISPLAY: EGLNativeDisplayType = std::ptr::null_mut();
    pub(super) const EGL_TRUE: EGLBoolean = 1;
    pub(super) const EGL_FALSE: EGLBoolean = 0;
    pub(super) const EGL_EXTENSIONS: EGLint = 0x3055;
    pub(super) const EGL_PLATFORM_DEVICE_EXT: EGLenum = 0x313F;
    pub(super) const EGL_DRM_RENDER_NODE_FILE_EXT: EGLint = 0x3377;
}

static LIBEGL_KEPT_LOADED_FOR_PROCESS: OnceLock<Result<Library, ProbeError>> = OnceLock::new();

/// Probed EGL function pointers, resolved from the process's one libEGL handle.
struct EglFns {
    egl_get_display: unsafe extern "C" fn(egl::EGLNativeDisplayType) -> egl::EGLDisplay,
    egl_initialize: unsafe extern "C" fn(
        egl::EGLDisplay,
        *mut egl::EGLint,
        *mut egl::EGLint,
    ) -> egl::EGLBoolean,
    egl_query_string: unsafe extern "C" fn(egl::EGLDisplay, egl::EGLint) -> *const c_char,
    egl_get_proc_address: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    egl_get_error: unsafe extern "C" fn() -> egl::EGLint,
    /// Loaded via `eglGetProcAddress`. `None` when the
    /// `EGL_EXT_image_dma_buf_import_modifiers` extension is not advertised.
    egl_query_dma_buf_modifiers: Option<
        unsafe extern "C" fn(
            egl::EGLDisplay,
            egl::EGLint,            // format (DRM FOURCC)
            egl::EGLint,            // max_modifiers (0 to query count)
            *mut egl::EGLuint64KHR, // modifiers out
            *mut egl::EGLBoolean,   // external_only out (per-modifier)
            *mut egl::EGLint,       // num_modifiers out
        ) -> egl::EGLBoolean,
    >,
}

impl EglFns {
    fn load() -> Result<Self, ProbeError> {
        // Kept loaded, as in any app that links libEGL, so the default display
        // the probe leaves initialized never outlives the library behind it.
        let lib = LIBEGL_KEPT_LOADED_FOR_PROCESS
            .get_or_init(|| {
                unsafe { Library::new("libEGL.so.1") }
                    .or_else(|_| unsafe { Library::new("libEGL.so") })
                    .map_err(|e| ProbeError::LibraryNotFound(e.to_string()))
            })
            .as_ref()
            .map_err(Clone::clone)?;

        unsafe fn sym<T: Copy>(lib: &Library, name: &'static [u8]) -> Result<T, ProbeError> {
            let symbol: libloading::Symbol<T> = unsafe { lib.get(name) }.map_err(|_| {
                ProbeError::SymbolMissing(
                    std::str::from_utf8(&name[..name.len().saturating_sub(1)]).unwrap_or("?"),
                )
            })?;
            Ok(*symbol)
        }

        let egl_get_display = unsafe { sym(lib, b"eglGetDisplay\0")? };
        let egl_initialize = unsafe { sym(lib, b"eglInitialize\0")? };
        let egl_query_string = unsafe { sym(lib, b"eglQueryString\0")? };
        let egl_get_proc_address = unsafe { sym(lib, b"eglGetProcAddress\0")? };
        let egl_get_error = unsafe { sym(lib, b"eglGetError\0")? };

        Ok(Self {
            egl_get_display,
            egl_initialize,
            egl_query_string,
            egl_get_proc_address,
            egl_get_error,
            egl_query_dma_buf_modifiers: None,
        })
    }

    /// Resolve `eglQueryDmaBufModifiersEXT` after `eglInitialize`. The
    /// extension function is only valid once a display is initialized.
    fn resolve_modifier_query(&mut self, _display: egl::EGLDisplay) -> Result<(), ProbeError> {
        let raw = unsafe { (self.egl_get_proc_address)(c"eglQueryDmaBufModifiersEXT".as_ptr()) };
        if raw.is_null() {
            return Err(ProbeError::ExtensionMissing);
        }
        // eglGetProcAddress returns a `void(*)()` cast — extension fn is
        // `EGLBoolean(EGLDisplay, EGLint, EGLint, EGLuint64KHR*, EGLBoolean*, EGLint*)`.
        let typed: unsafe extern "C" fn(
            egl::EGLDisplay,
            egl::EGLint,
            egl::EGLint,
            *mut egl::EGLuint64KHR,
            *mut egl::EGLBoolean,
            *mut egl::EGLint,
        ) -> egl::EGLBoolean = unsafe { std::mem::transmute(raw) };
        self.egl_query_dma_buf_modifiers = Some(typed);
        Ok(())
    }
}

type EglQueryDevicesExt =
    unsafe extern "C" fn(egl::EGLint, *mut egl::EGLDeviceEXT, *mut egl::EGLint) -> egl::EGLBoolean;
type EglQueryDeviceStringExt =
    unsafe extern "C" fn(egl::EGLDeviceEXT, egl::EGLint) -> *const c_char;
type EglGetPlatformDisplayExt =
    unsafe extern "C" fn(egl::EGLenum, *mut c_void, *const egl::EGLint) -> egl::EGLDisplay;

/// `EGL_EXT_device_enumeration`'s and `EGL_EXT_platform_device`'s client
/// functions, resolved through `eglGetProcAddress`.
struct EglDeviceFns {
    egl_query_devices: EglQueryDevicesExt,
    egl_query_device_string: EglQueryDeviceStringExt,
    egl_get_platform_display: EglGetPlatformDisplayExt,
}

impl EglDeviceFns {
    /// The device functions, or `None` when this EGL does not advertise the
    /// client extensions that enumerate devices and open a display on one.
    fn resolve(fns: &EglFns) -> Option<Self> {
        let client_extensions_ptr =
            unsafe { (fns.egl_query_string)(egl::EGL_NO_DISPLAY, egl::EGL_EXTENSIONS) };
        if client_extensions_ptr.is_null() {
            return None;
        }
        let client_extensions = unsafe { CStr::from_ptr(client_extensions_ptr) }
            .to_str()
            .unwrap_or("");
        let advertises = |extension: &str| {
            client_extensions
                .split_whitespace()
                .any(|tok| tok == extension)
        };
        if !(advertises("EGL_EXT_device_enumeration") || advertises("EGL_EXT_device_base"))
            || !advertises("EGL_EXT_platform_device")
        {
            return None;
        }
        let proc_address = |name: &CStr| {
            let raw = unsafe { (fns.egl_get_proc_address)(name.as_ptr()) };
            (!raw.is_null()).then_some(raw)
        };
        let query_devices = proc_address(c"eglQueryDevicesEXT")?;
        let query_device_string = proc_address(c"eglQueryDeviceStringEXT")?;
        let get_platform_display = proc_address(c"eglGetPlatformDisplayEXT")?;
        Some(Self {
            egl_query_devices: unsafe {
                std::mem::transmute::<*mut c_void, EglQueryDevicesExt>(query_devices)
            },
            egl_query_device_string: unsafe {
                std::mem::transmute::<*mut c_void, EglQueryDeviceStringExt>(query_device_string)
            },
            egl_get_platform_display: unsafe {
                std::mem::transmute::<*mut c_void, EglGetPlatformDisplayExt>(get_platform_display)
            },
        })
    }

    /// Every EGL device this EGL enumerates.
    fn every_device(&self) -> Vec<egl::EGLDeviceEXT> {
        let mut device_count: egl::EGLint = 0;
        if unsafe { (self.egl_query_devices)(0, std::ptr::null_mut(), &mut device_count) }
            != egl::EGL_TRUE
            || device_count <= 0
        {
            return Vec::new();
        }
        let mut devices = vec![std::ptr::null_mut(); device_count as usize];
        let mut returned_count: egl::EGLint = 0;
        if unsafe {
            (self.egl_query_devices)(device_count, devices.as_mut_ptr(), &mut returned_count)
        } != egl::EGL_TRUE
        {
            return Vec::new();
        }
        devices.truncate(returned_count.max(0) as usize);
        devices
    }

    /// The device number of `device`'s DRM render node, or `None` for a device
    /// with none (a software device) or an EGL that does not name it.
    fn render_node_number_of(&self, device: egl::EGLDeviceEXT) -> Option<DrmRenderNodeNumber> {
        let device_extensions_ptr =
            unsafe { (self.egl_query_device_string)(device, egl::EGL_EXTENSIONS) };
        if device_extensions_ptr.is_null() {
            return None;
        }
        let device_extensions = unsafe { CStr::from_ptr(device_extensions_ptr) }
            .to_str()
            .unwrap_or("");
        if !device_extensions
            .split_whitespace()
            .any(|tok| tok == "EGL_EXT_device_drm_render_node")
        {
            return None;
        }
        let render_node_path_ptr =
            unsafe { (self.egl_query_device_string)(device, egl::EGL_DRM_RENDER_NODE_FILE_EXT) };
        if render_node_path_ptr.is_null() {
            return None;
        }
        let render_node_path = unsafe { CStr::from_ptr(render_node_path_ptr) }
            .to_str()
            .ok()?;
        let device_number = std::fs::metadata(render_node_path).ok()?.rdev();
        Some(DrmRenderNodeNumber {
            major: i64::from(libc::major(device_number)),
            minor: i64::from(libc::minor(device_number)),
        })
    }
}

/// An initialized EGL display and the EGL version it reported.
struct InitializedEglDisplay {
    display: egl::EGLDisplay,
    major: egl::EGLint,
    minor: egl::EGLint,
}

fn initialize_egl_display(
    fns: &EglFns,
    display: egl::EGLDisplay,
) -> Result<InitializedEglDisplay, ProbeError> {
    if display == egl::EGL_NO_DISPLAY {
        return Err(ProbeError::NoDisplay);
    }
    let mut major = 0;
    let mut minor = 0;
    if unsafe { (fns.egl_initialize)(display, &mut major, &mut minor) } != egl::EGL_TRUE {
        let err = unsafe { (fns.egl_get_error)() } as u32;
        return Err(ProbeError::InitFailed(err));
    }
    Ok(InitializedEglDisplay {
        display,
        major,
        minor,
    })
}

/// The first EGL device display on `render_node` that initializes; `None` when
/// this EGL enumerates no devices or none on that node initializes.
fn initialized_egl_device_display_on_the_render_node(
    fns: &EglFns,
    render_node: DrmRenderNodeNumber,
) -> Option<InitializedEglDisplay> {
    let device_fns = EglDeviceFns::resolve(fns)?;
    device_fns
        .every_device()
        .into_iter()
        .filter(|&device| device_fns.render_node_number_of(device) == Some(render_node))
        .find_map(|device| {
            let display = unsafe {
                (device_fns.egl_get_platform_display)(
                    egl::EGL_PLATFORM_DEVICE_EXT,
                    device,
                    std::ptr::null(),
                )
            };
            initialize_egl_display(fns, display).ok()
        })
}

/// FOURCC formats the probe interrogates by default: every FOURCC
/// [`fourcc::drm_fourcc_for_texture_format`] answers.
const DEFAULT_PROBE_FORMATS: &[u32] = &[
    fourcc::DRM_FORMAT_ABGR8888,
    fourcc::DRM_FORMAT_ARGB8888,
    fourcc::DRM_FORMAT_NV12,
    fourcc::DRM_FORMAT_ABGR16161616F,
];

/// Partition the EGL `eglQueryDmaBufModifiersEXT` output into render-target
/// (`external_only=FALSE`) and sampler-only (`external_only=TRUE`) lists.
/// Pure function so the partitioning is unit-testable without driving a
/// live EGL display — locks the contract structurally rather than only
/// empirically against the local driver.
fn partition_modifiers_by_external_only(
    modifiers: &[u64],
    external_only: &[egl::EGLBoolean],
    returned: usize,
) -> (Vec<u64>, Vec<u64>) {
    let mut rt: Vec<u64> = Vec::new();
    let mut sampler_only: Vec<u64> = Vec::new();
    for (m, ext) in modifiers.iter().zip(external_only.iter()).take(returned) {
        if *ext == egl::EGL_FALSE {
            rt.push(*m);
        } else {
            sampler_only.push(*m);
        }
    }
    (rt, sampler_only)
}

type ProbeResultsByRenderNode =
    HashMap<Option<DrmRenderNodeNumber>, Result<Arc<DrmModifierTable>, ProbeError>>;

static PROBE_RESULTS_BY_RENDER_NODE: OnceLock<Mutex<ProbeResultsByRenderNode>> = OnceLock::new();

/// The [`DrmModifierTable`] of the EGL device on `render_node`, or of
/// `EGL_DEFAULT_DISPLAY` when `render_node` is `None` or no EGL device on it
/// initializes; probed on the first call for that node in the process and
/// shared with every later caller.
///
/// On any failure (missing libEGL, no display, extension not advertised),
/// returns the error and the caller decides whether to degrade to
/// [`DrmModifierTable::empty`] or surface the failure.
pub fn drm_modifier_table_of_the_render_node_probed_once_per_process(
    render_node: Option<DrmRenderNodeNumber>,
) -> Result<Arc<DrmModifierTable>, ProbeError> {
    let mut probe_results = PROBE_RESULTS_BY_RENDER_NODE
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    probe_results
        .entry(render_node)
        .or_insert_with(|| probe_with_formats(render_node, DEFAULT_PROBE_FORMATS).map(Arc::new))
        .clone()
}

#[tracing::instrument(level = "info", name = "drm_modifier_probe", skip_all)]
fn probe_with_formats(
    render_node: Option<DrmRenderNodeNumber>,
    formats: &[u32],
) -> Result<DrmModifierTable, ProbeError> {
    let mut fns = EglFns::load()?;

    let device_display = render_node.and_then(|render_node| {
        initialized_egl_device_display_on_the_render_node(&fns, render_node)
    });
    if device_display.is_none() {
        tracing::warn!(
            ?render_node,
            "drm_modifier_probe: no EGL device on the Vulkan device's render node initialized; \
             probing EGL_DEFAULT_DISPLAY, whose vendor may not be the device's"
        );
    }
    // A display is shared process-wide by EGL, so neither kind is ever
    // `eglTerminate`d — see
    // `eglTerminate` on the default display being process-wide.
    let InitializedEglDisplay {
        display,
        major,
        minor,
    } = match device_display {
        Some(device_display) => device_display,
        None => initialize_egl_display(&fns, unsafe {
            (fns.egl_get_display)(egl::EGL_DEFAULT_DISPLAY)
        })?,
    };

    // Verify the extension is advertised on this display before chasing the
    // proc address.
    let exts_ptr = unsafe { (fns.egl_query_string)(display, egl::EGL_EXTENSIONS) };
    if exts_ptr.is_null() {
        return Err(ProbeError::ExtensionMissing);
    }
    let exts = unsafe { CStr::from_ptr(exts_ptr) }.to_str().unwrap_or("");
    if !exts
        .split_whitespace()
        .any(|tok| tok == "EGL_EXT_image_dma_buf_import_modifiers")
    {
        return Err(ProbeError::ExtensionMissing);
    }

    fns.resolve_modifier_query(display)?;

    let query = fns
        .egl_query_dma_buf_modifiers
        .expect("resolve_modifier_query set this");

    let mut table = DrmModifierTable::default();

    for &fourcc in formats {
        // First call with max=0, NULLs out, gets the count.
        let mut count: egl::EGLint = 0;
        let ok = unsafe {
            query(
                display,
                fourcc as egl::EGLint,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut count,
            )
        };
        if ok != egl::EGL_TRUE {
            let err = unsafe { (fns.egl_get_error)() } as u32;
            tracing::warn!(
                "drm_modifier_probe: eglQueryDmaBufModifiersEXT count for fourcc 0x{:08x} failed (EGL 0x{:04x})",
                fourcc,
                err
            );
            continue;
        }
        if count == 0 {
            tracing::debug!(
                "drm_modifier_probe: no modifiers advertised for fourcc 0x{:08x}",
                fourcc
            );
            continue;
        }

        let mut modifiers = vec![0u64; count as usize];
        let mut external_only = vec![egl::EGL_FALSE; count as usize];
        let mut returned: egl::EGLint = 0;
        let ok = unsafe {
            query(
                display,
                fourcc as egl::EGLint,
                count,
                modifiers.as_mut_ptr(),
                external_only.as_mut_ptr(),
                &mut returned,
            )
        };
        if ok != egl::EGL_TRUE {
            let err = unsafe { (fns.egl_get_error)() } as u32;
            return Err(ProbeError::QueryFailed(fourcc, err));
        }

        let (rt, sampler_only) =
            partition_modifiers_by_external_only(&modifiers, &external_only, returned as usize);

        tracing::info!(
            "drm_modifier_probe: fourcc 0x{:08x} → {} modifier(s) total, {} render-target-capable, {} sampler-only",
            fourcc,
            returned,
            rt.len(),
            sampler_only.len(),
        );

        if !rt.is_empty() {
            table.rt_modifiers.insert(fourcc, rt);
        }
        if !sampler_only.is_empty() {
            table.sampler_only_modifiers.insert(fourcc, sampler_only);
        }
    }

    tracing::info!(
        "drm_modifier_probe: EGL {}.{}, {} format(s) with render-target-capable modifiers",
        major,
        minor,
        table.formats_with_rt_modifier(),
    );

    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::test_support::rig_only_capability_skip::{
        RigOnlyCapability, skip_because_this_machine_lacks_naming_the_refusal,
    };

    /// Empty table reports zero RT modifiers for any format and an empty
    /// slice on lookup — the no-EGL fallback shape.
    #[test]
    fn empty_table_reports_no_rt_modifiers() {
        let table = DrmModifierTable::empty();
        assert_eq!(table.formats_with_rt_modifier(), 0);
        assert!(!table.has_rt_modifier(fourcc::DRM_FORMAT_ABGR8888));
        assert!(table.rt_modifiers(fourcc::DRM_FORMAT_ABGR8888).is_empty());
    }

    /// Empty table also reports zero sampler-only modifiers — the
    /// `external_only=TRUE` accessor mirrors the RT side and never panics
    /// on an unprobed FOURCC.
    #[test]
    fn empty_table_reports_no_sampler_only_modifiers() {
        let table = DrmModifierTable::empty();
        assert!(!table.has_sampler_only_modifier(fourcc::DRM_FORMAT_ABGR8888));
        assert!(
            table
                .sampler_only_modifiers(fourcc::DRM_FORMAT_ABGR8888)
                .is_empty()
        );
    }

    /// Synthetic-input partition test: exercises the
    /// `partition_modifiers_by_external_only` helper directly with a fake
    /// EGL output stream so the partitioning's `else` branch is locked
    /// structurally — independent of which driver the test runs on. A
    /// regression that drops `external_only=TRUE` entries instead of
    /// routing them to the sampler-only list would fail this test even on
    /// Mesa / headless CI, where the live-probe paths skip vacuously.
    #[test]
    fn partition_modifiers_routes_external_only_true_to_sampler_only_list() {
        let modifiers: [u64; 4] = [
            DRM_FORMAT_MOD_LINEAR, // sampler-only on NVIDIA
            0x0030_0000_0000_0000, // arbitrary tiled — RT
            0x0030_0000_1234_5678, // arbitrary tiled — RT
            0x0030_0000_dead_beef, // arbitrary — sampler-only
        ];
        let external_only = [egl::EGL_TRUE, egl::EGL_FALSE, egl::EGL_FALSE, egl::EGL_TRUE];
        let (rt, sampler_only) =
            partition_modifiers_by_external_only(&modifiers, &external_only, 4);
        assert_eq!(
            rt,
            vec![0x0030_0000_0000_0000, 0x0030_0000_1234_5678],
            "external_only=FALSE entries must land in the RT list, in order"
        );
        assert_eq!(
            sampler_only,
            vec![DRM_FORMAT_MOD_LINEAR, 0x0030_0000_dead_beef],
            "external_only=TRUE entries must land in the sampler-only list, in order"
        );
    }

    /// `returned` truncates the partition pass — EGL may report fewer
    /// modifiers than the buffer length on a second-pass query, and the
    /// helper must honor that count.
    #[test]
    fn partition_modifiers_honors_returned_count() {
        let modifiers: [u64; 4] = [1, 2, 3, 4];
        let external_only = [
            egl::EGL_FALSE,
            egl::EGL_TRUE,
            egl::EGL_FALSE, // ignored
            egl::EGL_TRUE,  // ignored
        ];
        let (rt, sampler_only) =
            partition_modifiers_by_external_only(&modifiers, &external_only, 2);
        assert_eq!(rt, vec![1]);
        assert_eq!(sampler_only, vec![2]);
    }

    /// Live EGL probe — when the probe runs, the RT and sampler-only lists
    /// are disjoint per FOURCC (every modifier EGL returned lands in
    /// exactly one bucket, never both). This is the invariant the
    /// `register_external_oes_host_surface` linear-modifier conformance
    /// test relies on to pick a sampler-only candidate without colliding
    /// with the RT path.
    #[test]
    fn rt_and_sampler_only_lists_are_disjoint_when_probed() {
        let table = match drm_modifier_table_of_the_render_node_probed_once_per_process(None) {
            Ok(t) => t,
            Err(e) => {
                skip_because_this_machine_lacks_naming_the_refusal(
                    RigOnlyCapability::DmaBufModifiers,
                    format!("the EGL probe refused: {e}"),
                );
                return;
            }
        };
        for &fourcc in DEFAULT_PROBE_FORMATS {
            let rt = table.rt_modifiers(fourcc);
            let sampler_only = table.sampler_only_modifiers(fourcc);
            for m in rt {
                assert!(
                    !sampler_only.contains(m),
                    "modifier 0x{m:016x} appears in both RT and sampler-only lists for fourcc 0x{fourcc:08x}"
                );
            }
        }
    }

    /// Live EGL probe — best-effort, skips when no EGL is available.
    /// On NVIDIA Linux this should report ≥12 RT-capable modifiers for
    /// `DRM_FORMAT_ABGR8888` (the tiled NVIDIA modifiers documented in
    /// NVIDIA EGL's sampler-only linear DMA-BUFs); on Mesa the
    /// count is driver-dependent. We assert only that the probe ran and
    /// either returned a known error or a sane table.
    #[test]
    fn the_default_display_probe_runs_or_skips_cleanly() {
        match drm_modifier_table_of_the_render_node_probed_once_per_process(None) {
            Ok(table) => {
                let n = table.formats_with_rt_modifier();
                println!("EGL probe ok: {} format(s) with RT modifiers", n);
                // Don't assert n>0 — vivid-only / headless CI may legitimately
                // return zero formats. The probe ran without panic; that is
                // the assertion.
            }
            Err(e) => {
                println!("the EGL probe refused cleanly: {e}");
            }
        }
    }

    /// Uncached probes racing on the shared default display never tear it down
    /// under one another: the process survives and every probe agrees.
    #[test]
    fn uncached_probes_from_many_threads_at_once_leave_the_process_standing_and_agree() {
        const PROBING_THREAD_COUNT: usize = 8;
        const PROBES_PER_THREAD: usize = 4;
        let start_together = Arc::new(std::sync::Barrier::new(PROBING_THREAD_COUNT));
        let probing_threads: Vec<_> = (0..PROBING_THREAD_COUNT)
            .map(|_| {
                let start_together = Arc::clone(&start_together);
                std::thread::spawn(move || {
                    start_together.wait();
                    (0..PROBES_PER_THREAD)
                        .map(|_| probe_with_formats(None, DEFAULT_PROBE_FORMATS))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let every_probe_result: Vec<_> = probing_threads
            .into_iter()
            .flat_map(|probing_thread| probing_thread.join().expect("probing thread panicked"))
            .collect();
        let first_probe_result = &every_probe_result[0];
        for probe_result in &every_probe_result {
            assert_eq!(
                probe_result, first_probe_result,
                "concurrent probes of one display disagreed"
            );
        }
    }

    /// A render node no EGL device sits on falls back to the default
    /// display, so its table is the default display's.
    #[test]
    fn a_render_node_no_egl_device_sits_on_probes_the_default_display() {
        let render_node_no_device_sits_on = DrmRenderNodeNumber { major: 0, minor: 0 };
        let fallback_probe_result = drm_modifier_table_of_the_render_node_probed_once_per_process(
            Some(render_node_no_device_sits_on),
        );
        let default_display_probe_result =
            drm_modifier_table_of_the_render_node_probed_once_per_process(None);
        match (fallback_probe_result, default_display_probe_result) {
            (Ok(fallback_table), Ok(default_display_table)) => {
                assert_eq!(*fallback_table, *default_display_table)
            }
            (fallback_probe_result, default_display_probe_result) => {
                assert_eq!(fallback_probe_result, default_display_probe_result)
            }
        }
    }

    /// Every caller asking for one render node shares the one probe's answer.
    #[test]
    fn every_caller_shares_the_one_probe_of_a_render_node() {
        let first_probe_result =
            drm_modifier_table_of_the_render_node_probed_once_per_process(None);
        let second_probe_result =
            drm_modifier_table_of_the_render_node_probed_once_per_process(None);
        match (first_probe_result, second_probe_result) {
            (Ok(first_table), Ok(second_table)) => assert!(
                Arc::ptr_eq(&first_table, &second_table),
                "a second call re-probed EGL instead of sharing the first table"
            ),
            (first_probe_result, second_probe_result) => {
                assert_eq!(first_probe_result, second_probe_result)
            }
        }
    }

    /// FOURCC packing is little-endian ASCII per `<drm/drm_fourcc.h>`.
    /// Locking the constants here prevents the silent drift that would
    /// otherwise corrupt every modifier query for the affected format.
    #[test]
    fn fourcc_constants_are_ascii_packed() {
        assert_eq!(&fourcc::DRM_FORMAT_ARGB8888.to_le_bytes(), b"AR24",);
        assert_eq!(&fourcc::DRM_FORMAT_ABGR8888.to_le_bytes(), b"AB24",);
        assert_eq!(&fourcc::DRM_FORMAT_NV12.to_le_bytes(), b"NV12");
        assert_eq!(&fourcc::DRM_FORMAT_ABGR16161616F.to_le_bytes(), b"AB4H");
    }

    /// Every FOURCC a texture format maps to is one the probe asks EGL
    /// about, so a format with a FOURCC never finds an empty modifier list
    /// only because it was never probed.
    #[test]
    fn every_fourcc_a_texture_format_maps_to_is_probed() {
        for format in crate::core::rhi::TextureFormat::EVERY_FORMAT {
            if let Some(fourcc) = fourcc::drm_fourcc_for_texture_format(format) {
                assert!(
                    DEFAULT_PROBE_FORMATS.contains(&fourcc),
                    "{format:?} maps to fourcc 0x{fourcc:08x}, which the probe never asks about"
                );
            }
        }
    }
}
