// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Moving and removing files another program may be reading.
//!
//! Windows refuses either while another program holds the file, or any file in the folder, open.
//! An indexer, a virus scanner or a sync client holds one for a moment, so a refusal is waited out;
//! one that lasts is answered naming the file. Linux and macOS never refuse for that.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long a file another program holds is waited for.
const LONGEST_WAIT_FOR_ANOTHER_PROGRAM: Duration = Duration::from_secs(2);

const FIRST_WAIT_BEFORE_TRYING_AGAIN: Duration = Duration::from_millis(5);
const LONGEST_WAIT_BEFORE_TRYING_AGAIN: Duration = Duration::from_millis(100);

/// [`std::fs::rename`], waiting out another program holding `from` or `to`. A refusal that names
/// what is held keeps its [`io::Error::kind`] and carries no OS error code.
pub fn move_once_no_program_holds_it(
    from: impl AsRef<Path>,
    to: impl AsRef<Path>,
) -> io::Result<()> {
    let (from, to) = (from.as_ref(), to.as_ref());
    once_no_program_holds_it(|| std::fs::rename(from, to)).map_err(|refusal| {
        naming_what_is_held(refusal, || {
            format!("{} could not be moved to {}", from.display(), to.display())
        })
    })
}

/// [`std::fs::remove_file`], waiting out another program holding the file.
pub fn remove_a_file_once_no_program_holds_it(file: impl AsRef<Path>) -> io::Result<()> {
    let file = file.as_ref();
    once_no_program_holds_it(|| std::fs::remove_file(file)).map_err(|refusal| {
        naming_what_is_held(refusal, || {
            format!("{} could not be removed", file.display())
        })
    })
}

/// [`std::fs::remove_dir`], waiting out another program holding the folder, which is empty or, on
/// Windows, a junction.
pub fn remove_an_empty_folder_once_no_program_holds_it(folder: impl AsRef<Path>) -> io::Result<()> {
    let folder = folder.as_ref();
    once_no_program_holds_it(|| std::fs::remove_dir(folder)).map_err(|refusal| {
        naming_what_is_held(refusal, || {
            format!("{} could not be removed", folder.display())
        })
    })
}

/// [`std::fs::remove_dir_all`], waiting out another program holding a file in the folder. What was
/// removed before a refusal stays removed.
pub fn remove_a_folder_once_no_program_holds_it(folder: impl AsRef<Path>) -> io::Result<()> {
    let folder = folder.as_ref();
    once_no_program_holds_it(|| std::fs::remove_dir_all(folder)).map_err(|refusal| {
        naming_what_is_held(refusal, || {
            format!("{} could not be removed", folder.display())
        })
    })
}

fn once_no_program_holds_it(mut attempt: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let give_up_at = Instant::now() + LONGEST_WAIT_FOR_ANOTHER_PROGRAM;
    let mut wait = FIRST_WAIT_BEFORE_TRYING_AGAIN;
    loop {
        match attempt() {
            Err(refusal) if may_be_held_by_another_program(&refusal) => {
                if Instant::now() + wait > give_up_at {
                    return Err(refusal);
                }
            }
            ended => return ended,
        }
        std::thread::sleep(wait);
        wait = (wait * 2).min(LONGEST_WAIT_BEFORE_TRYING_AGAIN);
    }
}

fn naming_what_is_held(
    refusal: io::Error,
    what_was_not_done: impl FnOnce() -> String,
) -> io::Error {
    if !may_be_held_by_another_program(&refusal) {
        return refusal;
    }
    io::Error::new(
        refusal.kind(),
        format!(
            "{}, as another program may have it open: {refusal}",
            what_was_not_done()
        ),
    )
}

#[cfg(windows)]
fn may_be_held_by_another_program(refusal: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_DIR_NOT_EMPTY, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };

    // A folder with an open file in it is refused as access denied, and one whose removed file is
    // still open elsewhere as not empty.
    refusal.raw_os_error().is_some_and(|code| {
        [
            ERROR_ACCESS_DENIED,
            ERROR_DIR_NOT_EMPTY,
            ERROR_LOCK_VIOLATION,
            ERROR_SHARING_VIOLATION,
        ]
        .contains(&(code as u32))
    })
}

#[cfg(unix)]
fn may_be_held_by_another_program(_refusal: &io::Error) -> bool {
    false
}

#[cfg(test)]
mod tests;
