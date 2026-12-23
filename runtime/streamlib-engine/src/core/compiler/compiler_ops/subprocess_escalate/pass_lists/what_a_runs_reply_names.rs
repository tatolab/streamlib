// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! What the reply to a run of a pass list names besides its layouts: the
//! frame published for each texture it exports, and the value it signals on
//! the completion timeline of each tensor it binds.

use crate::core::compiler::compiler_ops::subprocess_escalate_wire_types::escalate_response::{
    EscalateResponseExportedFrame, EscalateResponseGpuPoolSlotFrame,
    EscalateResponseTensorCompletionAfterTheRun, EscalateResponseTextureLayoutAfterTheRun,
};
use crate::core::context::{PassListBoundForOneSubmission, PassListInFlight, TextureRegistration};
use crate::iceoryx2::GpuPoolSlotFrameDescriptorBody;

use super::resources_of_a_list::FramePickedForAnExport;

/// The frame one tick published for one texture its list exports.
pub(super) struct ExportedFrameOfATick {
    /// The export's place in the list's resources.
    pub(super) resource: u32,
    handle_id: String,
    /// The frame's descriptor, its timeline value and image layout as the
    /// tick leaves it; `None` for a frame no claim table covers.
    pub(super) gpu_pool_slot_frame: Option<GpuPoolSlotFrameDescriptorBody>,
    /// The value the tick's submission signals on the frame's
    /// `produce_done` timeline.
    timeline_value: Option<u64>,
}

impl ExportedFrameOfATick {
    /// The surface id the frame is published under.
    pub(super) fn published_frame_id(&self) -> &str {
        &self.handle_id
    }

    /// This frame as a reply names it.
    pub(super) fn on_the_wire(self) -> EscalateResponseExportedFrame {
        EscalateResponseExportedFrame {
            resource: self.resource,
            handle_id: self.handle_id,
            gpu_pool_slot_frame: self
                .gpu_pool_slot_frame
                .map(EscalateResponseGpuPoolSlotFrame::of_the_body),
            timeline_value: self
                .timeline_value
                .map(|timeline_value| timeline_value.to_string()),
        }
    }
}

/// The frame published for each texture a list exports, each with the value
/// its submission signals on the frame's `produce_done` timeline, as
/// `timeline_value_of` reads it by the frame's surface id, and the layout it
/// left the frame in, as the layouts it left say.
pub(super) fn exported_frames_of(
    frames_picked: Vec<FramePickedForAnExport>,
    texture_layouts_after_the_run: &[EscalateResponseTextureLayoutAfterTheRun],
    timeline_value_of: impl Fn(&str) -> Option<u64>,
) -> Vec<ExportedFrameOfATick> {
    frames_picked
        .into_iter()
        .map(
            |FramePickedForAnExport {
                 resource,
                 published,
             }| {
                let layout = texture_layouts_after_the_run
                    .iter()
                    .find(|layout| layout.surface_id == published.published_frame_id);
                let timeline_value = timeline_value_of(&published.published_frame_id);
                ExportedFrameOfATick {
                    resource,
                    gpu_pool_slot_frame: published.gpu_pool_slot_frame.map(|body| {
                        GpuPoolSlotFrameDescriptorBody {
                            timeline_value: timeline_value.unwrap_or(0),
                            image_layout: layout.map_or(0, |layout| layout.image_layout),
                            ..body
                        }
                    }),
                    handle_id: published.published_frame_id,
                    timeline_value,
                }
            },
        )
        .collect()
}

/// The value `value_on` reads on the texture of `textures_left` a list names
/// `surface_id`; `None` where it names none, or none of that name has one.
pub(super) fn value_on_the_texture_left_as(
    surface_id: &str,
    textures_left: &[(String, TextureRegistration)],
    value_on: impl Fn(&TextureRegistration) -> Option<u64>,
) -> Option<u64> {
    textures_left
        .iter()
        .filter(|(left_as, _)| left_as == surface_id)
        .find_map(|(_, registration)| value_on(registration))
}

/// The value `in_flight` signals on the completion timeline of each tensor
/// `bound` binds that carries one, by the surface id the list names it under,
/// each named once.
pub(super) fn tensor_completions_of_a_run(
    bound: &PassListBoundForOneSubmission,
    in_flight: &PassListInFlight,
) -> Vec<EscalateResponseTensorCompletionAfterTheRun> {
    let mut surface_ids_named = std::collections::HashSet::new();
    bound
        .storage_buffers_bound_with_their_surface_ids()
        .filter_map(|(surface_id, tensor)| {
            Some((
                surface_id,
                in_flight.completion_value_signaled_for_the_buffer(tensor)?,
            ))
        })
        .filter(|(surface_id, _)| surface_ids_named.insert(*surface_id))
        .map(
            |(surface_id, value)| EscalateResponseTensorCompletionAfterTheRun {
                surface_id: surface_id.to_string(),
                timeline_value: value.to_string(),
            },
        )
        .collect()
}
