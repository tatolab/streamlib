// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The extent a running capture's frames arrive at. Another app opening the
//! same camera can change the device's format under a running capture, so a
//! capture follows the extent its frames arrive at rather than refuse them.

/// The extent a capture's frames last arrived at, starting from the one it
/// negotiated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraDeliveredExtent {
    width: u32,
    height: u32,
}

/// What one frame's extent means for the capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraDeliveredExtentOfAFrame {
    /// The frame arrived at the extent the last one did.
    Unchanged { width: u32, height: u32 },
    /// The frame arrived at a new extent, which the capture now follows.
    Changed {
        width: u32,
        height: u32,
        previous_width: u32,
        previous_height: u32,
    },
}

impl CameraDeliveredExtentOfAFrame {
    pub fn extent(&self) -> (u32, u32) {
        match *self {
            Self::Unchanged { width, height } | Self::Changed { width, height, .. } => {
                (width, height)
            }
        }
    }
}

impl CameraDeliveredExtent {
    pub fn negotiated(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    /// Follow the extent a frame arrived at; an extent with no pixels, or one
    /// too large to describe, is refused.
    pub fn follow(
        &mut self,
        delivered_width: usize,
        delivered_height: usize,
    ) -> Result<CameraDeliveredExtentOfAFrame, String> {
        let (Ok(width), Ok(height)) = (
            u32::try_from(delivered_width),
            u32::try_from(delivered_height),
        ) else {
            return Err(format!(
                "a frame arrived at {delivered_width}x{delivered_height}, an extent too large \
                 to convert"
            ));
        };
        if width == 0 || height == 0 {
            return Err(format!(
                "a frame arrived at {width}x{height}, with no pixels"
            ));
        }
        let previous = *self;
        *self = Self { width, height };
        Ok(if previous == *self {
            CameraDeliveredExtentOfAFrame::Unchanged { width, height }
        } else {
            CameraDeliveredExtentOfAFrame::Changed {
                width,
                height,
                previous_width: previous.width,
                previous_height: previous.height,
            }
        })
    }
}

#[cfg(test)]
mod tests;
