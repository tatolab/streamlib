// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::owner_only_directory::create_an_owner_only_directory_and_its_missing_parents;

/// A folder holding one file, and that file.
fn a_folder_holding_a_file(under: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let folder = under.join("folder");
    create_an_owner_only_directory_and_its_missing_parents(&folder).unwrap();
    let file = folder.join("held.txt");
    std::fs::write(&file, "held").unwrap();
    (folder, file)
}

/// `file`, open as a program that lets nobody else move or remove it holds it.
fn hold(file: &Path) -> std::fs::File {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ);
    }
    options.open(file).unwrap()
}

#[test]
fn a_folder_is_moved_once_the_file_held_in_it_is_let_go() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let (folder, file) = a_folder_holding_a_file(temporary_directory.path());
    let moved = temporary_directory.path().join("moved");
    let held = hold(&file);
    let letting_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });

    move_once_no_program_holds_it(&folder, &moved).unwrap();

    letting_go.join().unwrap();
    assert_eq!(std::fs::read(moved.join("held.txt")).unwrap(), b"held");
    assert!(!folder.exists());
}

#[cfg(windows)]
#[test]
fn a_file_held_for_good_is_named_and_stays_where_it_is() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let (_folder, file) = a_folder_holding_a_file(temporary_directory.path());
    let _held = hold(&file);

    let refusal =
        move_once_no_program_holds_it(&file, temporary_directory.path().join("moved")).unwrap_err();

    assert!(refusal.to_string().contains("held.txt"), "{refusal}");
    assert!(file.exists());
}

#[test]
fn a_file_that_is_not_there_is_not_waited_for() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let started = Instant::now();

    let refusal = remove_a_file_once_no_program_holds_it(temporary_directory.path().join("absent"))
        .unwrap_err();

    assert_eq!(refusal.kind(), io::ErrorKind::NotFound);
    assert!(started.elapsed() < LONGEST_WAIT_FOR_ANOTHER_PROGRAM);
}

/// `file`, open as a program that lets nobody else open it holds it.
#[cfg(windows)]
fn hold_unshared(file: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(file)
        .unwrap()
}

#[cfg(windows)]
#[test]
fn a_file_held_unshared_is_read_once_it_is_let_go_and_named_while_it_is_not() {
    let temporary_directory = tempfile::tempdir().unwrap();
    let (_folder, file) = a_folder_holding_a_file(temporary_directory.path());
    let held = hold_unshared(&file);

    let refusal = read_a_file_if_there_once_no_program_holds_it(&file).unwrap_err();
    assert!(refusal.to_string().contains("held.txt"), "{refusal}");

    let letting_go = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(held);
    });
    assert_eq!(
        read_a_file_once_no_program_holds_it(&file).unwrap(),
        b"held"
    );
    letting_go.join().unwrap();
}

#[test]
fn a_file_that_is_not_there_reads_as_none() {
    let temporary_directory = tempfile::tempdir().unwrap();

    let read =
        read_a_file_if_there_once_no_program_holds_it(temporary_directory.path().join("absent"));

    assert_eq!(read.unwrap(), None);
}
