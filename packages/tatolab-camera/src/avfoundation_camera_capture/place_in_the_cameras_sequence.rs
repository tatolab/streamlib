// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Which frame of the camera's own sequence each one delivered is. AVFoundation numbers no frame,
//! but calls its delegate once for each it delivers and once for each drop, so counting those
//! calls is the sequence, which no jitter or slip of a presentation time moves. Only a drop of a
//! number of frames it does not know is measured, by the presentation times around it.

use objc2_core_foundation::CFString;
use objc2_core_media::{
    CMGetAttachment, CMSampleBuffer, kCMSampleBufferAttachmentKey_DroppedFrameReason,
    kCMSampleBufferDroppedFrameReason_Discontinuity,
};

/// How many frames one drop the session reports stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FramesOneDropStandsFor {
    One,
    /// A discontinuity: at least one, and the session does not know how many.
    AnUnknownNumber,
}

impl FramesOneDropStandsFor {
    /// What the reason attached to `dropped`, the sample buffer of a drop, says.
    pub(super) fn stated_by(dropped: &CMSampleBuffer) -> Self {
        // SAFETY: both are CoreMedia-exported constants, a sample buffer bears attachments, and
        // the mode out-parameter may be null.
        let (reason, discontinuity) = unsafe {
            (
                CMGetAttachment(
                    dropped,
                    kCMSampleBufferAttachmentKey_DroppedFrameReason,
                    std::ptr::null_mut(),
                ),
                kCMSampleBufferDroppedFrameReason_Discontinuity,
            )
        };
        let is_a_discontinuity = reason
            .as_ref()
            .and_then(|reason| reason.downcast_ref::<CFString>())
            .is_some_and(|reason| reason == discontinuity);
        if is_a_discontinuity {
            Self::AnUnknownNumber
        } else {
            Self::One
        }
    }
}

/// The place of the session's next frame among every frame its camera captured, delivered or
/// dropped.
#[derive(Debug, Default)]
pub(super) struct PlaceInTheCamerasSequence {
    next_frame: u64,
    last_delivered: Option<DeliveredFrame>,
    /// The time from one frame to the next, as the last two delivered frames with a known number
    /// between them were apart.
    frame_interval_ns: Option<i64>,
    /// Whether a drop since the last delivered frame stands for an unknown number.
    dropped_an_unknown_number: bool,
}

#[derive(Debug, Clone, Copy)]
struct DeliveredFrame {
    place: u64,
    timestamp_ns: i64,
}

impl PlaceInTheCamerasSequence {
    /// The place of the frame the session just delivered, captured at `timestamp_ns`.
    pub(super) fn of_a_delivered_frame(&mut self, timestamp_ns: i64) -> u64 {
        let mut place = self.next_frame;
        if let Some(last) = self.last_delivered {
            let since_the_last_ns = timestamp_ns.saturating_sub(last.timestamp_ns);
            if !self.dropped_an_unknown_number {
                let frames_since = i64::try_from(place - last.place).unwrap_or(i64::MAX);
                self.frame_interval_ns =
                    Some(since_the_last_ns / frames_since).filter(|interval_ns| *interval_ns > 0);
            } else if let Some(interval_ns) = self.frame_interval_ns {
                let frames_since = (since_the_last_ns + interval_ns / 2) / interval_ns;
                place = place.max(last.place + u64::try_from(frames_since).unwrap_or(0));
            }
        }
        self.dropped_an_unknown_number = false;
        self.last_delivered = Some(DeliveredFrame {
            place,
            timestamp_ns,
        });
        self.next_frame = place + 1;
        place
    }

    /// Pass over what the session just dropped.
    pub(super) fn pass_over_a_drop(&mut self, dropped: FramesOneDropStandsFor) {
        self.next_frame += 1;
        self.dropped_an_unknown_number |= dropped == FramesOneDropStandsFor::AnUnknownNumber;
    }
}
