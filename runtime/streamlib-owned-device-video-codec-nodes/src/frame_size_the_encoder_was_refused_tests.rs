// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use crate::frame_size_the_encoder_was_refused::FrameSizeTheEncoderWasRefused;

#[test]
fn an_encoder_never_refused_refuses_no_size() {
    let never_refused = FrameSizeTheEncoderWasRefused::default();
    assert_eq!(
        never_refused.refuse_a_frame_of_the_size_refused(0, 0),
        Ok(())
    );
}

#[test]
fn every_frame_of_the_size_refused_last_gets_its_refusal_and_no_other_size_does() {
    let mut refused = FrameSizeTheEncoderWasRefused::default();
    let refusal = refused.record_the_size_refused(4480, 1440, "H264Encoder: too wide");
    assert_eq!(
        refusal,
        "H264Encoder: too wide; every 4480x1440 frame is discarded, and a frame of another size \
         is tried"
    );
    assert_eq!(
        refused.refuse_a_frame_of_the_size_refused(4480, 1440),
        Err(refusal)
    );
    assert_eq!(
        refused.refuse_a_frame_of_the_size_refused(1280, 720),
        Ok(())
    );
    assert_eq!(
        refused.refuse_a_frame_of_the_size_refused(1440, 4480),
        Ok(())
    );

    let later_refusal = refused.record_the_size_refused(1280, 720, "H264Encoder: out of memory");
    assert_eq!(
        refused.refuse_a_frame_of_the_size_refused(1280, 720),
        Err(later_refusal)
    );
    assert_eq!(
        refused.refuse_a_frame_of_the_size_refused(4480, 1440),
        Ok(())
    );
}
