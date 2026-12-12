# Copyright (c) 2025 Tatolab LLC
# SPDX-License-Identifier: GPL-3.0-only

"""Model nodes for Tatolab projects: one node per model, each loading its own weights."""

from .estimate_depth import EstimateDepth as EstimateDepth
from .face_landmarks import FaceLandmarks as FaceLandmarks
from .optical_flow import OpticalFlow as OpticalFlow
from .segment_body_parts import SegmentBodyParts as SegmentBodyParts

__all__ = ["EstimateDepth", "FaceLandmarks", "OpticalFlow", "SegmentBodyParts"]
