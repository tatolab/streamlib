// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::{Map, Value, json};
use streamlib_project_repository::{
    CompGraphDocumentLink, CompGraphDocumentLinkEnd, CompGraphDocumentNode,
    CompGraphNodeStudioFields, CompGraphOperation, GraphOperationOnAComp, ProjectOperation,
    ProjectRepository, ProjectRepositoryRefusal, ProjectTransactionAuthor,
    ProjectTransactionAuthorKind, ProjectTransactionLineage, ProjectTransactionRequest,
    ProjectTransactionReversal, ProjectTransactionUndoState, ValueOfAChange,
};
use streamlib_runtime_client_contract::local_api_wire_contract::PendingChangeOnTheWire;
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;
use uuid::Uuid;

struct ProjectHoldingALamp {
    root: tempfile::TempDir,
    repository: ProjectRepository,
    comp: Uuid,
    lamp: Uuid,
}

impl ProjectHoldingALamp {
    /// A project with one comp holding a lamp of brightness 1.
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project_directory = root.path().join("desk");
        ProjectRepository::create(
            &project_directory,
            "desk",
            &ProjectTransactionAuthor::the_runtime(),
        )
        .unwrap();
        let (comp, lamp) = (Uuid::new_v4(), Uuid::new_v4());
        create_directory_and_its_missing_parents_at_the_process_umask(
            project_directory.join("comps"),
        )
        .unwrap();
        std::fs::write(
            project_directory.join("comps/main.comp.json"),
            json!({
                "asset": comp,
                "nodes": [{
                    "id": lamp,
                    "name": "lamp",
                    "type": "nodes.lamp:Lamp",
                    "input_values": { "brightness": 1.0 },
                }],
                "links": [],
            })
            .to_string(),
        )
        .unwrap();
        Self {
            repository: ProjectRepository::open(&project_directory).unwrap(),
            root,
            comp,
            lamp,
        }
    }

    fn on_the_comp(&self, graph_operation: CompGraphOperation) -> ProjectOperation {
        ProjectOperation::CompGraph(GraphOperationOnAComp {
            comp: self.comp,
            graph_operation,
        })
    }

    fn apply(&mut self, author: &ProjectTransactionAuthor, operation: CompGraphOperation) {
        let operation = self.on_the_comp(operation);
        self.repository
            .apply_project_operations(
                author,
                None,
                Vec::new(),
                vec![operation],
                ProjectTransactionLineage::NewEdit,
            )
            .unwrap();
    }

    fn reverse(
        &mut self,
        author: &ProjectTransactionAuthor,
        reversal: ProjectTransactionReversal,
    ) -> Result<(), ProjectRepositoryRefusal> {
        self.repository
            .apply_project_operations(
                author,
                None,
                Vec::new(),
                reversal.operations,
                reversal.lineage,
            )
            .map(|_| ())
    }

    fn set(&mut self, author: &ProjectTransactionAuthor, input: &str, to: Value) {
        let node = self.the_lamp();
        self.apply(
            author,
            CompGraphOperation::set_node_input_value_of(&node, input.to_owned(), None, Some(to)),
        );
    }

    fn the_lamp(&self) -> CompGraphDocumentNode {
        self.repository
            .comp_graph_document(self.comp)
            .unwrap()
            .node(self.lamp)
            .unwrap()
    }

    fn document(&self) -> Vec<u8> {
        self.repository
            .comp_graph_document(self.comp)
            .unwrap()
            .canonical_bytes()
            .unwrap()
    }

    /// The agent's three edits for one request: a shade linked onto the lamp, the lamp made
    /// brighter, then brighter still.
    fn make_it_cozy(&mut self) -> Uuid {
        let shade = a_node("shade", "nodes.shade:Shade");
        let shade_id = shade.id;
        let onto_the_lamp = CompGraphDocumentLink {
            source: CompGraphDocumentLinkEnd {
                node: shade_id,
                port: "color".to_owned(),
                member: None,
            },
            target: CompGraphDocumentLinkEnd {
                node: self.lamp,
                port: "color".to_owned(),
                member: None,
            },
        };
        let agent = an_agent_asked("r1", "Make it cozy");
        self.apply(
            &agent,
            CompGraphOperation::AddNode {
                node: shade,
                links: vec![onto_the_lamp],
            },
        );
        self.set(&agent, "brightness", json!(2.0));
        self.set(&agent, "brightness", json!(3.0));
        shade_id
    }

    fn the_one_pending_change(&self) -> PendingChangeOnTheWire {
        let mut changes = self.repository.the_pending_changes().unwrap();
        assert_eq!(changes.len(), 1);
        changes.remove(0)
    }

    fn the_brightness(&self) -> ValueOfAChange {
        ValueOfAChange {
            comp: self.comp,
            node: self.lamp,
            input: "brightness".to_owned(),
            member: None,
        }
    }
}

