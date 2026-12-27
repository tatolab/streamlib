// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The native half of `tatolab-browser`, imported as `tatolab.browser._browser_native`.
//!
//! The engine never calls anything here: the node's body hands this module its
//! module host table, and each build opens the page as a tab in the machine's
//! browser host, whose paints, audio and published objects this module's
//! threads publish through the table with no Python attached.

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
compile_error!("tatolab-browser runs on Linux, macOS and Windows");

pub mod browser_host_tab_client;
#[cfg(test)]
mod browser_host_tab_client_tests;
pub mod browser_page_refused;
pub mod page_audio_blocks;
pub mod page_audio_silence_watch;
#[cfg(test)]
mod page_audio_silence_watch_tests;
pub mod page_data_messages;
pub mod page_input_messages;
pub mod painted_page_image_frame;
#[cfg(unix)]
pub mod painted_textures_adopted_by_the_node;

use std::sync::atomic::Ordering;

use pyo3::create_exception;
use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use tatolab_module_sdk::{ModuleHost, ModuleHostCallTooSlowForAFrame};

use tatolab_browser_tab_protocol::{PageInputTrack, PageInputTrackKind};

use crate::browser_host_tab_client::{
    BrowserPageConfig, BrowserPagePorts, BrowserPageRendering, PageInputPort,
};
use crate::browser_page_refused::BrowserPageRefused;

create_exception!(
    tatolab.browser._browser_native,
    BrowserPageNotOpened,
    PyRuntimeError,
    "A page could not be opened; each reason is its own subclass."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserPageNotRenderable,
    BrowserPageNotOpened,
    "The url, size, frame rate, sample rate or pool depth is one CEF cannot render with."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserPagePortRefused,
    BrowserPageNotOpened,
    "A port the node lent could not be opened."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserHostNotLeased,
    BrowserPageNotOpened,
    "The runtime did not lease the machine's browser host."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserHostUnreachable,
    BrowserPageNotOpened,
    "The browser host did not accept the connection, or did not answer the open."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserPageRefusedByTheBrowserHost,
    BrowserPageNotOpened,
    "The browser host refused to open the page."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserTabProtocolBroken,
    BrowserPageNotOpened,
    "The browser host answered outside the tab protocol, or its frame slots could not be taken."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserPageNodeSetUpNothingToOpenItOn,
    BrowserPageNotOpened,
    "What the node sets up on its own side to open a page on could not be set up."
);
create_exception!(
    tatolab.browser._browser_native,
    BrowserPageThreadNotStarted,
    BrowserPageNotOpened,
    "A thread the page needs could not start."
);

impl From<BrowserPageRefused> for PyErr {
    fn from(refusal: BrowserPageRefused) -> Self {
        let why = refusal.to_string();
        match refusal {
            BrowserPageRefused::NotRenderable(_) => BrowserPageNotRenderable::new_err(why),
            BrowserPageRefused::PortRefused(_) => BrowserPagePortRefused::new_err(why),
            BrowserPageRefused::BrowserHostNotLeased(_) => BrowserHostNotLeased::new_err(why),
            BrowserPageRefused::BrowserHostUnreachable(_) => BrowserHostUnreachable::new_err(why),
            BrowserPageRefused::PageRefusedByTheBrowserHost(_) => {
                BrowserPageRefusedByTheBrowserHost::new_err(why)
            }
            BrowserPageRefused::TabProtocolBroken(_) => BrowserTabProtocolBroken::new_err(why),
            BrowserPageRefused::NodeSetUpNothingToOpenItOn(_) => {
                BrowserPageNodeSetUpNothingToOpenItOn::new_err(why)
            }
            BrowserPageRefused::ThreadNotStarted(_) => BrowserPageThreadNotStarted::new_err(why),
        }
    }
}

/// A web page rendering as a tab in the machine's browser host, publishing its frames on
/// `video`, its audio on `audio` and its published objects on `events`, and
/// handed every `data` message as a DOM event and every wired input as a track.
#[pyclass(name = "BrowserPageRendering")]
struct PythonBrowserPageRendering {
    rendering: BrowserPageRendering,
}

