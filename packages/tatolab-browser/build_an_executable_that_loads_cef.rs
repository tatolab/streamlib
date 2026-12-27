// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

#![allow(clippy::disallowed_macros)] // build.rs uses println! for `cargo:` directives
//! The build script of both executables that load CEF. On Linux and Windows each
//! finds CEF's library beside itself, in the CEF runtime it is staged into; on
//! macOS it loads CEF's framework from its app bundle.

fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("linux") => println!("cargo::rustc-link-arg-bins=-Wl,-rpath,$ORIGIN"),
        Ok("windows") => {
            let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../windows_10_and_later.manifest");
            println!("cargo::rerun-if-changed={}", manifest.display());
            println!("cargo::rustc-link-arg-bins=/MANIFEST:EMBED");
            println!(
                "cargo::rustc-link-arg-bins=/MANIFESTINPUT:{}",
                manifest.display()
            );
        }
        _ => {}
    }
}
