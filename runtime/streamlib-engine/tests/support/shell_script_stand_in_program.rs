// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! A program that runs the shell script beside it, named after it with
//! `.sh-script` appended, with the arguments it was given. The engine's tests
//! compile it on Windows, which starts no `#!` script.

use std::path::Path;
use std::process::Command;

fn main() {
    let shell = Path::new(env!("SHELL_THE_STAND_IN_RUNS"));
    let this_program = std::env::current_exe().expect("this program's own path");
    let mut script = this_program.as_os_str().to_owned();
    script.push(".sh-script");
    let mut search_path = shell
        .parent()
        .expect("the shell's folder")
        .as_os_str()
        .to_owned();
    if let Some(inherited) = std::env::var_os("PATH") {
        search_path.push(";");
        search_path.push(inherited);
    }
    let status = Command::new(shell)
        .arg(script)
        .args(std::env::args_os().skip(1))
        .env("PATH", search_path)
        .env("SHELL_SCRIPT_STAND_IN", &this_program)
        .status()
        .expect("the shell starts");
    std::process::exit(status.code().unwrap_or(1));
}