#[pymethods]
impl PythonBrowserPageRendering {
    #[new]
    #[pyo3(signature = (
        module_host_table,
        video_output_port,
        events_output_port,
        audio_output_port,
        data_input_port,
        video_input_ports,
        audio_input_ports,
        url,
        width,
        height,
        frame_rate,
        transparent_background,
        audio_sample_rate,
        output_pool_rotation_depth,
        page_input_element_counts,
    ))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        python: Python<'_>,
        module_host_table: &Bound<'_, PyAny>,
        video_output_port: String,
        events_output_port: String,
        audio_output_port: String,
        data_input_port: String,
        video_input_ports: Vec<(Bound<'_, PyAny>, String)>,
        audio_input_ports: Vec<(Bound<'_, PyAny>, String)>,
        url: String,
        width: u32,
        height: u32,
        frame_rate: u32,
        transparent_background: bool,
        audio_sample_rate: u32,
        output_pool_rotation_depth: u32,
        page_input_element_counts: std::collections::BTreeMap<String, u32>,
    ) -> PyResult<Self> {
        let module_host = ModuleHost::from_python_module_host_table_capsule(module_host_table)?;
        module_host.refuse_while_a_frame_runs(
            ModuleHostCallTooSlowForAFrame::StartsASession,
            "BrowserPageRendering",
        )?;
        let mut page_input_tracks = Vec::new();
        for (kind, ports) in [
            (PageInputTrackKind::Video, video_input_ports),
            (PageInputTrackKind::Audio, audio_input_ports),
        ] {
            for (page_input_table, input_port_name) in ports {
                let page_input_host =
                    ModuleHost::from_python_module_host_table_capsule(&page_input_table)?;
                page_input_tracks.push((page_input_host, input_port_name, kind));
            }
        }
        let rendering = python.detach(|| -> Result<BrowserPageRendering, BrowserPageRefused> {
            let mut page_input_ports = Vec::new();
            for (page_input_host, input_port_name, kind) in page_input_tracks {
                page_input_ports.push(PageInputPort {
                    input_port: page_input_host
                        .open_input_port(&input_port_name)
                        .map_err(|refusal| BrowserPageRefused::PortRefused(refusal.to_string()))?,
                    track: PageInputTrack {
                        input_port_name,
                        kind,
                    },
                });
            }
            let ports = BrowserPagePorts {
                video_output_port: module_host
                    .open_output_port(&video_output_port)
                    .map_err(|refusal| BrowserPageRefused::PortRefused(refusal.to_string()))?,
                events_output_port: module_host
                    .open_output_port(&events_output_port)
                    .map_err(|refusal| BrowserPageRefused::PortRefused(refusal.to_string()))?,
                audio_output_port: module_host
                    .open_output_port(&audio_output_port)
                    .map_err(|refusal| BrowserPageRefused::PortRefused(refusal.to_string()))?,
                data_input_port: module_host
                    .open_input_port(&data_input_port)
                    .map_err(|refusal| BrowserPageRefused::PortRefused(refusal.to_string()))?,
                page_input_ports,
                page_input_element_counts,
                module_host,
            };
            BrowserPageRendering::open(
                BrowserPageConfig {
                    url,
                    width,
                    height,
                    frame_rate,
                    transparent_background,
                    audio_sample_rate,
                    output_pool_rotation_depth,
                },
                ports,
            )
        })?;
        Ok(Self { rendering })
    }

    #[getter]
    fn frames_published(&self) -> u64 {
        self.rendering
            .counters()
            .frames_published
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn frames_published_from_painted_textures(&self) -> u64 {
        self.rendering
            .counters()
            .frames_published_from_painted_textures
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn frames_dropped(&self) -> u64 {
        self.rendering
            .counters()
            .frames_dropped
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn audio_blocks_published(&self) -> u64 {
        self.rendering
            .counters()
            .audio_blocks_published
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn events_published(&self) -> u64 {
        self.rendering
            .counters()
            .events_published
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn data_messages_delivered(&self) -> u64 {
        self.rendering
            .counters()
            .data_messages_delivered
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn data_messages_refused(&self) -> u64 {
        self.rendering
            .counters()
            .data_messages_refused
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn page_input_video_frames_delivered(&self) -> u64 {
        self.rendering
            .counters()
            .page_input_video_frames_delivered
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn page_input_audio_blocks_delivered(&self) -> u64 {
        self.rendering
            .counters()
            .page_input_audio_blocks_delivered
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn page_input_chunks_refused(&self) -> u64 {
        self.rendering
            .counters()
            .page_input_chunks_refused
            .load(Ordering::Relaxed)
    }

    #[getter]
    fn browser_host_reconnects(&self) -> u64 {
        self.rendering
            .counters()
            .browser_host_reconnects
            .load(Ordering::Relaxed)
    }

    /// Stop delivering data and close the tab. Idempotent.
    fn close(&mut self, python: Python<'_>) {
        python.detach(|| self.rendering.close());
    }
}

#[pymodule]
fn _browser_native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PythonBrowserPageRendering>()?;
    let python = module.py();
    module.add(
        "BrowserPageNotOpened",
        python.get_type::<BrowserPageNotOpened>(),
    )?;
    module.add(
        "BrowserPageNotRenderable",
        python.get_type::<BrowserPageNotRenderable>(),
    )?;
    module.add(
        "BrowserPagePortRefused",
        python.get_type::<BrowserPagePortRefused>(),
    )?;
    module.add(
        "BrowserHostNotLeased",
        python.get_type::<BrowserHostNotLeased>(),
    )?;
    module.add(
        "BrowserHostUnreachable",
        python.get_type::<BrowserHostUnreachable>(),
    )?;
    module.add(
        "BrowserPageRefusedByTheBrowserHost",
        python.get_type::<BrowserPageRefusedByTheBrowserHost>(),
    )?;
    module.add(
        "BrowserTabProtocolBroken",
        python.get_type::<BrowserTabProtocolBroken>(),
    )?;
    module.add(
        "BrowserPageNodeSetUpNothingToOpenItOn",
        python.get_type::<BrowserPageNodeSetUpNothingToOpenItOn>(),
    )?;
    module.add(
        "BrowserPageThreadNotStarted",
        python.get_type::<BrowserPageThreadNotStarted>(),
    )?;
    Ok(())
}
