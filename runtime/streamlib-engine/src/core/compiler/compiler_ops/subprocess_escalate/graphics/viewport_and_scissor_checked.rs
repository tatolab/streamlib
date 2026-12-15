// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The viewport and scissor a draw takes per frame, checked against its
//! render area before anything is recorded with them.

use crate::core::rhi::{ScissorRect, Viewport};

/// Why `viewport` and `scissor`, of a draw over `render_area`, its width and
/// height, are refused: a viewport value that is not finite, a viewport
/// holding no pixel, a depth outside [0, 1], or a scissor holding no pixel,
/// starting before the render area or ending past it. `None` where both are
/// taken.
pub(in super::super) fn why_a_viewport_and_scissor_are_refused(
    viewport: &Viewport,
    scissor: &ScissorRect,
    render_area: (u32, u32),
) -> Option<String> {
    let Viewport {
        x,
        y,
        width,
        height,
        min_depth,
        max_depth,
    } = *viewport;
    if ![x, y, width, height, min_depth, max_depth]
        .iter()
        .all(|value| value.is_finite())
    {
        return Some(format!(
            "the viewport {viewport:?} holds a value that is not finite"
        ));
    }
    if width <= 0.0 || height <= 0.0 {
        return Some(format!(
            "the viewport is {width}x{height}, which holds no pixel"
        ));
    }
    if ![min_depth, max_depth]
        .iter()
        .all(|depth| (0.0..=1.0).contains(depth))
    {
        return Some(format!(
            "the viewport's depth runs from {min_depth} to {max_depth}, outside [0, 1]"
        ));
    }
    let (area_width, area_height) = render_area;
    let ScissorRect {
        x: scissor_x,
        y: scissor_y,
        width: scissor_width,
        height: scissor_height,
    } = *scissor;
    if scissor_width == 0 || scissor_height == 0 {
        return Some(format!(
            "the scissor is {scissor_width}x{scissor_height}, which holds no pixel"
        ));
    }
    let (Ok(left), Ok(top)) = (u64::try_from(scissor_x), u64::try_from(scissor_y)) else {
        return Some(format!(
            "the scissor starts at ({scissor_x}, {scissor_y}), before the render area"
        ));
    };
    if left + u64::from(scissor_width) > u64::from(area_width)
        || top + u64::from(scissor_height) > u64::from(area_height)
    {
        return Some(format!(
            "the scissor {scissor_width}x{scissor_height} at ({scissor_x}, {scissor_y}) ends past \
             the {area_width}x{area_height} render area"
        ));
    }
    None
}