fn a_node(name: &str, node_type: &str) -> CompGraphDocumentNode {
    CompGraphDocumentNode {
        id: Uuid::new_v4(),
        name: name.to_owned(),
        node_type: node_type.to_owned(),
        input_values: Map::new(),
        exposed_config_fields: Vec::new(),
        studio: Box::new(CompGraphNodeStudioFields::default()),
        fragment: None,
    }
}

fn a_person() -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Person,
        name: "Dana".to_owned(),
        request: None,
    }
}

fn an_agent_asked(id: &str, text: &str) -> ProjectTransactionAuthor {
    ProjectTransactionAuthor {
        kind: ProjectTransactionAuthorKind::Agent,
        name: "Assistant".to_owned(),
        request: Some(ProjectTransactionRequest {
            id: id.to_owned(),
            text: text.to_owned(),
        }),
    }
}

#[test]
fn the_edits_of_one_request_are_listed_as_what_they_come_to_together() {
    let mut project = ProjectHoldingALamp::new();
    let shade = project.make_it_cozy();
    project.set(&a_person(), "warmth", json!(5));

    let change = project.the_one_pending_change();

    assert_eq!(change.change, "r1");
    assert_eq!(change.request_text, "Make it cozy");
    assert_eq!(
        (change.author_kind.as_str(), change.author_name.as_str()),
        ("agent", "Assistant")
    );
    assert_eq!(change.transactions.len(), 3);
    assert_eq!(change.nodes_added.len(), 1);
    assert_eq!(change.nodes_added[0].node, shade.to_string());
    assert_eq!(change.nodes_added[0].name, "shade");
    assert!(change.nodes_removed.is_empty());
    assert_eq!(change.links_added.len(), 1);
    assert_eq!(change.links_added[0].target_node, project.lamp.to_string());
    assert_eq!(change.values_changed.len(), 1);
    let brightness = &change.values_changed[0];
    assert_eq!(brightness.input, "brightness");
    assert_eq!(brightness.old_value, Some(json!(1.0)));
    assert_eq!(brightness.new_value, Some(json!(3.0)));
    assert_eq!(brightness.value_now, Some(json!(3.0)));
}

#[test]
fn what_a_change_adds_and_takes_out_again_is_not_listed() {
    let mut project = ProjectHoldingALamp::new();
    let agent = an_agent_asked("r1", "Try a shade");
    let shade = a_node("shade", "nodes.shade:Shade");
    project.apply(
        &agent,
        CompGraphOperation::AddNode {
            node: shade.clone(),
            links: Vec::new(),
        },
    );
    project.apply(
        &agent,
        CompGraphOperation::RemoveNode {
            node: shade,
            links: Vec::new(),
        },
    );
    project.set(&agent, "brightness", json!(2.0));
    project.set(&agent, "brightness", json!(1.0));

    let change = project.the_one_pending_change();

    assert!(change.nodes_added.is_empty() && change.nodes_removed.is_empty());
    assert!(change.values_changed.is_empty() && change.other_operations.is_empty());
}

#[test]
fn a_value_set_whole_after_one_of_its_members_is_listed_as_it_was_before_both() {
    let mut project = ProjectHoldingALamp::new();
    project.set(&a_person(), "place", json!({ "x": 1, "y": 2 }));
    let agent = an_agent_asked("r1", "Move it");
    let node = project.the_lamp();
    project.apply(
        &agent,
        CompGraphOperation::set_node_input_value_of(
            &node,
            "place".to_owned(),
            Some("x".to_owned()),
            Some(json!(5)),
        ),
    );
    let of_the_member = project.the_one_pending_change();
    assert_eq!(of_the_member.values_changed[0].member.as_deref(), Some("x"));
    project.set(&agent, "place", json!({ "x": 9, "y": 9 }));

    let change = project.the_one_pending_change();

    assert_eq!(change.values_changed.len(), 1);
    assert_eq!(change.values_changed[0].member, None);
    assert_eq!(
        change.values_changed[0].old_value,
        Some(json!({ "x": 1, "y": 2 }))
    );
    assert_eq!(
        change.values_changed[0].new_value,
        Some(json!({ "x": 9, "y": 9 }))
    );
}

