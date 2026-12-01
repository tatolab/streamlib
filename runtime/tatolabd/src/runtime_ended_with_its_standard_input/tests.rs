// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[test]
fn reading_ends_at_the_end_of_input_whatever_was_written_first() {
    assert_eq!(
        read_until_it_closes(&b"written before the app went"[..]),
        "reached its end"
    );
    assert_eq!(read_until_it_closes(&b""[..]), "reached its end");
}

#[test]
fn reading_ends_when_the_input_fails() {
    struct Fails;
    impl Read for Fails {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        }
    }
    assert!(read_until_it_closes(Fails).starts_with("could not be read"));
}
