// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The size of the frames an encoder was refused a session for, for good:
//! each is refused again without another try, whichever session is minted,
//! and frames of any other size are still tried.

#[derive(Debug)]
struct FramesRefusedForTheirSize {
    width: u32,
    height: u32,
    refusal: String,
}

/// The frame size, if any, an encoder will not ask for a session for again.
#[derive(Debug, Default)]
pub(crate) struct FrameSizeTheEncoderWasRefused {
    refused_last: Option<FramesRefusedForTheirSize>,
}

impl FrameSizeTheEncoderWasRefused {
    /// Refuse a frame of the size no session could be minted for.
    pub(crate) fn refuse_a_frame_of_the_size_refused(
        &self,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        match &self.refused_last {
            Some(refused) if (refused.width, refused.height) == (width, height) => {
                Err(refused.refusal.clone())
            }
            _ => Ok(()),
        }
    }

    /// Record that `mint_failure` refuses every frame of this size a session,
    /// answering with the refusal each of them gets.
    pub(crate) fn record_the_size_refused(
        &mut self,
        width: u32,
        height: u32,
        mint_failure: &str,
    ) -> String {
        let refusal = format!(
            "{mint_failure}; every {width}x{height} frame is discarded, and a frame of another \
             size is tried"
        );
        self.refused_last = Some(FramesRefusedForTheirSize {
            width,
            height,
            refusal: refusal.clone(),
        });
        refusal
    }
}
