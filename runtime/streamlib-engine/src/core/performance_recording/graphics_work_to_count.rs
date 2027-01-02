// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

/// What a recording counts of the graphics card's work, which slows the card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GraphicsWorkToCount {
    pub(crate) each_pass: bool,
    pub(crate) each_mesh: bool,
    pub(crate) shader_numbers: bool,
}

impl GraphicsWorkToCount {
    /// What a request that asks for these counts: each pass wherever it asks for anything, each
    /// mesh a pass draws by itself, which draws in more parts what one draw drew, and the numbers
    /// the shaders of a pass tell, which has those shaders do more.
    pub fn asked_for(
        count_graphics_work: bool,
        count_each_mesh: bool,
        count_shader_numbers: bool,
    ) -> Self {
        Self {
            each_pass: count_graphics_work || count_each_mesh || count_shader_numbers,
            each_mesh: count_each_mesh,
            shader_numbers: count_shader_numbers,
        }
    }

    /// What of it a card counts: nothing unless it `counts_the_work_of_passes`, and no number a
    /// shader tells unless its `pixels_write_to_buffers`.
    pub(crate) fn counted_by_a_card_that(
        self,
        counts_the_work_of_passes: bool,
        pixels_write_to_buffers: bool,
    ) -> Self {
        if !counts_the_work_of_passes {
            return Self::default();
        }
        Self {
            shader_numbers: self.shader_numbers && pixels_write_to_buffers,
            ..self
        }
    }
}
