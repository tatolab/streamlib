// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl Runner {
    /// Run the scaled clock of the loaded stream whose id is `project_id` at
    /// `scale` from now on; stream time carries on from where it stands. Live
    /// only: the stream's graph document keeps the clock it names.
    pub fn set_project_clock_scale(
        &self,
        project_id: &str,
        scale: f64,
    ) -> Result<ProjectClockReading> {
        let loaded = self.loaded_project_of_the_id(project_id)?;
        loaded
            .log_route()
            .run_entered(|| loaded.set_project_clock_scale(scale))
    }
}
