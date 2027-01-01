// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::process::{Command, Stdio};

use super::*;

/// Longer than any step here takes on a busy machine.
const LONG_ENOUGH: Duration = Duration::from_secs(20);

#[test]
fn bytes_go_both_ways_at_once() {
    const MESSAGE_BYTES: usize = 1_000_000;
    let (mut one, mut other) = NamedPipeStream::pair().unwrap();
    let mut one_writing = one.try_clone().unwrap();
    let mut other_writing = other.try_clone().unwrap();

    std::thread::scope(|threads| {
        threads.spawn(move || one_writing.write_all(&vec![1; MESSAGE_BYTES]).unwrap());
        threads.spawn(move || other_writing.write_all(&vec![2; MESSAGE_BYTES]).unwrap());
        let read_by_one = threads.spawn(move || {
            let mut read = vec![0; MESSAGE_BYTES];
            one.read_exact(&mut read).unwrap();
            read
        });
        let mut read_by_other = vec![0; MESSAGE_BYTES];
        other.read_exact(&mut read_by_other).unwrap();

        assert_eq!(read_by_other, vec![1; MESSAGE_BYTES]);
        assert_eq!(read_by_one.join().unwrap(), vec![2; MESSAGE_BYTES]);
    });
}

#[test]
fn what_was_written_before_a_shutdown_is_read_and_then_the_end() {
    let (mut one, mut other) = NamedPipeStream::pair().unwrap();
    let _another_holder_of_the_same_end = one.try_clone().unwrap();
    one.write_all(b"last words").unwrap();
    one.shut_down_both_ways();

    let mut read = Vec::new();
    other.read_to_end(&mut read).unwrap();

    assert_eq!(read, b"last words");
    assert_eq!(
        other.write_all(b"late").unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}

#[test]
fn a_shutdown_ends_a_read_under_way_on_another_thread() {
    let (one, _other) = NamedPipeStream::pair().unwrap();
    let mut reading = one.try_clone().unwrap();
    let read = std::thread::spawn(move || reading.read(&mut [0; 8]));
    std::thread::sleep(Duration::from_millis(50));

    one.shut_down_both_ways();

    assert_eq!(read.join().unwrap().unwrap(), 0);
    assert_eq!(
        one.try_clone().unwrap().write(b"x").unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}

#[test]
fn a_read_with_nothing_to_read_times_out_and_loses_nothing() {
    let (mut one, mut other) = NamedPipeStream::pair().unwrap();
    one.set_read_timeout(Some(Duration::from_millis(30)))
        .unwrap();
    assert_eq!(
        one.read(&mut [0; 8]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );

    other.write_all(b"after").unwrap();
    one.set_read_timeout(Some(LONG_ENOUGH)).unwrap();
    let mut read = [0; 5];
    one.read_exact(&mut read).unwrap();

    assert_eq!(&read, b"after");
}

#[test]
fn a_write_to_an_end_that_stopped_reading_times_out() {
    let (mut one, _other) = NamedPipeStream::pair().unwrap();
    one.set_write_timeout(Some(Duration::from_millis(50)))
        .unwrap();

    let stalled = one.write_all(&vec![0; 4 * 1024 * 1024]).unwrap_err();

    assert_eq!(stalled.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn what_is_written_before_the_client_connects_reaches_it() {
    let (mut served, path) = NamedPipeStream::serve_to_one_client().unwrap();
    let writing = std::thread::spawn(move || {
        served.write_all(b"setup").unwrap();
        served
    });
    let mut connected = NamedPipeStream::connect(&path).unwrap();

    let mut read = [0; 5];
    connected.read_exact(&mut read).unwrap();

    assert_eq!(&read, b"setup");
    drop(writing.join().unwrap());
    assert_eq!(connected.read(&mut [0; 8]).unwrap(), 0);
}

#[test]
fn a_client_that_connects_later_than_a_write_waits_is_waited_for_first() {
    const A_WRITE_WAITS: Duration = Duration::from_millis(30);
    let (mut served, path) = NamedPipeStream::serve_to_one_client().unwrap();
    served.set_write_timeout(Some(A_WRITE_WAITS)).unwrap();
    assert_eq!(
        served
            .wait_until_the_client_connects(A_WRITE_WAITS)
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
    let connecting = std::thread::spawn(move || {
        std::thread::sleep(A_WRITE_WAITS * 5);
        NamedPipeStream::connect(&path).unwrap()
    });

    served.wait_until_the_client_connects(LONG_ENOUGH).unwrap();
    served.write_all(b"setup").unwrap();

    let mut read = [0; 5];
    connecting.join().unwrap().read_exact(&mut read).unwrap();
    assert_eq!(&read, b"setup");
}

#[test]
fn a_shutdown_ends_the_wait_for_a_client() {
    let (served, _path) = NamedPipeStream::serve_to_one_client().unwrap();
    let waiting = served.try_clone().unwrap();
    let waited = std::thread::spawn(move || waiting.wait_until_the_client_connects(LONG_ENOUGH));
    std::thread::sleep(Duration::from_millis(50));

    served.shut_down_both_ways();

    assert_eq!(
        waited.join().unwrap().unwrap_err().kind(),
        io::ErrorKind::BrokenPipe
    );
}

#[test]
fn a_child_that_ends_without_connecting_reads_as_the_end() {
    let (mut served, _path) = NamedPipeStream::serve_to_one_client().unwrap();
    let mut child = Command::new("cmd.exe")
        .args(["/c", "exit 3"])
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    served.set_read_timeout(Some(LONG_ENOUGH)).unwrap();
    served
        .wait_for_a_client_only_while_this_process_runs(
            std::os::windows::io::AsHandle::as_handle(&child)
                .try_clone_to_owned()
                .unwrap(),
        )
        .unwrap();

    assert_eq!(served.read(&mut [0; 8]).unwrap(), 0);
    child.wait().unwrap();
}

#[test]
fn a_channel_no_client_ever_connected_to_is_let_go() {
    let (served, path) = NamedPipeStream::serve_to_one_client().unwrap();
    drop(served);

    assert_eq!(
        NamedPipeStream::connect(&path).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}
