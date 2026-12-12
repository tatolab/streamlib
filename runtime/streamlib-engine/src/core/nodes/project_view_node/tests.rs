// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::path::PathBuf;

use serde_json::json;
use streamlib_project_repository::{
    ProjectBringingAView, ProjectViewFolderRead, read_tatolab_view_manifest,
};

use super::*;

fn a_view_read_from(view_type: &str, manifest_json: JsonValue) -> ProjectViewFolderRead {
    ProjectViewFolderRead {
        view_type: view_type.to_string(),
        view: view_type.parse().ok(),
        view_folder_name: view_type
            .rsplit_once(':')
            .map_or(view_type, |(_, view_folder_name)| view_folder_name)
            .to_string(),
        brought_by: ProjectBringingAView {
            project: uuid::Uuid::nil(),
            project_name: "acme-dj".to_string(),
            import_folder: None,
        },
        folder: PathBuf::from("/acme-dj/views/deck"),
        manifest: read_tatolab_view_manifest(&manifest_json),
        manifest_as_written: Some(manifest_json),
    }
}

fn the_deck_manifest() -> JsonValue {
    json!({
        "contract": "1.1", "title": "DJ Deck", "description": "Two turntables and a crossfader.",
        "entry": "index.html", "placement": "node",
        "inputs": [{ "name": "waveform", "pin_type": { "type": "audio" }, "description": "What plays." }],
        "outputs": [{ "name": "crossfader", "pin_type": { "type": "tensor" }, "range": [-1, 1],
                      "description": "Left to right." }],
        "settings": { "type": "object",
                      "properties": { "bpm": { "type": "number", "default": 120 } } }
    })
}

/// A view's settings are ordinary inputs of its node, declared as every other node's inputs
/// are, each holding its default: one of the pin type its schema states takes a wire or a value,
/// and a free-form one, of no pin type, is handed to its node, taking any value.
///
/// Mental-revert: describing the settings by a config schema leaves them out of the node's
/// inputs, so a value set on one never reaches the running view.
#[test]
fn each_setting_a_view_declares_is_an_input_of_its_node_taking_a_wire_or_a_value() {
    let mut manifest = the_deck_manifest();
    manifest["settings"]["properties"]["fit"] =
        json!({ "type": "string", "enum": ["fit", "actual_size"], "default": "fit" });
    manifest["settings"]["properties"]["curve"] = json!({ "type": "object", "default": {} });
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from("acme-dj:deck", manifest))
        .expect("a node view that opens is a node type");

    let bpm = descriptor
        .inputs
        .iter()
        .find(|input| input.name == "bpm")
        .expect("the setting is an input");
    assert_eq!(bpm.input_mode, Some(NodeInputMode::WireOrValue));
    assert_eq!(bpm.pin_default, Some(json!(120)));
    assert_eq!(
        bpm.pin_declaration.as_ref().map(|pin| pin.pin_type.clone()),
        Some(DeclaredPinType::Is {
            pin_type: PinType::Float { exact_size: None }
        })
    );
    let fit = descriptor
        .inputs
        .iter()
        .find(|input| input.name == "fit")
        .expect("the setting is an input");
    assert_eq!(
        fit.pin_declaration.as_ref().map(|pin| pin.pin_type.clone()),
        Some(DeclaredPinType::Is {
            pin_type: PinType::Menu {
                option_names: vec!["fit".into(), "actual_size".into()]
            }
        })
    );
    assert_eq!(fit.delivery_profile.as_deref(), Some("newest"));
    let curve = descriptor
        .inputs
        .iter()
        .find(|input| input.name == "curve")
        .expect("the setting is an input");
    assert_eq!(curve.pin_declaration, None);
    assert_eq!(curve.input_mode, Some(NodeInputMode::HandedToItsNode));
    assert_eq!(curve.pin_default, Some(json!({})));
}

