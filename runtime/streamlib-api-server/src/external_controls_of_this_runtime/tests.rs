// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::time::Duration;

use streamlib_external_control_devices::ExternalControlMove;
use streamlib_runtime_client_contract::local_api_wire_contract::{
    ExternalControl, MidiControlMessageKind,
};
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;

use super::control_learned::{ControlsBeingLearned, ControlsHeardSinceALearnBegan};
use super::{ExternalControlsOfThisRuntime, OscListeningAsked, WhereExternalControlsAreKept};

fn a_midi_move(message: MidiControlMessageKind, number: u8, sent: u8) -> ExternalControlMove {
    ExternalControlMove {
        control: ExternalControl::Midi {
            device: Some("a controller".to_owned()),
            channel: 1,
            message,
            number: Some(number),
        },
        position: f64::from(sent) / 127.0,
        is_a_press_with_no_release: message == MidiControlMessageKind::ProgramChange,
        source: None,
    }
}

/// The number of the control a learn answers after `moves`, and whether it acted as a button.
fn learned_from(moves: &[ExternalControlMove]) -> Option<(u8, bool)> {
    let mut heard = ControlsHeardSinceALearnBegan::default();
    moves.iter().find_map(|moved| {
        let learned = heard.the_control_learned_from(moved)?;
        match learned.control {
            Some(ExternalControl::Midi {
                number: Some(number),
                ..
            }) => Some((number, learned.acted_as_a_button)),
            other => panic!("learned {other:?}"),
        }
    })
}

#[tokio::test]
async fn a_learn_for_a_project_hears_its_own_events_and_every_midi_control() {
    let learns = Arc::new(ControlsBeingLearned::default());
    let (one, other) = (Uuid::new_v4(), Uuid::new_v4());
    let goal = ExternalControlMove {
        control: ExternalControl::Event {
            name: "goal".to_owned(),
        },
        position: 1.0,
        is_a_press_with_no_release: true,
        source: None,
    };
    let mut for_one = learns.learn_one(Some(one));
    assert!(learns.is_one_waiting_in(one) && !learns.is_one_waiting_in(other));
    learns.take_a_move(&goal, Some(other));
    assert_eq!(learns.how_many(), 1, "another project's event is not its");
    learns.take_a_move(&goal, Some(one));
    let learned = for_one.learned().await.expect("its own event is learned");
    assert_eq!(learned.control, Some(goal.control.clone()));

    let _for_one_again = learns.learn_one(Some(one));
    let _for_any = learns.learn_one(None);
    learns.take_a_move(&goal, Some(other));
    assert_eq!(learns.how_many(), 1, "one that names no project hears each");
    learns.take_a_move(&a_midi_move(MidiControlMessageKind::Note, 1, 127), None);
    assert_eq!(learns.how_many(), 0);
}

#[test]
fn a_learn_answers_the_knob_turned_and_not_one_that_trembles() {
    use MidiControlMessageKind::ControlChange;
    let trembles = |sent| a_midi_move(ControlChange, 7, sent);
    let turned = |sent| a_midi_move(ControlChange, 1, sent);
    assert_eq!(
        learned_from(&[trembles(63), trembles(64), trembles(63), trembles(65)]),
        None
    );
    assert_eq!(
        learned_from(&[
            trembles(63),
            turned(10),
            trembles(64),
            turned(12),
            turned(13)
        ]),
        Some((1, false))
    );
}

#[test]
fn a_learn_answers_a_press_at_once_and_never_a_release() {
    use MidiControlMessageKind::{ControlChange, Note, ProgramChange};
    assert_eq!(learned_from(&[a_midi_move(Note, 36, 1)]), Some((36, true)));
    assert_eq!(
        learned_from(&[a_midi_move(Note, 36, 0), a_midi_move(Note, 40, 90)]),
        Some((40, true))
    );
    assert_eq!(
        learned_from(&[a_midi_move(ProgramChange, 5, 127)]),
        Some((5, true))
    );
    assert_eq!(
        learned_from(&[a_midi_move(ControlChange, 64, 127)]),
        Some((64, true))
    );
    assert_eq!(
        learned_from(&[
            a_midi_move(ControlChange, 64, 0),
            a_midi_move(ControlChange, 64, 127)
        ]),
        Some((64, true))
    );
}

