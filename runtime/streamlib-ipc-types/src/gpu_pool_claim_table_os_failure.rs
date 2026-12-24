// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// The calling thread's last OS error, naming the `call` that failed.
pub(crate) fn claim_table_os_failure(call: &str) -> std::io::Error {
    let os_error = std::io::Error::last_os_error();
    std::io::Error::new(
        os_error.kind(),
        format!("GPU pool claim table {call}: {os_error}"),
    )
}
