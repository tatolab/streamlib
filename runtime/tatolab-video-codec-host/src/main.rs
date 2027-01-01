// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! `tatolab-video-codec-host`: the machine's video codec host, run by the
//! runtime as a shared native service. It listens on the socket the runtime
//! names — a named pipe on Windows — and every connection is one encoder or
//! decoder node's session on the one device it opens per GPU and direction.
//! `SIGTERM` ends it; on Windows the runtime ends it without asking.

use std::process::ExitCode;

use streamlib_runtime_client_contract::shared_native_service_command_line::SharedNativeServiceCommandLine;

fn main() -> ExitCode {
    // The runtime hands its own `RUST_LOG` down; with none, info and above.
    let log_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(log_filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let command_line = match SharedNativeServiceCommandLine::of_the_arguments(
        "the video codec host",
        std::env::args().skip(1),
    ) {
        Ok(command_line) => command_line,
        Err(refusal) => {
            tracing::error!("{refusal}");
            return ExitCode::from(2);
        }
    };
    match serve_codec_sessions_on(&command_line.listen_socket) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            tracing::error!("{failure}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
fn serve_codec_sessions_on(listen_socket: &std::path::Path) -> Result<(), String> {
    use streamlib_owned_device_video_codec_nodes::video_codec_host::serve_video_codec_sessions;
    use streamlib_owned_device_video_codec_nodes::video_codec_host_socket::VideoCodecHostListener;

    let listener = VideoCodecHostListener::bind(listen_socket)
        .map_err(|failure| format!("{} could not be bound: {failure}", listen_socket.display()))?;
    tracing::info!(
        "the video codec host {} serves codec sessions on {}",
        std::process::id(),
        listen_socket.display()
    );
    serve_video_codec_sessions(listener)
}

#[cfg(target_os = "macos")]
fn serve_codec_sessions_on(_listen_socket: &std::path::Path) -> Result<(), String> {
    Err("the video codec host codes with Vulkan Video, on Linux and Windows only".to_string())
}