#[test]
fn a_learn_answers_the_keys_pressed_together_or_a_modifier_let_go_alone() {
    let key = |code: &str, shift, position| ExternalControlMove {
        control: ExternalControl::Key {
            code: code.to_owned(),
            ctrl: false,
            shift,
            alt: false,
            meta: false,
        },
        position,
        is_a_press_with_no_release: false,
        source: None,
    };
    let learned_from = |moves: &[ExternalControlMove]| {
        let mut heard = ControlsHeardSinceALearnBegan::default();
        moves
            .iter()
            .find_map(|moved| heard.the_control_learned_from(moved))
            .and_then(|learned| learned.control)
    };
    let shift_pressed = key("ShiftLeft", true, 1.0);
    let w_pressed = key("KeyW", true, 1.0);
    let shift_let_go = key("ShiftLeft", false, 0.0);
    assert_eq!(
        learned_from(&[
            key("Enter", false, 0.0),
            shift_pressed.clone(),
            w_pressed.clone()
        ]),
        Some(w_pressed.control)
    );
    assert_eq!(
        learned_from(&[shift_pressed, shift_let_go.clone()]),
        Some(shift_let_go.control)
    );
}

fn osc_kept_at(path: std::path::PathBuf) -> WhereExternalControlsAreKept {
    WhereExternalControlsAreKept {
        osc_listening: Some(path),
        ..Default::default()
    }
}

fn turned_on_at(port: u16) -> OscListeningAsked {
    OscListeningAsked {
        listening: true,
        port: Some(port),
        from_other_machines: None,
    }
}

/// A port no program listens on.
async fn a_free_port() -> u16 {
    UdpSocket::bind("127.0.0.1:0")
        .await
        .and_then(|socket| socket.local_addr())
        .expect("a loopback port binds")
        .port()
}

