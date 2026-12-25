// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

/// Mental revert: copy the fourth byte, and a camera whose decoder leaves it zero publishes a
/// picture nobody sees.
#[test]
fn red_and_blue_change_places_and_every_pixel_is_opaque() {
    let mut rgba = [0; 8];
    write_a_bgrx_row_as_opaque_rgba(&[1, 2, 3, 0, 10, 20, 30, 128], &mut rgba);
    assert_eq!(rgba, [3, 2, 1, 255, 30, 20, 10, 255]);
}

#[test]
fn a_bottom_up_buffer_gives_its_last_row_first() {
    assert_eq!(start_of_the_row_from_the_top(0, 3, -16), Some(32));
    assert_eq!(start_of_the_row_from_the_top(2, 3, -16), Some(0));
    assert_eq!(start_of_the_row_from_the_top(3, 3, -16), None);
    assert_eq!(start_of_the_row_from_the_top(2, 3, 16), Some(32));
}