#[test]
fn a_node_view_is_a_node_type_of_its_declared_ports_description_and_settings() {
    let descriptor =
        the_node_type_of_a_project_view(&a_view_read_from("acme-dj:deck", the_deck_manifest()))
            .expect("a node view that opens is a node type");

    assert_eq!(descriptor.node_class_import_path.as_str(), "acme-dj:deck");
    assert_eq!(descriptor.node_class_short_name.as_str(), "DJ Deck");
    assert_eq!(descriptor.description, "Two turntables and a crossfader.");
    let ports = |ports: &[PortDescriptor]| -> Vec<(String, String, Option<DeclaredPinType>, bool)> {
        ports
            .iter()
            .map(|port| {
                (
                    port.name.clone(),
                    port.description.clone(),
                    port.pin_declaration
                        .as_ref()
                        .map(|pin| pin.pin_type.clone()),
                    port.required,
                )
            })
            .collect()
    };
    assert_eq!(
        ports(&descriptor.inputs),
        [
            (
                "waveform".to_string(),
                "What plays.".to_string(),
                Some(DeclaredPinType::Is {
                    pin_type: PinType::Audio {}
                }),
                false
            ),
            (
                "bpm".to_string(),
                String::new(),
                Some(DeclaredPinType::Is {
                    pin_type: PinType::Float { exact_size: None }
                }),
                false
            ),
            (
                "crossfader".to_string(),
                "Left to right.".to_string(),
                Some(DeclaredPinType::Is {
                    pin_type: PinType::Tensor {}
                }),
                false
            )
        ]
    );
    assert_eq!(
        descriptor.inputs[0].delivery_profile.as_deref(),
        Some("newest"),
        "a link into a view node's input is wired as a channel, which takes a delivery profile"
    );
    assert_eq!(
        descriptor.inputs[0].input_mode, None,
        "a declared input takes a wire"
    );
    assert_eq!(
        ports(&descriptor.outputs),
        [(
            "crossfader".to_string(),
            "Left to right.".to_string(),
            Some(DeclaredPinType::Is {
                pin_type: PinType::Tensor {}
            }),
            false
        )]
    );
}

#[test]
fn each_output_a_panel_writes_is_a_value_publishing_its_same_named_setting_read_each_run() {
    let descriptor = crate::core::nodes::node_instance_factory::the_node_type_as_registered(
        the_node_type_of_a_project_view(&a_view_read_from("acme-dj:deck", the_deck_manifest()))
            .expect("a node view that opens is a node type"),
    )
    .expect("an output takes the name of the setting whose value it publishes")
    .descriptor;
    let [_waveform, _bpm, setting] = descriptor.inputs.as_slice() else {
        panic!("the deck takes its declared input, its setting and one input of its output's name");
    };

    assert_eq!(
        (setting.name.as_str(), setting.description.as_str()),
        ("crossfader", "Left to right.")
    );
    assert_eq!(
        setting.pin_declaration.as_ref().map(|pin| &pin.pin_type),
        Some(&DeclaredPinType::Is {
            pin_type: PinType::Tensor {}
        })
    );
    assert_eq!(
        setting.input_mode,
        Some(NodeInputMode::HandedToItsNode),
        "the input is a setting read each run"
    );
    assert_eq!(
        setting.lifetime,
        NodeValueLifetime::Reset,
        "what a panel writes is live data, which no close keeps"
    );
    assert!(
        descriptor.outputs[0].flows_as_a_value(),
        "the output keeps its last message for a reader that connects later"
    );
}

#[test]
fn a_view_that_does_not_open_or_is_placed_in_an_area_is_no_node_type_and_says_why() {
    let mut no_title = the_deck_manifest();
    no_title.as_object_mut().unwrap().remove("title");
    let refusal = the_node_type_of_a_project_view(&a_view_read_from("acme-dj:deck", no_title))
        .expect_err("a view that does not open is no type");
    assert!(
        refusal.contains("`acme-dj:deck` does not open") && refusal.contains("title"),
        "{refusal}"
    );

    let mut in_an_area = the_deck_manifest();
    in_an_area["placement"] = json!("area");
    in_an_area.as_object_mut().unwrap().remove("inputs");
    in_an_area.as_object_mut().unwrap().remove("outputs");
    let refusal = the_node_type_of_a_project_view(&a_view_read_from("acme-dj:meter", in_an_area))
        .expect_err("an area view has no node");
    assert!(refusal.contains("placed in an area"), "{refusal}");
}