async fn send_an_osc_fader_at(position: f32, port: u16) {
    let mut packet = b"/fader/1\0\0\0\0,f\0\0".to_vec();
    packet.extend(position.to_be_bytes());
    UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("a loopback port binds")
        .send_to(&packet, ("127.0.0.1", port))
        .await
        .expect("a loopback datagram is sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_osc_fader_is_learned_once_osc_is_turned_on() {
    let external_controls =
        ExternalControlsOfThisRuntime::new(Default::default(), CancellationToken::new());
    assert!(!external_controls.osc_listening().await.listening);
    let port = a_free_port().await;
    let osc = external_controls
        .set_osc_listening(turned_on_at(port))
        .await
        .expect("a free port is listened on");
    assert!(osc.listening && !osc.from_other_machines);

    let learns = Arc::clone(&external_controls);
    let learning =
        tokio::spawn(async move { learns.learn_a_control(None, Duration::from_secs(30)).await });
    while external_controls
        .moves_heard
        .controls_being_learned
        .how_many()
        == 0
    {
        tokio::task::yield_now().await;
    }
    send_an_osc_fader_at(0.25, port).await;
    send_an_osc_fader_at(0.5, port).await;
    let learned = learning.await.expect("the learn does not panic");
    assert_eq!(
        learned.control,
        Some(ExternalControl::Osc {
            address: "/fader/1".to_owned(),
            argument: 0
        })
    );
    assert_eq!(
        (learned.acted_as_a_button, learned.sent),
        (false, Some(0.5))
    );
    assert_eq!(
        external_controls
            .moves_heard
            .controls_being_learned
            .how_many(),
        0
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_learn_answers_no_control_when_its_time_is_up_or_the_runtime_stops() {
    let stopping = CancellationToken::new();
    let external_controls =
        ExternalControlsOfThisRuntime::new(Default::default(), stopping.clone());
    external_controls
        .set_osc_listening(turned_on_at(a_free_port().await))
        .await
        .expect("a free port is listened on");
    let learned = external_controls
        .learn_a_control(None, Duration::from_millis(1))
        .await;
    assert_eq!(learned.control, None);
    assert_eq!(
        external_controls
            .moves_heard
            .controls_being_learned
            .how_many(),
        0
    );

    stopping.cancel();
    let learned = external_controls
        .learn_a_control(None, Duration::from_secs(600))
        .await;
    assert_eq!(learned.control, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn osc_stays_as_it_was_left_when_the_runtime_starts_again() {
    let state = a_temporary_directory_at_owner_only_mode().expect("a temporary folder");
    let kept_at = state.path().join("osc-listening.json");
    let port = a_free_port().await;
    {
        let before = ExternalControlsOfThisRuntime::new(
            osc_kept_at(kept_at.clone()),
            CancellationToken::new(),
        );
        before
            .set_osc_listening(turned_on_at(port))
            .await
            .expect("a free port is listened on");
        before
            .osc
            .lock()
            .await
            .change_to(
                OscListeningAsked {
                    listening: true,
                    port: None,
                    from_other_machines: None,
                },
                &before,
            )
            .await
            .expect("the port it holds itself is listened on again");
    }
    let after =
        ExternalControlsOfThisRuntime::new(osc_kept_at(kept_at.clone()), CancellationToken::new());
    // The run before lets go of its port as its task ends.
    let osc = loop {
        after.listen_for_osc_as_it_was_left().await;
        let osc = after.osc_listening().await;
        if osc.not_listening_because.is_none() {
            break osc;
        }
        tokio::task::yield_now().await;
    };
    assert_eq!((osc.listening, osc.port), (true, port));

    std::fs::write(&kept_at, "not json").expect("the file is written");
    let unreadable =
        ExternalControlsOfThisRuntime::new(osc_kept_at(kept_at), CancellationToken::new());
    assert!(!unreadable.osc_listening().await.listening);
}

#[tokio::test(flavor = "multi_thread")]
async fn osc_heard_again_once_its_port_is_free_no_longer_says_why_it_was_not() {
    let state = a_temporary_directory_at_owner_only_mode().expect("a temporary folder");
    let kept_at = state.path().join("osc-listening.json");
    let port = a_free_port().await;
    let before =
        ExternalControlsOfThisRuntime::new(osc_kept_at(kept_at.clone()), CancellationToken::new());
    before
        .set_osc_listening(turned_on_at(port))
        .await
        .expect("a free port is listened on");
    let after = ExternalControlsOfThisRuntime::new(osc_kept_at(kept_at), CancellationToken::new());
    after.listen_for_osc_as_it_was_left().await;
    assert!(after.osc_listening().await.not_listening_because.is_some());

    before
        .set_osc_listening(OscListeningAsked {
            listening: false,
            port: None,
            from_other_machines: None,
        })
        .await
        .expect("it is turned off");
    after.listen_for_osc_as_it_was_left().await;
    let osc = after.osc_listening().await;
    assert_eq!((osc.listening, osc.not_listening_because), (true, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_another_program_holds_is_refused_and_osc_is_left_as_it_was() {
    let held = UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("a loopback port binds");
    let held_port = held
        .local_addr()
        .expect("a bound socket has an address")
        .port();
    let external_controls =
        ExternalControlsOfThisRuntime::new(Default::default(), CancellationToken::new());
    let port = a_free_port().await;
    let as_it_was = external_controls
        .set_osc_listening(turned_on_at(port))
        .await
        .expect("a free port is listened on");

    let refused = external_controls
        .set_osc_listening(turned_on_at(held_port))
        .await
        .expect_err("another socket holds the port");
    assert!(
        refused.to_string().contains(&held_port.to_string()),
        "{refused}"
    );
    assert_eq!(external_controls.osc_listening().await, as_it_was);
    assert!(external_controls.osc.lock().await.is_listening());
}
