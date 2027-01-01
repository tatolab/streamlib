// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_windows_virtual_camera_contract::shared_picture_memory::{
    SharedPictureFound, SharedPictureReader,
};

use super::*;

#[test]
fn a_camera_of_another_name_is_refused_naming_both() {
    let refusal = DirectShowCameraSender::open("Desk cam").unwrap_err();
    let words = refusal.to_string();
    assert!(words.contains("\"Desk cam\""), "{words}");
    assert!(words.contains(TATO_STUDIO_CAMERA_NAME), "{words}");
}

#[test]
fn a_camera_not_installed_is_missing_and_one_in_use_is_busy() {
    for (refusal, why) in [
        (
            DirectShowCameraRefusal::CameraNotInstalled,
            WhyTheDeviceRefused::Missing,
        ),
        (
            DirectShowCameraRefusal::CameraFedByAnotherStream,
            WhyTheDeviceRefused::Busy,
        ),
    ] {
        match crate::core::Error::from(refusal) {
            crate::core::Error::DeviceRefused(refused) => assert_eq!(refused.why, why),
            other => panic!("{other} is no device's refusal"),
        }
    }
}

/// One test, as the camera's names are one for the whole session.
#[test]
fn one_sender_at_a_time_has_its_pictures_read_until_it_ends() {
    let mut sender = DirectShowCameraSender::start_sending().unwrap();
    assert!(matches!(
        DirectShowCameraSender::start_sending(),
        Err(DirectShowCameraRefusal::CameraFedByAnotherStream)
    ));
    assert!(matches!(
        sender.write_yuyv_frame(&[0; 16], 8),
        Err(DirectShowCameraRefusal::FrameRefused(_))
    ));
    assert!(matches!(
        sender.offer_extent(3, 2),
        Err(DirectShowCameraRefusal::FrameRefused(_))
    ));

    // Its own mapping, as the DLL's in another program is.
    let as_a_program_sees_it = WritableSharedPictureMemory::open().unwrap();
    let mut reader = SharedPictureReader::default();
    sender.offer_extent(4, 2).unwrap();
    sender
        .write_yuyv_frame(
            &[
                1, 2, 3, 4, 5, 6, 7, 8, 0xEE, 0xEE, 11, 12, 13, 14, 15, 16, 17, 18,
            ],
            10,
        )
        .unwrap();
    assert_eq!(
        reader.read(&as_a_program_sees_it),
        SharedPictureFound::ANewOne
    );
    let picture = reader.picture().unwrap();
    assert_eq!((picture.width, picture.height), (4, 2));
    assert_eq!(
        picture.macropixels,
        [0x0403_0201, 0x0807_0605, 0x0E0D_0C0B, 0x1211_100F]
    );

    drop(sender);
    assert_eq!(
        reader.read(&as_a_program_sees_it),
        SharedPictureFound::Nothing
    );
    drop(DirectShowCameraSender::start_sending().unwrap());
}