#[test]
fn an_image_or_packets_output_has_no_input_of_its_name_and_is_no_value() {
    let mut manifest = the_deck_manifest();
    manifest["outputs"] = json!([
        { "name": "preview", "pin_type": { "type": "texture" } },
        { "name": "crossfader", "pin_type": { "type": "tensor" } }
    ]);
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from("acme-dj:deck", manifest))
        .expect("a node view that opens is a node type");

    assert_eq!(
        descriptor
            .inputs
            .iter()
            .map(|port| port.name.as_str())
            .collect::<Vec<_>>(),
        ["waveform", "bpm", "crossfader"],
        "no panel writes an Image output, so it has no input of its name"
    );
    assert!(!descriptor.outputs[0].flows_as_a_value());
    assert!(descriptor.outputs[1].flows_as_a_value());
}

/// A view node handed a value one of its outputs does not carry makes no message of any other
/// output first: its refusal is that output's, and no output's value or next block moves. The
/// live set refuses such a value before it reaches the node; this holds for any delivery that
/// does not.
///
/// Mental-revert: writing each output as its message is made reaches `beat`, the first, and is
/// refused for the node holding no output writer, before `fader` is ever looked at.
fn the_monitor_manifest() -> JsonValue {
    json!({
        "contract": "1.1", "title": "Monitor", "entry": "index.html", "placement": "node",
        "inputs": [{ "name": "picture", "pin_type": { "type": "texture" } },
                   { "name": "gain", "pin_type": { "type": "float" } }],
        "outputs": [{ "name": "caption", "pin_type": { "type": "string" } }]
    })
}

#[test]
fn a_port_of_a_view_is_exactly_the_pin_type_it_names() {
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from(
        "acme-dj:monitor",
        the_monitor_manifest(),
    ))
    .expect("a node view that opens is a node type");
    let pins =
        |ports: &[PortDescriptor]| -> Vec<(String, Option<DeclaredPinType>, Option<PinFlow>)> {
            ports
                .iter()
                .map(|port| {
                    (
                        port.name.clone(),
                        port.pin_declaration
                            .as_ref()
                            .map(|pin| pin.pin_type.clone()),
                        port.pin_declaration.as_ref().map(|pin| pin.flow),
                    )
                })
                .collect()
        };
    let string = || DeclaredPinType::Is {
        pin_type: PinType::String {},
    };
    assert_eq!(
        pins(&descriptor.inputs),
        [
            (
                "picture".to_string(),
                Some(DeclaredPinType::Is {
                    pin_type: PinType::Texture {
                        pixel_formats: vec![]
                    }
                }),
                Some(PinFlow::Stream),
            ),
            (
                "gain".to_string(),
                Some(DeclaredPinType::Is {
                    pin_type: PinType::Float { exact_size: None }
                }),
                Some(PinFlow::Value),
            ),
            ("caption".to_string(), Some(string()), Some(PinFlow::Value)),
        ]
    );
    assert_eq!(
        pins(&descriptor.outputs),
        [("caption".to_string(), Some(string()), Some(PinFlow::Value))]
    );
}

