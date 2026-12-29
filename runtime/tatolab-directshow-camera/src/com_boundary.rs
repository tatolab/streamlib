// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What every COM object of the DLL needs: panics stopped, the DLL kept loaded while one lives, and
//! memory a caller frees.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use windows::Win32::Foundation::{E_OUTOFMEMORY, E_UNEXPECTED};
use windows::Win32::System::Com::CoTaskMemAlloc;
use windows::core::Result;

static WHAT_KEEPS_THE_DLL_LOADED: AtomicUsize = AtomicUsize::new(0);

/// Run `called`, a panic in it becoming `E_UNEXPECTED`: one that left the DLL would end the program
/// it is loaded into.
pub(crate) fn stopping_panics<Answer>(called: impl FnOnce() -> Result<Answer>) -> Result<Answer> {
    catch_unwind(AssertUnwindSafe(called)).unwrap_or_else(|_| Err(E_UNEXPECTED.into()))
}

/// `mutex` locked, whether or not a panic was stopped while it was held.
pub(crate) fn locked<Guarded>(mutex: &Mutex<Guarded>) -> MutexGuard<'_, Guarded> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A bitwise copy of `contents` that the caller of the DLL frees with `CoTaskMemFree`. What the
/// contents point at goes with the copy.
pub(crate) fn copied_for_the_caller_to_free<Item>(contents: &[Item]) -> Result<*mut Item> {
    // SAFETY: the allocation is as long as the contents, and is checked before it is written.
    unsafe {
        let copy = CoTaskMemAlloc(size_of_val(contents)).cast::<Item>();
        if copy.is_null() {
            return Err(E_OUTOFMEMORY.into());
        }
        copy.copy_from_nonoverlapping(contents.as_ptr(), contents.len());
        Ok(copy)
    }
}

/// Held by every COM object, so Windows does not unload the DLL under one.
#[derive(Debug)]
pub(crate) struct KeepsTheDllLoaded;

impl KeepsTheDllLoaded {
    pub(crate) fn new() -> Self {
        keep_the_dll_loaded();
        Self
    }
}

impl Drop for KeepsTheDllLoaded {
    fn drop(&mut self) {
        let_the_dll_be_unloaded();
    }
}

pub(crate) fn keep_the_dll_loaded() {
    WHAT_KEEPS_THE_DLL_LOADED.fetch_add(1, Ordering::SeqCst);
}

pub(crate) fn let_the_dll_be_unloaded() {
    WHAT_KEEPS_THE_DLL_LOADED.fetch_sub(1, Ordering::SeqCst);
}

pub(crate) fn the_dll_may_be_unloaded() -> bool {
    WHAT_KEEPS_THE_DLL_LOADED.load(Ordering::SeqCst) == 0
}
