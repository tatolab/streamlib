// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::os::windows::ffi::OsStringExt as _;
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};

/// The longest path Windows opens, in UTF-16 units.
const LONGEST_WINDOWS_PATH: usize = 32_768;

/// The path of the module containing this function.
pub(super) fn path_of_the_image_this_code_is_in() -> Option<std::path::PathBuf> {
    let mut module = std::ptr::null_mut();
    // SAFETY: with `FROM_ADDRESS` the name is only an address to look up, and
    // `module` outlives the call.
    let named_the_module = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            path_of_the_image_this_code_is_in as *const u16,
            &mut module,
        )
    };
    if named_the_module == 0 {
        return None;
    }
    let mut module_path = vec![0_u16; LONGEST_WINDOWS_PATH];
    // SAFETY: the buffer is as long as the length passed.
    let module_path_length = unsafe {
        GetModuleFileNameW(
            module,
            module_path.as_mut_ptr(),
            LONGEST_WINDOWS_PATH as u32,
        )
    } as usize;
    if module_path_length == 0 || module_path_length == LONGEST_WINDOWS_PATH {
        return None;
    }
    module_path.truncate(module_path_length);
    Some(std::ffi::OsString::from_wide(&module_path).into())
}