#[test]
fn a_value_a_panel_writes_onto_a_typed_output_is_packed_as_its_pin_type() {
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from(
        "acme-dj:monitor",
        the_monitor_manifest(),
    ))
    .expect("a node view that opens is a node type");
    let node = GraphNode::new(
        descriptor.node_class_import_path.clone(),
        None,
        "monitor",
        json!({}).as_object().cloned().unwrap_or_default(),
        descriptor
            .inputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
        descriptor
            .outputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
    );
    let monitor = ValueSourceNode::for_the_node(&node, descriptor);

    let caption = json!("Encore");
    let message = monitor
        .the_message_to_publish("caption", &caption)
        .expect("a String output carries a string");

    let packed = pack_pin_value(&PinType::String {}, &caption, 0).expect("a string packs");
    assert_eq!(message.payload, packed.payload);
    assert!(
        monitor
            .the_message_to_publish("caption", &json!({ "track": "drop" }))
            .is_err(),
        "a String output carries no record"
    );
}

#[test]
fn a_view_node_handed_a_value_one_output_does_not_carry_makes_no_message_of_any() {
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from(
        "acme-dj:board",
        json!({
            "contract": "1.1", "title": "Board", "entry": "index.html", "placement": "node",
            "outputs": [{ "name": "beat", "pin_type": { "type": "audio" } },
                        { "name": "cue", "pin_type": { "type": "string" } },
                        { "name": "fader", "pin_type": { "type": "tensor" } }]
        }),
    ))
    .expect("a node view that opens is a node type");
    let node = GraphNode::new(
        descriptor.node_class_import_path.clone(),
        None,
        "board",
        json!({}).as_object().cloned().unwrap_or_default(),
        descriptor
            .inputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
        descriptor
            .outputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
    );
    let mut board = ValueSourceNode::for_the_node(&node, descriptor);
    let set_live = ["beat", "cue", "fader"].map(String::from);
    let mut input_values = serde_json::Map::new();
    input_values.insert(
        "beat".into(),
        json!({ "samples": [[0.0, 0.0, 0.0]], "sample_rate": 48000 }),
    );
    input_values.insert("cue".into(), json!("drop"));
    input_values.insert("fader".into(), json!([[1], [2, 3]]));

    let refusal = board
        .publish_each_input_value_on_its_output(&input_values, &set_live)
        .expect_err("a ragged list is no Array value");

    assert!(
        refusal
            .to_string()
            .contains("output `fader` of node `board` carries Tensor"),
        "{refusal}"
    );
    assert!(board.current_value_of_each_output.is_empty());
    assert!(board.next_start_sample_of_each_channels_output.is_empty());
}

/// A record of named numbers a panel writes onto an output of a bundle of numbers is one Records
/// map of its members.
///
/// Mental-revert: packing the bundle as `{"value": ...}`, as a String travels, hands the node a
/// map of one entry in which it finds no `yaw`.
#[test]
fn a_record_a_panel_writes_onto_a_bundle_output_is_one_records_map_of_its_members() {
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from(
        "acme-dj:stage",
        json!({
            "contract": "1.1", "title": "Stage", "entry": "index.html", "placement": "node",
            "outputs": [{ "name": "camera", "pin_type": { "type": "bundle", "members": [
                { "name": "burst", "member_type": { "type": "float" } },
                { "name": "yaw", "member_type": { "type": "float" } },
            ] } }]
        }),
    ))
    .expect("a node view of a bundle of numbers is a node type");
    let node = GraphNode::new(
        descriptor.node_class_import_path.clone(),
        None,
        "stage",
        json!({}).as_object().cloned().unwrap_or_default(),
        descriptor
            .inputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
        descriptor
            .outputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
    );
    let stage = ValueSourceNode::for_the_node(&node, descriptor);

    let camera = json!({ "burst": 2.0, "yaw": 0.25 });
    let message = stage
        .the_message_to_publish("camera", &camera)
        .expect("a bundle of numbers carries the record");

    assert_eq!(
        message.payload_descriptor.known_kind().ok(),
        Some(streamlib_ipc_types::DataChannelPayloadDescriptorKind::RecordsMessage)
    );
    let read_back: JsonValue =
        rmp_serde::from_slice(&message.payload).expect("a Records message is a msgpack map");
    assert_eq!(read_back, camera);
    assert!(
        stage
            .the_message_to_publish("camera", &json!({ "yaw": "left" }))
            .is_err(),
        "a bundle of numbers carries no text"
    );
}

