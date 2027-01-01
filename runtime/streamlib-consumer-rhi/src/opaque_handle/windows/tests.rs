// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::cell::Cell;
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::windows::io::IntoRawHandle as _;

use super::*;

#[test]
fn every_export_is_a_handle_of_its_own_from_one_ask_of_the_driver() {
    let (mut reader, writer) = std::io::pipe().unwrap();
    let writer = Cell::new(Some(writer));
    let kept = OpaqueHandleKeptBetweenExports::default();
    let export = || {
        kept.duplicated_or_first_asked_of_the_driver(|| {
            let writer = writer.take().expect("the driver is asked once");
            Ok(writer.into_raw_handle())
        })
        .unwrap()
    };

    let first = export();
    let second = export();
    assert_ne!(first.as_raw_handle(), second.as_raw_handle());
    drop(first);
    File::from(second).write_all(b"second").unwrap();
    File::from(export()).write_all(b"third").unwrap();

    let mut written = [0; 11];
    reader.read_exact(&mut written).unwrap();
    assert_eq!(&written, b"secondthird");
}

#[test]
fn an_ask_the_driver_refuses_is_made_again_by_the_next_export() {
    let kept = OpaqueHandleKeptBetweenExports::default();

    let refused =
        kept.duplicated_or_first_asked_of_the_driver(|| Err(vk::ErrorCode::OUT_OF_HOST_MEMORY));
    let (_reader, writer) = std::io::pipe().unwrap();
    let exported = kept.duplicated_or_first_asked_of_the_driver(|| Ok(writer.into_raw_handle()));

    assert_eq!(refused.err(), Some(vk::ErrorCode::OUT_OF_HOST_MEMORY));
    assert!(exported.is_ok());
}
