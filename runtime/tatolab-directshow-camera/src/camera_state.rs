// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the filter and its pin both know, behind one lock.
//!
//! The lock is never held across a call into another filter: a filter being connected or stopped
//! calls back into the pin on the same thread.

use streamlib_windows_virtual_camera_contract::camera_format::{
    CameraFormat, CameraFormatAtARate, DEFAULT_PICTURE_INTERVAL, formats_offered,
};
use windows::Win32::Media::DirectShow::{
    FILTER_STATE, IFilterGraph, IMemAllocator, IMemInputPin, IPin, State_Stopped,
};
use windows::Win32::Media::IReferenceClock;
use windows::core::Interface;

use crate::picture_stream::PictureStream;
use crate::pictures_a_project_sends::size_a_project_sends_now;

/// The connection to the pin that takes the pictures.
#[derive(Clone)]
pub(crate) struct ConnectionToTheReceivingPin {
    pub(crate) receiving_pin: IPin,
    pub(crate) picture_input: IMemInputPin,
    pub(crate) picture_allocator: IMemAllocator,
    pub(crate) format: CameraFormatAtARate,
}

// SAFETY: a DirectShow input pin and its allocator are called from the source's thread by design.
unsafe impl Send for ConnectionToTheReceivingPin {}

pub(crate) struct CameraState {
    /// Fixed when the camera is opened, so an index into it stays good.
    pub(crate) formats_offered: Vec<CameraFormat>,
    /// The one format the program asked for with `IAMStreamConfig::SetFormat`.
    pub(crate) format_asked_for: Option<CameraFormatAtARate>,
    pub(crate) connection: Option<ConnectionToTheReceivingPin>,
    pub(crate) filter_state: FILTER_STATE,
    pub(crate) reference_clock: Option<IReferenceClock>,
    pub(crate) picture_stream: Option<PictureStream>,
    pub(crate) name_in_the_graph: Vec<u16>,
    /// Held without a reference, as DirectShow asks: the graph holds the filter, and tells it as
    /// it leaves.
    graph: *mut std::ffi::c_void,
}

// SAFETY: DirectShow's filters, pins, allocators and clocks are called from any thread, and the
// graph is only ever called through a reference taken while the filter is in it.
unsafe impl Send for CameraState {}

impl CameraState {
    pub(crate) fn of_a_camera_just_opened() -> Self {
        Self {
            formats_offered: formats_offered(size_a_project_sends_now()),
            format_asked_for: None,
            connection: None,
            filter_state: State_Stopped,
            reference_clock: None,
            picture_stream: None,
            name_in_the_graph: Vec::new(),
            graph: std::ptr::null_mut(),
        }
    }

    /// The formats a program may connect with, the preferred one first: the one it asked for, or
    /// every one offered.
    pub(crate) fn formats_to_connect_with(&self) -> Vec<CameraFormatAtARate> {
        match self.format_asked_for {
            Some(asked_for) => vec![asked_for],
            None => self
                .formats_offered
                .iter()
                .map(|&format| CameraFormatAtARate {
                    format,
                    picture_interval: DEFAULT_PICTURE_INTERVAL,
                })
                .collect(),
        }
    }

    /// The format pictures come in now, or would on connecting.
    pub(crate) fn current_format(&self) -> Option<CameraFormatAtARate> {
        self.connection
            .as_ref()
            .map(|connection| connection.format)
            .or_else(|| self.formats_to_connect_with().first().copied())
    }

    pub(crate) fn graph(&self) -> Option<IFilterGraph> {
        // SAFETY: the graph told the filter it joined and has not told it that it left.
        unsafe { IFilterGraph::from_raw_borrowed(&self.graph) }.cloned()
    }

    pub(crate) fn join_the_graph(&mut self, graph: Option<&IFilterGraph>) {
        self.graph = graph.map_or(std::ptr::null_mut(), Interface::as_raw);
    }
}