#[test]
fn an_accepted_change_stays_and_is_pending_no_more() {
    let mut project = ProjectHoldingALamp::new();
    project.make_it_cozy();
    let as_the_agent_left_it = project.document();

    let accepted = project
        .repository
        .accept_change(&a_person(), None, "r1")
        .unwrap()
        .into_applied_transaction();

    assert_eq!(accepted.transaction.accepts_change.as_deref(), Some("r1"));
    assert!(accepted.transaction.operations.is_empty());
    assert_eq!(project.document(), as_the_agent_left_it);
    assert!(project.repository.the_pending_changes().unwrap().is_empty());
    assert!(matches!(
        project.repository.undo_of_the_change("r1"),
        Err(ProjectRepositoryRefusal::NoSuchPendingChange(_))
    ));
    assert!(matches!(
        project.repository.accept_change(&a_person(), None, "r1"),
        Err(ProjectRepositoryRefusal::NoSuchPendingChange(_))
    ));
    // Read back from disk, the acceptance still stands, and an edit after it is pending anew.
    project.repository = ProjectRepository::open(project.repository.project_directory()).unwrap();
    assert!(project.repository.the_pending_changes().unwrap().is_empty());
    project.set(
        &an_agent_asked("r1", "Make it cozy"),
        "brightness",
        json!(4.0),
    );
    assert_eq!(project.the_one_pending_change().transactions.len(), 1);
}

#[test]
fn a_person_undoes_the_whole_change_in_one_step_and_can_take_that_back() {
    let mut project = ProjectHoldingALamp::new();
    let before = project.document();
    project.make_it_cozy();
    let after = project.document();
    let edits = project.the_one_pending_change().transactions;

    let undo = project.repository.undo_of_the_change("r1").unwrap();
    project.reverse(&a_person(), undo).unwrap();

    assert_eq!(project.document(), before);
    assert!(project.repository.the_pending_changes().unwrap().is_empty());
    let undo_states = project
        .repository
        .the_undo_state_of_each_transaction()
        .unwrap();
    for edit in &edits {
        assert_eq!(
            undo_states[&edit.parse::<Uuid>().unwrap()],
            ProjectTransactionUndoState::UndoneNotRedoable
        );
    }
    assert!(matches!(
        project.repository.undo_by(&an_agent_asked("r2", "Undo")),
        Err(ProjectRepositoryRefusal::NothingToUndo { .. })
    ));

    let taken_back = project.repository.undo_by(&a_person()).unwrap();
    project.reverse(&a_person(), taken_back).unwrap();

    assert_eq!(project.document(), after);
    assert_eq!(project.the_one_pending_change().transactions, edits);
    assert!(
        project
            .repository
            .undo_by(&an_agent_asked("r2", "Undo"))
            .is_ok()
    );
}

#[test]
fn a_redone_edit_stays_in_the_change_it_was_made_for() {
    let mut project = ProjectHoldingALamp::new();
    project.make_it_cozy();
    let the_agent_naming_no_request = ProjectTransactionAuthor {
        request: None,
        ..an_agent_asked("r1", "")
    };
    let undo = project
        .repository
        .undo_by(&the_agent_naming_no_request)
        .unwrap();
    project.reverse(&the_agent_naming_no_request, undo).unwrap();
    let change = project.the_one_pending_change();
    assert_eq!(change.transactions.len(), 2);
    assert_eq!(change.values_changed[0].new_value, Some(json!(2.0)));

    let redo = project
        .repository
        .redo_by(&the_agent_naming_no_request)
        .unwrap();
    project.reverse(&the_agent_naming_no_request, redo).unwrap();

    let change = project.the_one_pending_change();
    assert_eq!(change.transactions.len(), 3);
    assert_eq!(change.values_changed[0].new_value, Some(json!(3.0)));
}

