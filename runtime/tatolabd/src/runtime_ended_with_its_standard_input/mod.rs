// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A runtime started as an app's child, like a language server, ends when that app is gone: the
//! app holds the write end of the runtime's standard input and never writes to it, so the read end
//! closes whichever way the app ends, a clean quit, a crash or a kill. A runtime the app no longer
//! holds would otherwise keep the machine's socket, and the app's next copy, carrying a newer
//! runtime, finds it answering and leaves it alone.

use std::io::Read;

/// Watch `standard_input` on a thread of its own and, once it reaches its end or fails to read,
/// request the shutdown of every loaded project exactly as a first SIGTERM does.
pub(crate) fn end_the_runtime_once_its_standard_input_closes(
    standard_input: impl Read + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new()
        .name("standard-input-watch".to_owned())
        .spawn(move || {
            let how_it_closed = read_until_it_closes(standard_input);
            let _ = streamlib::sdk::runtime_control::request_the_shutdown_of_every_loaded_project(
                &format!(
                    "the runtime's standard input {how_it_closed}: the app that started it is gone"
                ),
            );
        })
        .map(|_| ())
}

/// Read and drop every byte of `standard_input` until it ends, saying how it closed.
fn read_until_it_closes(mut standard_input: impl Read) -> String {
    let mut discarded = [0u8; 256];
    loop {
        match standard_input.read(&mut discarded) {
            Ok(0) => return "reached its end".to_owned(),
            Ok(_) => {}
            Err(interrupted) if interrupted.kind() == std::io::ErrorKind::Interrupted => {}
            Err(unreadable) => return format!("could not be read ({unreadable})"),
        }
    }
}

#[cfg(test)]
mod tests;
