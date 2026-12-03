// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use serde_json::json;
use streamlib::sdk::descriptors::{PinDeclaration, PinGroupDescriptor, PinType, PortDescriptor};

use super::*;

fn a_float_port(name: &str) -> PortDescriptor {
    PortDescriptor::new(
        name,
        name,
        true,
        PinDeclaration::exactly(PinType::Float { exact_size: None }),
    )
}

/// A group whose element holds the input `layer` and the output `echo`.
fn the_layers_group() -> PinGroupDescriptor {
    PinGroupDescriptor::new(
        "layers",
        "",
        vec![a_float_port("layer")],
        vec![a_float_port("echo")],
    )
}

fn an_end(node: Uuid, port: &str) -> StreamGraphDocumentLinkEnd {
    StreamGraphDocumentLinkEnd {
        node,
        port: port.to_owned(),
        member: None,
    }
}

fn a_link_into(source: Uuid, mixer: Uuid, port: &str) -> StreamGraphDocumentLink {
    StreamGraphDocumentLink {
        source: an_end(source, "value"),
        target: an_end(mixer, port),
    }
}

/// A mixer holding three layers, layers 0 and 2 wired from `first` and `third`, layer 1 unwired,
/// layer 2's echo wired into `listener`, holding `values`.
struct AMixer {
    document: StreamGraphDocument,
    mixer: Uuid,
    first: Uuid,
    third: Uuid,
    listener: Uuid,
}

fn a_mixer_holding(values: serde_json::Value) -> AMixer {
    let [mixer, first, third, listener] = std::array::from_fn(|_| Uuid::new_v4());
    let document = StreamGraphDocument::from_value(json!({
        "asset": Uuid::new_v4(),
        "nodes": [
            { "id": mixer, "name": "mixer", "type": "fixture:Mixer", "input_values": values },
            { "id": first, "name": "first", "type": "fixture:Source" },
            { "id": third, "name": "third", "type": "fixture:Source" },
            { "id": listener, "name": "listener", "type": "fixture:Sink" },
        ],
        "links": [
            { "source": { "node": first, "port": "value" },
              "target": { "node": mixer, "port": "layers.0.layer" } },
            { "source": { "node": third, "port": "value" },
              "target": { "node": mixer, "port": "layers.2.layer" } },
            { "source": { "node": mixer, "port": "layers.2.echo" },
              "target": { "node": listener, "port": "value" } },
        ],
    }))
    .unwrap();
    AMixer {
        document,
        mixer,
        first,
        third,
        listener,
    }
}

impl AMixer {
    fn steps_of(&self, edit: PinGroupEdit) -> Result<Vec<AnEditStep>, String> {
        let node = self.document.node(self.mixer).unwrap();
        the_steps_of_the_edit(&self.document, &node, &the_layers_group(), edit)
            .map_err(|refusal| format!("{refusal:?}"))
    }

    fn set(&self, input: &str, value: Option<serde_json::Value>) -> AnEditStep {
        AnEditStep::SetInputValue {
            node: self.mixer,
            input: input.to_owned(),
            value,
        }
    }
}

/// Mental-revert: with the count left unset, the derived count stays at the last linked
/// element, and the added one never shows.
#[test]
fn an_add_sets_the_count_one_past_the_elements_held() {
    let mixer = a_mixer_holding(json!({}));

    assert_eq!(
        mixer.steps_of(PinGroupEdit::Add).unwrap(),
        vec![mixer.set("layers", Some(json!(4)))]
    );
}

/// Mental-revert: without the later element's links and values moved down, element 2 stays
/// wired past the count and the count can't shrink.
#[test]
fn a_remove_moves_each_later_elements_links_and_values_down_then_shrinks_the_count() {
    let mixer =
        a_mixer_holding(json!({ "layers": 3, "layers.1.layer": 0.5, "layers.2.layer": 0.25 }));

    let steps = mixer.steps_of(PinGroupEdit::Remove { element: 1 }).unwrap();

    assert_eq!(
        steps,
        vec![
            AnEditStep::Disconnect(a_link_into(mixer.third, mixer.mixer, "layers.2.layer")),
            AnEditStep::Disconnect(StreamGraphDocumentLink {
                source: an_end(mixer.mixer, "layers.2.echo"),
                target: an_end(mixer.listener, "value"),
            }),
            mixer.set("layers.1.layer", Some(json!(0.25))),
            mixer.set("layers.2.layer", None),
            AnEditStep::Connect(a_link_into(mixer.third, mixer.mixer, "layers.1.layer")),
            AnEditStep::Connect(StreamGraphDocumentLink {
                source: an_end(mixer.mixer, "layers.1.echo"),
                target: an_end(mixer.listener, "value"),
            }),
            mixer.set("layers", Some(json!(2))),
        ]
    );
}

/// Mental-revert: with a copy's output links copied too, the listener's one input is linked
/// twice; with its values not copied, the copy reads its defaults.
#[test]
fn a_duplicate_copies_the_values_and_the_links_into_the_element_but_none_out_of_it() {
    let mixer = a_mixer_holding(json!({ "layers.2.layer": 0.25 }));

    let steps = mixer
        .steps_of(PinGroupEdit::Duplicate { element: 2 })
        .unwrap();

    assert_eq!(
        steps,
        vec![
            mixer.set("layers", Some(json!(4))),
            mixer.set("layers.3.layer", Some(json!(0.25))),
            AnEditStep::Connect(a_link_into(mixer.third, mixer.mixer, "layers.3.layer")),
        ]
    );
}

/// Mental-revert: without the elements between shifting, the moved element lands on one that
/// is already wired.
#[test]
fn a_move_shifts_each_element_between_to_make_room() {
    let mixer = a_mixer_holding(json!({ "layers": 3 }));

    let steps = mixer
        .steps_of(PinGroupEdit::Move { element: 2, to: 0 })
        .unwrap();

    assert_eq!(
        steps,
        vec![
            AnEditStep::Disconnect(a_link_into(mixer.first, mixer.mixer, "layers.0.layer")),
            AnEditStep::Disconnect(a_link_into(mixer.third, mixer.mixer, "layers.2.layer")),
            AnEditStep::Disconnect(StreamGraphDocumentLink {
                source: an_end(mixer.mixer, "layers.2.echo"),
                target: an_end(mixer.listener, "value"),
            }),
            AnEditStep::Connect(a_link_into(mixer.third, mixer.mixer, "layers.0.layer")),
            AnEditStep::Connect(StreamGraphDocumentLink {
                source: an_end(mixer.mixer, "layers.0.echo"),
                target: an_end(mixer.listener, "value"),
            }),
            AnEditStep::Connect(a_link_into(mixer.first, mixer.mixer, "layers.1.layer")),
        ]
    );
}

#[test]
fn an_element_past_the_last_is_refused_naming_the_group() {
    let mixer = a_mixer_holding(json!({}));

    for edit in [
        PinGroupEdit::Remove { element: 3 },
        PinGroupEdit::Duplicate { element: 3 },
        PinGroupEdit::Move { element: 0, to: 3 },
    ] {
        let refusal = mixer.steps_of(edit).unwrap_err();
        assert!(refusal.contains("holds 3 elements"), "{refusal}");
    }
}

#[test]
fn a_group_holding_the_most_elements_refuses_another() {
    let mixer = a_mixer_holding(json!({ "layers": PIN_GROUP_MOST_SLOTS }));

    let refusal = mixer.steps_of(PinGroupEdit::Add).unwrap_err();

    assert!(
        refusal.contains("already holds the most elements"),
        "{refusal}"
    );
}