#[test]
fn one_value_is_put_back_and_the_rest_of_the_change_stays() {
    let mut project = ProjectHoldingALamp::new();
    project.make_it_cozy();
    let brightness = project.the_brightness();

    let put_back = project
        .repository
        .values_put_back_to_before_the_change("r1", std::slice::from_ref(&brightness))
        .unwrap();
    project.reverse(&a_person(), put_back).unwrap();

    assert_eq!(project.the_lamp().input_values["brightness"], json!(1.0));
    let change = project.the_one_pending_change();
    assert_eq!(change.nodes_added.len(), 1);
    assert_eq!(change.values_changed[0].new_value, Some(json!(3.0)));
    assert_eq!(change.values_changed[0].value_now, Some(json!(1.0)));
    assert!(matches!(
        project
            .repository
            .values_put_back_to_before_the_change("r1", std::slice::from_ref(&brightness)),
        Err(ProjectRepositoryRefusal::EachValueAlreadyPutBack(_))
    ));
    let never_set = ValueOfAChange {
        input: "warmth".to_owned(),
        ..brightness
    };
    assert!(matches!(
        project
            .repository
            .values_put_back_to_before_the_change("r1", &[never_set]),
        Err(ProjectRepositoryRefusal::ChangeSetNoSuchValue { .. })
    ));
}

#[test]
fn files_written_and_taken_out_for_one_request_are_put_back_at_once() {
    let mut project = ProjectHoldingALamp::new();
    let directory = project.repository.project_directory().to_path_buf();
    project
        .repository
        .write_project_file(&a_person(), None, "nodes/lamp.py", b"one", None)
        .unwrap();
    let agent = an_agent_asked("r1", "Rewrite the lamp");
    for content in [b"two".as_slice(), b"three"] {
        project
            .repository
            .write_project_file(&agent, None, "nodes/lamp.py", content, None)
            .unwrap();
        project
            .repository
            .write_project_file(&agent, None, "nodes/shade.py", content, None)
            .unwrap();
    }

    let undo = project.repository.undo_of_the_change("r1").unwrap();
    project.reverse(&a_person(), undo).unwrap();

    assert_eq!(
        std::fs::read(directory.join("nodes/lamp.py")).unwrap(),
        b"one"
    );
    assert!(!directory.join("nodes/shade.py").exists());
}

#[test]
fn the_project_before_the_change_is_a_duplicate_that_runs_beside_it() {
    let mut project = ProjectHoldingALamp::new();
    let before = project.document();
    project.make_it_cozy();
    let after = project.document();
    let into = project.root.path().join("desk-before");

    let duplicate = project
        .repository
        .duplicate_before_the_change_into("r1", &into, &a_person())
        .unwrap();

    assert_eq!(duplicate.project_file().name, "desk before");
    assert_ne!(
        duplicate.project_file().project,
        project.repository.project_file().project
    );
    let document_of_the_copy = std::fs::read_to_string(into.join("comps/main.comp.json")).unwrap();
    let copy: serde_json::Value = serde_json::from_str(&document_of_the_copy).unwrap();
    let comp_of_the_copy: Uuid = copy["asset"].as_str().unwrap().parse().unwrap();
    assert_ne!(comp_of_the_copy, project.comp);
    assert!(duplicate.comp_graph_document(comp_of_the_copy).is_ok());
    assert_eq!(
        document_of_the_copy
            .replace(&comp_of_the_copy.to_string(), &project.comp.to_string())
            .into_bytes(),
        before
    );
    assert_eq!(project.document(), after);
    assert_eq!(project.the_one_pending_change().transactions.len(), 3);

    let elsewhere = project.root.path().join("elsewhere");
    assert!(matches!(
        project
            .repository
            .duplicate_before_the_change_into("r9", &elsewhere, &a_person()),
        Err(ProjectRepositoryRefusal::NoSuchPendingChange(_))
    ));
    assert!(!elsewhere.exists());
}

#[test]
fn a_request_with_no_id_or_no_words_is_refused() {
    let mut project = ProjectHoldingALamp::new();
    for nameless in [
        an_agent_asked(" ", "Make it cozy"),
        an_agent_asked("r1", ""),
    ] {
        let operation = project.on_the_comp(CompGraphOperation::set_node_input_value_of(
            &project.the_lamp(),
            "brightness".to_owned(),
            None,
            Some(json!(2.0)),
        ));
        assert!(matches!(
            project.repository.apply_project_operations(
                &nameless,
                None,
                Vec::new(),
                vec![operation],
                ProjectTransactionLineage::NewEdit,
            ),
            Err(ProjectRepositoryRefusal::RequestWithoutAnIdOrWords)
        ));
    }
}