/// Taking what waits on a view node's inputs returns while an unlinked setting is read as its
/// value, as every run of a view node in a playing project does, so its thread hears Stop.
///
/// Mental-revert: reading each input until nothing answers never returns on the setting, which
/// answers every read with its value, and the view node's thread spins until Stop abandons it.
#[test]
fn a_view_node_takes_what_waits_and_returns_while_a_setting_reads_as_its_value() {
    let descriptor =
        the_node_type_of_a_project_view(&a_view_read_from("acme-dj:deck", the_deck_manifest()))
            .expect("a node view that opens is a node type");
    let node = GraphNode::new(
        descriptor.node_class_import_path.clone(),
        None,
        "deck",
        serde_json::Map::new(),
        descriptor
            .inputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
        descriptor
            .outputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
    );
    let mut deck = ValueSourceNode::for_the_node(&node, descriptor);
    deck.set_iceoryx2_resources(
        None,
        Some(InputMailboxes::from_inner_arc(Arc::new(
            InputMailboxesInner::new(),
        ))),
    )
    .expect("the mailboxes are installed");
    deck.set_unlinked_input_values(json!({ "bpm": 128 }).as_object().unwrap())
        .expect("the setting is landed");
    assert!(
        deck.input_mailboxes
            .as_ref()
            .is_some_and(|mailboxes| mailboxes.has_port("bpm")),
        "the setting reads as its value while unlinked"
    );

    let (taken, taken_here) = std::sync::mpsc::channel();
    std::thread::spawn(move || taken.send(deck.take_every_waiting_input_message().is_ok()));
    assert_eq!(
        taken_here.recv_timeout(std::time::Duration::from_secs(5)),
        Ok(true),
        "taking what waits returns"
    );
}

/// A fire set on a view node's unlinked Trigger input is taken in one run, so nothing waits once
/// the run returns and the node's reactive loop sleeps until the next message.
///
/// Mental-revert: reading only the inputs a link feeds leaves the fire queued, and the loop runs
/// the node again and again while it waits.
#[test]
fn a_fire_on_an_unlinked_trigger_input_of_a_view_node_is_taken_in_one_run() {
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from(
        "acme-dj:cue",
        json!({
            "contract": "1.1", "title": "Cue", "entry": "index.html", "placement": "node",
            "inputs": [{ "name": "go", "pin_type": { "type": "trigger" } }]
        }),
    ))
    .expect("a node view that opens is a node type");
    let node = GraphNode::new(
        descriptor.node_class_import_path.clone(),
        None,
        "cue",
        serde_json::Map::new(),
        descriptor
            .inputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
        descriptor
            .outputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
    );
    let mut cue = ValueSourceNode::for_the_node(&node, descriptor);
    let mailboxes = Arc::new(InputMailboxesInner::new());
    cue.set_iceoryx2_resources(
        None,
        Some(InputMailboxes::from_inner_arc(Arc::clone(&mailboxes))),
    )
    .expect("the mailboxes are installed");
    mailboxes
        .queue_a_trigger_fire_now("go")
        .expect("the fire is queued");
    mailboxes
        .queue_a_trigger_fire_now("go")
        .expect("the fire is queued");
    assert!(mailboxes.any_port_has_data(), "the fires wait");

    cue.take_every_waiting_input_message()
        .expect("what waits is taken");

    assert!(
        !mailboxes.any_port_has_data(),
        "nothing waits once the run returns"
    );
}

const ISLAND_READER_INPUT_PORT: &str = "function_node_island_input_l-level";

/// An island handing on unread the newest message a link from outside it brings, the way a Gate
/// left open does.
struct IslandHandingOnTheNewestMessageFromOutsideIt {
    reader_input_ports: Vec<String>,
    mailboxes_it_reads: std::sync::Weak<InputMailboxesInner>,
}

