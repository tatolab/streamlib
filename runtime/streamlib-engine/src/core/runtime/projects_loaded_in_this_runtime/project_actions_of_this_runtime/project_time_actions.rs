// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;

impl Runner {
    /// Hold the time of the loaded project `project_id` where it stands when `held`, or carry it
    /// on from where it was held when not, recording it so every later load of the project, the
    /// runtime's next start's included, runs it the same. Its nodes keep running and every
    /// edit still applies; only the project time they read and stamp stands still. A project
    /// whose start was refused takes it at the start that lands. Refused, changing nothing,
    /// for a project that is not loaded, and for a recorded project whose record is not written.
    pub fn set_project_time_held(&self, project_id: &str, held: bool) -> Result<()> {
        let loaded = self.loaded_project_of_the_id(project_id)?;
        let recorded = loaded.holding() == LoadedProjectHolding::RecordedByTheRuntime;
        loaded.log_route().run_entered(|| {
            loaded.set_its_project_time_held_once_recorded(held, || {
                if recorded {
                    self.change_the_record_of_the_project(project_id, |record| {
                        record.project_time_held = held;
                    })
                } else {
                    Ok(())
                }
            })
        })
    }
}
