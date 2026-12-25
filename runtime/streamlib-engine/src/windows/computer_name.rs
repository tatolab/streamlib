// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use windows_sys::Win32::System::SystemInformation::{
    ComputerNamePhysicalDnsHostname, GetComputerNameExW,
};

/// Past the longest DNS host name Windows gives a computer, 63 characters, in UTF-16 units.
const LONGEST_COMPUTER_NAME_READ: usize = 256;

/// This machine's hostname, or `None` when it reports none.
pub(crate) fn this_hosts_name() -> Option<String> {
    let mut buffer = vec![0_u16; LONGEST_COMPUTER_NAME_READ];
    let mut name_length = LONGEST_COMPUTER_NAME_READ as u32;
    // SAFETY: the buffer is as long as the length passed, which the call
    // replaces with the length it wrote.
    let reported = unsafe {
        GetComputerNameExW(
            ComputerNamePhysicalDnsHostname,
            buffer.as_mut_ptr(),
            &mut name_length,
        )
    };
    let host_name = String::from_utf16_lossy(buffer.get(..name_length as usize)?);

    (reported != 0 && !host_name.is_empty()).then_some(host_name)
}
