// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Mental revert: copy the fourth byte, and a camera whose decoder leaves it zero publishes a
/// picture nobody sees.
#[test]
fn red_and_blue_change_places_and_every_pixel_is_opaque() {
    let mut rgba = [0; 8];
    CapturedBgrxRows::filling(&[1, 2, 3, 0, 10, 20, 30, 128], 1, 8)
        .write_as_opaque_rgba(8, &mut rgba)
        .expect("the row is there");
    assert_eq!(rgba, [3, 2, 1, 255, 30, 20, 10, 255]);
}

#[test]
fn rows_come_out_from_the_top_whichever_way_they_lie_and_without_their_padding() {
    let two_rows_with_padding = [1, 1, 1, 0, 9, 9, 2, 2, 2, 0, 9, 9];
    let mut rgba = [0; 8];
    CapturedBgrxRows::filling(&two_rows_with_padding, 2, 6)
        .write_as_opaque_rgba(4, &mut rgba)
        .expect("both rows are there");
    assert_eq!(rgba, [1, 1, 1, 255, 2, 2, 2, 255]);
    CapturedBgrxRows::filling(&two_rows_with_padding, 2, -6)
        .write_as_opaque_rgba(4, &mut rgba)
        .expect("both rows are there");
    assert_eq!(rgba, [2, 2, 2, 255, 1, 1, 1, 255]);
}

/// Mental revert: trust the height the media type states, and a decoder that hands over less is
/// read past its end.
#[test]
fn a_row_outside_the_bytes_is_refused() {
    let one_row = [0; 4];
    for stride_bytes in [4, -4, i32::MIN] {
        let rows = CapturedBgrxRows::filling(&one_row, 2, stride_bytes);
        assert!(rows.write_as_opaque_rgba(4, &mut [0; 8]).is_none());
    }
}
