// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A graph that refuses to connect two pins again, as DirectShow's does while something plays.

use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL};
use windows::Win32::Media::DirectShow::{
    IBaseFilter, IEnumFilters, IFilterGraph, IFilterGraph_Impl, IPin,
};
use windows::Win32::Media::MediaFoundation::AM_MEDIA_TYPE;
use windows::core::{PCWSTR, Ref, Result, implement};

#[implement(IFilterGraph)]
pub(crate) struct GraphThatWillNotReconnect;

impl IFilterGraph_Impl for GraphThatWillNotReconnect_Impl {
    fn AddFilter(&self, _: Ref<'_, IBaseFilter>, _: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn RemoveFilter(&self, _: Ref<'_, IBaseFilter>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumFilters(&self) -> Result<IEnumFilters> {
        Err(E_NOTIMPL.into())
    }
    fn FindFilterByName(&self, _: &PCWSTR) -> Result<IBaseFilter> {
        Err(E_NOTIMPL.into())
    }
    fn ConnectDirect(
        &self,
        _: Ref<'_, IPin>,
        _: Ref<'_, IPin>,
        _: *const AM_MEDIA_TYPE,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Reconnect(&self, _: Ref<'_, IPin>) -> Result<()> {
        Err(E_FAIL.into())
    }
    fn Disconnect(&self, _: Ref<'_, IPin>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetDefaultSyncSource(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}
