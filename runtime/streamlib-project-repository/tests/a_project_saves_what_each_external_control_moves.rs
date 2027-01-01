// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_project_repository::{
    ProjectRepository, ProjectRepositoryRefusal, ProjectSettingsAction, ProjectTransactionAuthor,
    ProjectTransactionAuthorKind, TatolabProjectFile,
};
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, ExternalControlBehavior, ExternalControlBinding, ExternalControlTarget,
    MidiControlMessageKind,
};
use uuid::Uuid;

fn person() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Person,
        name: "A person".to_owned(),
        request: None,
    }
}

fn a_knob_bound(number: u8) -> ExternalControlBinding {
    ExternalControlBinding {
        binding: Uuid::new_v4(),
        control: ExternalControl::Midi {
            device: Some("a controller".to_owned()),
            channel: 1,
            message: MidiControlMessageKind::ControlChange,
            number: Some(number),
        },
        target: ExternalControlTarget::Input {
            node: Uuid::new_v4(),
            input: "amount".to_owned(),
            member: None,
            component: None,
        },
        behavior: ExternalControlBehavior::Follow,
        low: None,
        high: None,
        control_low: None,
        control_high: None,
    }
}

fn change(
    repository: &mut ProjectRepository,
    action: ProjectSettingsAction,
) -> Result<(), ProjectRepositoryRefusal> {
    repository
        .apply_project_settings_action(&person(), None, action)
        .map(|_| ())
}

fn set(
    repository: &mut ProjectRepository,
    binding: &ExternalControlBinding,
) -> Result<(), ProjectRepositoryRefusal> {
    change(
        repository,
        ProjectSettingsAction::SetExternalControlBinding {
            binding: Box::new(binding.clone()),
        },
    )
}

fn undo(repository: &mut ProjectRepository) {
    let reversal = repository.undo_by(&person()).unwrap();
    repository
        .apply_project_operations(
            &person(),
            None,
            Vec::new(),
            reversal.operations,
            reversal.lineage,
        )
        .unwrap();
}

#[test]
fn a_binding_is_saved_changed_and_removed_in_place_and_each_undoes() {
    let root = tempfile::tempdir().unwrap();
    let project_directory = root.path().join("robot-cell");
    let mut repository =
        ProjectRepository::create(&project_directory, "Robot cell", &person()).unwrap();
    let on_disk = || {
        TatolabProjectFile::read_from_project_directory(&project_directory)
            .unwrap()
            .external_control_bindings
    };
    let (first, second) = (a_knob_bound(1), a_knob_bound(2));
    set(&mut repository, &first).unwrap();
    set(&mut repository, &second).unwrap();
    assert_eq!(on_disk(), [first.clone(), second.clone()]);

    let changed = ExternalControlBinding {
        behavior: ExternalControlBehavior::Toggle,
        ..first.clone()
    };
    set(&mut repository, &changed).unwrap();
    assert_eq!(on_disk(), [changed.clone(), second.clone()]);

    change(
        &mut repository,
        ProjectSettingsAction::RemoveExternalControlBinding {
            binding: first.binding,
        },
    )
    .unwrap();
    assert_eq!(on_disk(), std::slice::from_ref(&second));

    undo(&mut repository);
    assert_eq!(on_disk(), [changed, second.clone()]);
    undo(&mut repository);
    assert_eq!(on_disk(), [first.clone(), second]);
    undo(&mut repository);
    assert_eq!(on_disk(), [first]);
}

#[test]
fn a_binding_no_control_could_move_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let mut repository =
        ProjectRepository::create(&root.path().join("rig"), "Rig", &person()).unwrap();
    for refused in [
        ExternalControlBinding {
            control_low: Some(1.0),
            ..a_knob_bound(1)
        },
        a_knob_bound(128),
        ExternalControlBinding {
            control: ExternalControl::Event {
                name: " ".to_owned(),
            },
            ..a_knob_bound(1)
        },
        ExternalControlBinding {
            target: ExternalControlTarget::Action {
                action: String::new(),
            },
            ..a_knob_bound(1)
        },
        ExternalControlBinding {
            target: ExternalControlTarget::Action {
                action: "jump".to_owned(),
            },
            high: Some(true.into()),
            ..a_knob_bound(1)
        },
    ] {
        assert!(matches!(
            set(&mut repository, &refused),
            Err(ProjectRepositoryRefusal::ExternalControlBindingDoesNotRead { .. })
        ));
    }
    let never_saved = Uuid::new_v4();
    assert!(matches!(
        change(
            &mut repository,
            ProjectSettingsAction::RemoveExternalControlBinding {
                binding: never_saved
            },
        ),
        Err(ProjectRepositoryRefusal::NoSuchExternalControlBinding(binding))
            if binding == never_saved
    ));
}
