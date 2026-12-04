# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Face Landmarker reads the node's `rgba8_unorm` frame as it is, alpha and all, and places
the face's points where it places them on the same picture's red, green and blue alone."""

from __future__ import annotations

import numpy
from PIL import Image
from pinned_test_picture import PORTRAIT, fetched_or_skipped
from tatolab.ai.face_landmark_values import FACE_POINT_COUNT, face_point_rows_of
from tatolab.ai.face_landmarks import loaded_face_landmarker


def _portrait_rgba() -> numpy.ndarray:
    with Image.open(fetched_or_skipped(PORTRAIT)) as portrait:
        return numpy.asarray(portrait.convert("RGBA"), dtype=numpy.uint8)


def _face_point_rows_found_in(image_format, pixels: numpy.ndarray) -> numpy.ndarray:
    import mediapipe

    result = loaded_face_landmarker().detect_for_video(
        mediapipe.Image(image_format=image_format, data=numpy.ascontiguousarray(pixels)), 0
    )
    assert result.face_landmarks, "Face Landmarker found no face in the portrait"
    rows = face_point_rows_of(result.face_landmarks[0])
    assert rows is not None
    return rows


def test_an_rgba_frame_places_the_points_its_rgb_channels_do() -> None:
    import mediapipe

    rgba = _portrait_rgba()

    from_rgba = _face_point_rows_found_in(mediapipe.ImageFormat.SRGBA, rgba)
    from_rgb = _face_point_rows_found_in(mediapipe.ImageFormat.SRGB, rgba[:, :, :3])

    assert from_rgba.shape == (FACE_POINT_COUNT, 3)
    numpy.testing.assert_allclose(from_rgba[:, :2], from_rgb[:, :2], atol=0.005)
