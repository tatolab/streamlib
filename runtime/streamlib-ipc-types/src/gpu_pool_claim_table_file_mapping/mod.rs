// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A GPU pool claim table's rows in an unnamed file mapping, so every
//! interpreter handed the mapping's handle claims in the same memory.

use std::os::windows::io::{
    AsHandle, AsRawHandle as _, BorrowedHandle, FromRawHandle as _, OwnedHandle,
};
use std::ptr::NonNull;

use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};

use crate::{GPU_POOL_CLAIM_TABLE_BYTES, GPU_POOL_CLAIM_TABLE_ROWS, GpuPoolClaimTableRow};

/// A claim table's rows, in a file mapping backed by the paging file. Windows
/// fixes a mapping's size as it is created, so no holder can shrink it under
/// another.
pub struct GpuPoolClaimTableFileMapping {
    file_mapping: OwnedHandle,
    rows: NonNull<GpuPoolClaimTableRow>,
}

// SAFETY: the mapping is shared memory of atomics only, read and written
// through `&GpuPoolClaimTableRow`, and unmapped once in `Drop`.
unsafe impl Send for GpuPoolClaimTableFileMapping {}
// SAFETY: as above; every access is an atomic operation.
unsafe impl Sync for GpuPoolClaimTableFileMapping {}

impl GpuPoolClaimTableFileMapping {
    /// A fresh table: zeroed rows, which publish nothing and hold no claims.
    pub fn create(_pool_name: &str) -> std::io::Result<Self> {
        // SAFETY: an unnamed mapping of the paging file, with default security.
        let raw_file_mapping = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                GPU_POOL_CLAIM_TABLE_BYTES as u32,
                std::ptr::null(),
            )
        };
        if raw_file_mapping.is_null() {
            return Err(claim_table_os_failure("CreateFileMappingW"));
        }
        // SAFETY: CreateFileMappingW returned a fresh handle nothing else owns.
        Self::adopt(unsafe { OwnedHandle::from_raw_handle(raw_file_mapping) })
    }

    /// Map a table from the handle its creator handed over, refused when the
    /// mapping is smaller than one table.
    pub fn adopt(file_mapping: OwnedHandle) -> std::io::Result<Self> {
        // SAFETY: maps one table's bytes of an owned handle, which Windows
        // refuses for a smaller mapping or a handle of another kind.
        let mapped = unsafe {
            MapViewOfFile(
                file_mapping.as_raw_handle(),
                FILE_MAP_READ | FILE_MAP_WRITE,
                0,
                0,
                GPU_POOL_CLAIM_TABLE_BYTES,
            )
        };
        let rows = NonNull::new(mapped.Value.cast::<GpuPoolClaimTableRow>())
            .ok_or_else(|| claim_table_os_failure("MapViewOfFile"))?;
        Ok(Self { file_mapping, rows })
    }

    /// Every row of the table.
    pub fn rows(&self) -> &[GpuPoolClaimTableRow] {
        // SAFETY: the mapping holds GPU_POOL_CLAIM_TABLE_ROWS page-aligned rows
        // of atomics, zeroed or written only through this type, for `self`'s life.
        unsafe { std::slice::from_raw_parts(self.rows.as_ptr(), GPU_POOL_CLAIM_TABLE_ROWS) }
    }

    /// The mapping's handle, for handing the table to another process.
    pub fn file_mapping(&self) -> BorrowedHandle<'_> {
        self.file_mapping.as_handle()
    }
}

impl Drop for GpuPoolClaimTableFileMapping {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the view `adopt` mapped.
        unsafe {
            UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                Value: self.rows.as_ptr().cast(),
            })
        };
    }
}

fn claim_table_os_failure(call: &str) -> std::io::Error {
    let os_error = std::io::Error::last_os_error();
    std::io::Error::new(
        os_error.kind(),
        format!("GPU pool claim table {call}: {os_error}"),
    )
}

#[cfg(test)]
mod tests;