impl crate::iceoryx2::FunctionNodeIslandEvaluatedAtEachRead
    for IslandHandingOnTheNewestMessageFromOutsideIt
{
    fn evaluate_the_island_output_for_this_read(
        &self,
    ) -> Result<crate::iceoryx2::FunctionNodeIslandOutputForOneRead> {
        let mailboxes = self
            .mailboxes_it_reads
            .upgrade()
            .expect("the mailboxes live");
        let mut newest_message = None;
        while let Some(message) = mailboxes.read_raw(ISLAND_READER_INPUT_PORT)? {
            newest_message = Some(message);
        }
        Ok(crate::iceoryx2::FunctionNodeIslandOutputForOneRead {
            value: match newest_message {
                Some(message) => crate::iceoryx2::FunctionNodeIslandOutputValue::MessageHandedOnUnread(
                    crate::iceoryx2::MessageAFunctionNodeIslandHandsOnUnread::read_off_its_channel(
                        &message,
                    ),
                ),
                None => crate::iceoryx2::FunctionNodeIslandOutputValue::Nothing,
            },
            evaluated_at_ns: 0,
        })
    }

    fn the_first_function_node_it_runs_as_python(&self) -> Option<&str> {
        None
    }

    fn the_reader_input_ports_its_links_from_outside_it_arrive_at(&self) -> &[String] {
        &self.reader_input_ports
    }
}

/// A message a function node island feeding a view node's input hands on is taken in one run,
/// so nothing waits once the run returns and the node's reactive loop sleeps until the next one.
///
/// Mental-revert: reading only the inputs a link feeds leaves the message the island hands on
/// waiting, and the loop runs the node again and again while it waits.
#[test]
fn a_message_an_island_feeding_a_view_node_input_hands_on_is_taken_in_one_run() {
    let descriptor = the_node_type_of_a_project_view(&a_view_read_from(
        "acme-dj:meter",
        json!({
            "contract": "1.1", "title": "Meter", "entry": "index.html", "placement": "node",
            "inputs": [{ "name": "level", "pin_type": { "type": "string" } }]
        }),
    ))
    .expect("a node view that opens is a node type");
    let node = GraphNode::new(
        descriptor.node_class_import_path.clone(),
        None,
        "meter",
        serde_json::Map::new(),
        descriptor
            .inputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
        descriptor
            .outputs
            .iter()
            .map(crate::core::graph::PortInfo::from)
            .collect(),
    );
    let mut meter = ValueSourceNode::for_the_node(&node, descriptor);
    let mailboxes = Arc::new(InputMailboxesInner::new());
    meter
        .set_iceoryx2_resources(
            None,
            Some(InputMailboxes::from_inner_arc(Arc::clone(&mailboxes))),
        )
        .expect("the mailboxes are installed");
    mailboxes.add_port(
        ISLAND_READER_INPUT_PORT,
        8,
        crate::iceoryx2::ReadMode::ReadNextInOrder,
    );
    let link_from_outside_the_island =
        crate::iceoryx2::channel_sample_test_support::TestLinkIntoAnInputPort::bound_into(
            &mailboxes,
            ISLAND_READER_INPUT_PORT,
            16,
        );
    mailboxes.feed_an_input_port_from_a_function_node_island(
        "level",
        Arc::new(IslandHandingOnTheNewestMessageFromOutsideIt {
            reader_input_ports: vec![ISLAND_READER_INPUT_PORT.to_string()],
            mailboxes_it_reads: Arc::downgrade(&mailboxes),
        }),
    );
    link_from_outside_the_island.send(
        &crate::iceoryx2::channel_sample_test_support::TestChannelSample::carrying(0, b"loud"),
    );
    assert!(
        mailboxes.any_port_has_data(),
        "the message the island hands on waits"
    );

    meter
        .take_every_waiting_input_message()
        .expect("what waits is taken");

    assert!(
        !mailboxes.any_port_has_data(),
        "nothing waits once the run returns"
    );
}
