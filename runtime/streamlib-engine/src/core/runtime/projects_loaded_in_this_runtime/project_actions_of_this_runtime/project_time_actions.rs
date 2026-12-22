// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_runtime_client_contract::local_api_wire_contract::BeatAsAPresenterFindsIt;

use super::*;
use crate::core::context::PresentationReported;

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

    /// Take `presentation`, a picture of the loaded project `project_id` that `presenter`
    /// showed, as one tick of the project's beat when its clock names a presenter as the beat's
    /// source and no other presenter drives it now; how the project's beat stands to the
    /// presenter then. A project that is not started has no beat to drive. Refused, changing
    /// nothing, for a project that is not loaded, a nameless presenter, and a picture shown
    /// after its report was sent.
    pub fn report_presentation(
        &self,
        project_id: &str,
        presenter: &str,
        presentation: PresentationReported,
    ) -> Result<BeatAsAPresenterFindsIt> {
        let loaded = self.loaded_project_of_the_id(project_id)?;
        if presenter.trim().is_empty() {
            return Err(Error::Configuration(
                "a report of a presentation names its presenter, and this one names none"
                    .to_string(),
            ));
        }
        if presentation.presented_at_ns > presentation.sent_at_ns {
            return Err(Error::Configuration(format!(
                "the presenter `{presenter}` says it showed its picture at {} ns and sent the \
                 report of it earlier, at {} ns; both are read off one clock",
                presentation.presented_at_ns, presentation.sent_at_ns
            )));
        }
        Ok(loaded.log_route().run_entered(|| {
            loaded.runtime_context.lock().clone().map_or(
                BeatAsAPresenterFindsIt::NotDrivenByPresenters,
                |started| {
                    started
                        .project_clock
                        .take_a_presentation_reported(presenter, presentation)
                },
            )
        }))
    }
}
