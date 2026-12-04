# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Model nodes for Tatolab streams: one node per model, each loading its own weights."""

from .face_landmarks import FaceLandmarks as FaceLandmarks

__all__ = ["FaceLandmarks"]
