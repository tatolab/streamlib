// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use streamlib::sdk::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::RemoteEventsAsked;
use super::allowance_of_requests::{AllowanceOfRequests, ConnectionsByMachine};
use crate::external_controls_of_this_runtime::{
    ExternalControlsOfThisRuntime, WhereExternalControlsAreKept,
};

const ON: RemoteEventsAsked = RemoteEventsAsked {
    port: None,
    from_other_machines: None,
    replace_token: false,
};

fn controls_kept_at(kept_at: Option<PathBuf>) -> Arc<ExternalControlsOfThisRuntime> {
    let kept_at = WhereExternalControlsAreKept {
        remote_events: kept_at,
        ..Default::default()
    };
    ExternalControlsOfThisRuntime::new(kept_at, CancellationToken::new())
}

/// A port no program listens on.
async fn a_free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .await
        .and_then(|listener| listener.local_addr())
        .expect("a loopback port binds")
        .port()
}

/// The status a request is answered with.
async fn status_of(port: u16, request_line: &str, token: Option<&str>) -> u16 {
    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the port is listened on");
    let authorization = token.map_or_else(String::new, |token| {
        format!("Authorization: Bearer {token}\r\n")
    });
    stream
        .write_all(
            format!(
                "{request_line} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\
                 {authorization}\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("the request is sent");
    let mut answer = String::new();
    stream
        .read_to_string(&mut answer)
        .await
        .expect("the answer is read to its end");
    answer
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse().ok())
        .unwrap_or_else(|| panic!("{answer:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_opens_its_own_project_until_it_is_replaced_or_events_are_turned_off() {
    let external_controls = controls_kept_at(None);
    let port = a_free_port().await;
    let (one, other) = (Uuid::new_v4(), Uuid::new_v4());
    assert!(!external_controls.remote_events_of(one).await.taking);
    TcpStream::connect(("127.0.0.1", port))
        .await
        .expect_err("nothing listens before it is turned on");

    let on_at_the_port = RemoteEventsAsked {
        port: Some(port),
        ..ON
    };
    let set = async |project, asked| {
        external_controls
            .turn_remote_events_on(project, PathBuf::new(), asked)
            .await
            .expect("it is changed")
    };
    let turn_off = async |project| {
        external_controls
            .turn_remote_events_off(project)
            .await
            .expect("it is turned off")
    };
    let turned_on = set(one, on_at_the_port).await;
    assert!(turned_on.remote_events.taking && !turned_on.remote_events.from_other_machines);
    let token = turned_on.token.expect("a project taking events has one");
    let goal = "POST /events/goal";
    assert_eq!(status_of(port, goal, None).await, 401);
    assert_eq!(status_of(port, goal, Some("wrong")).await, 401);
    assert_eq!(status_of(port, goal, Some(&token)).await, 409, "not open");
    for nothing_else in ["GET /events/goal", "GET /", "POST /control/ws"] {
        let status = status_of(port, nothing_else, Some(&token)).await;
        assert!(matches!(status, 404 | 405), "{nothing_else}: {status}");
    }

    let of_the_other = set(other, ON).await.token.expect("it has one too");
    assert_ne!(token, of_the_other);
    assert_eq!(set(one, ON).await.token.as_ref(), Some(&token));

    let replaced = set(
        one,
        RemoteEventsAsked {
            replace_token: true,
            ..ON
        },
    )
    .await
    .token
    .expect("it still has one");
    assert_eq!(status_of(port, goal, Some(&token)).await, 401);
    assert_eq!(status_of(port, goal, Some(&replaced)).await, 409);

    assert_eq!(turn_off(one).await.token, None);
    assert_eq!(status_of(port, goal, Some(&replaced)).await, 401);
    assert_eq!(status_of(port, goal, Some(&of_the_other)).await, 409);

    let mut half_sent = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("the other project still takes events");
    half_sent
        .write_all(b"POST /events/goal HTTP/1.1\r\n")
        .await
        .expect("half a request is sent");
    let let_in_others = RemoteEventsAsked {
        from_other_machines: Some(true),
        ..ON
    };
    assert!(
        set(other, let_in_others)
            .await
            .remote_events
            .from_other_machines
    );
    let turned_off = turn_off(other).await.remote_events;
    assert!(
        !turned_off.from_other_machines,
        "the next project turned on is not reached from other machines unasked"
    );
    TcpStream::connect(("127.0.0.1", port))
        .await
        .expect_err("nothing listens once no project takes events");
    let ended = tokio::time::timeout(Duration::from_secs(2), half_sent.read(&mut [0; 1]))
        .await
        .expect("a connection open then is ended at once");
    assert!(matches!(ended, Ok(0) | Err(_)), "{ended:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_sent_too_many_events_refuses_the_rest() {
    let external_controls = controls_kept_at(None);
    let port = a_free_port().await;
    let token = external_controls
        .turn_remote_events_on(
            Uuid::new_v4(),
            PathBuf::new(),
            RemoteEventsAsked {
                port: Some(port),
                ..ON
            },
        )
        .await
        .expect("a free port is listened on")
        .token
        .expect("a project taking events has one");
    {
        let remote_events = external_controls.remote_events.lock().await;
        let mut projects = remote_events.projects_taking_events.lock();
        let (_, allowance) = projects.the_project_of(&token).expect("it takes events");
        // Used up at a time to come, so none of it refills while the request is on its way.
        let to_come = Instant::now() + Duration::from_secs(60);
        while allowance.takes_one(to_come) {}
    }
    assert_eq!(
        status_of(port, "POST /events/goal", Some(&token)).await,
        429
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn turning_events_off_again_keeps_it_once_the_file_is_written_to() {
    let folder = a_temporary_directory_at_owner_only_mode().expect("a temporary folder");
    let kept_at = folder.path().join("remote-events.json");
    let project = Uuid::new_v4();
    let external_controls = controls_kept_at(Some(kept_at.clone()));
    let port = Some(a_free_port().await);
    external_controls
        .turn_remote_events_on(project, PathBuf::new(), RemoteEventsAsked { port, ..ON })
        .await
        .expect("it is turned on");
    let as_it_was = std::fs::read(&kept_at).expect("it is kept");
    std::fs::remove_file(&kept_at).expect("the file is moved away");
    let in_its_place = a_temporary_directory_at_owner_only_mode()
        .expect("a second temporary folder")
        .keep();
    std::fs::rename(in_its_place, &kept_at).expect("a folder takes its place");
    external_controls
        .turn_remote_events_off(project)
        .await
        .map(|_| ())
        .expect_err("a folder is written to as no file is");
    assert!(!external_controls.remote_events_of(project).await.taking);

    std::fs::remove_dir(&kept_at).expect("the folder is taken away");
    std::fs::write(&kept_at, as_it_was).expect("the file is put back");
    external_controls
        .turn_remote_events_off(project)
        .await
        .expect("it is turned off and kept");
    let started_again = controls_kept_at(Some(kept_at));
    assert!(!started_again.remote_events_of(project).await.taking);
}

#[test]
fn an_allowance_is_used_up_and_refills_with_time() {
    let began = Instant::now();
    let mut allowance = AllowanceOfRequests::of(2, began);
    let taken = [0, 0, 0, 500, 500, 9_000, 9_000, 9_000]
        .map(|milliseconds| allowance.takes_one(began + Duration::from_millis(milliseconds)));
    assert_eq!(
        taken,
        [true, true, false, true, false, true, true, false],
        "never more than a second's worth at once"
    );
}

#[test]
fn a_machine_that_opens_too_many_connections_keeps_no_other_out() {
    let now = Instant::now();
    let machine = |last: u8| IpAddr::V4(Ipv4Addr::new(192, 168, 1, last));
    let mut connections = ConnectionsByMachine::default();
    let taken = (0..50)
        .filter(|_| connections.takes_one_from(machine(1), now))
        .count();
    assert_eq!(taken, 16);
    assert!(connections.takes_one_from(machine(2), now));
    connections.one_closed(machine(1));
    assert!(connections.takes_one_from(machine(1), now));
    assert!(!connections.takes_one_from(machine(1), now));
}

#[tokio::test(flavor = "multi_thread")]
async fn events_stay_as_they_were_left_when_the_runtime_starts_again() {
    let state = a_temporary_directory_at_owner_only_mode().expect("a temporary folder");
    let kept_at = state.path().join("remote-events.json");
    let project = Uuid::new_v4();
    let port = a_free_port().await;
    let token = {
        let before = controls_kept_at(Some(kept_at.clone()));
        before
            .turn_remote_events_on(
                project,
                PathBuf::new(),
                RemoteEventsAsked {
                    port: Some(port),
                    ..ON
                },
            )
            .await
            .expect("a free port is listened on")
            .token
            .expect("a project taking events has one")
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&kept_at)
            .expect("the file is there")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "its owner alone reads the tokens");
    }
    let after = controls_kept_at(Some(kept_at.clone()));
    // The run before lets go of its port as its task ends.
    loop {
        after.take_remote_events_as_it_was_left().await;
        let left = after.remote_events_of(project).await;
        assert!(left.taking);
        if left.not_taking_because.is_none() {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(
        status_of(port, "POST /events/goal", Some(&token)).await,
        409
    );

    std::fs::write(&kept_at, "not json").expect("the file is written");
    let unreadable = controls_kept_at(Some(kept_at));
    assert!(!unreadable.remote_events_of(project).await.taking);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_port_another_program_holds_is_refused_and_events_are_left_as_they_were() {
    let held = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port binds");
    let held_port = held
        .local_addr()
        .expect("a bound listener has an address")
        .port();
    let external_controls = controls_kept_at(None);
    let project = Uuid::new_v4();
    let port = a_free_port().await;
    let on_at = |port| RemoteEventsAsked {
        port: Some(port),
        ..ON
    };
    let token = external_controls
        .turn_remote_events_on(project, PathBuf::new(), on_at(port))
        .await
        .expect("a free port is listened on")
        .token
        .expect("a project taking events has one");
    let refused = external_controls
        .turn_remote_events_on(project, PathBuf::new(), on_at(held_port))
        .await
        .expect_err("another program holds the port");
    assert!(
        refused.to_string().contains(&held_port.to_string()),
        "{refused}"
    );
    assert_eq!(external_controls.remote_events_of(project).await.port, port);
    assert_eq!(
        status_of(port, "POST /events/goal", Some(&token)).await,
        409
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_turned_off_while_its_port_is_held_stays_off_when_the_runtime_starts_again() {
    let state = a_temporary_directory_at_owner_only_mode().expect("a temporary folder");
    let kept_at = state.path().join("remote-events.json");
    let (gone, other) = (Uuid::new_v4(), Uuid::new_v4());
    let gone_from = PathBuf::from("/a project that is gone");
    let port = a_free_port().await;
    {
        let before = controls_kept_at(Some(kept_at.clone()));
        for (project, directory) in [(gone, gone_from.clone()), (other, PathBuf::new())] {
            let asked = RemoteEventsAsked {
                port: Some(port),
                ..ON
            };
            before
                .turn_remote_events_on(project, directory, asked)
                .await
                .expect("a free port is listened on");
        }
    }
    let _held = loop {
        // The run before lets go of its port as its task ends.
        if let Ok(held) = TcpListener::bind(("127.0.0.1", port)).await {
            break held;
        }
        tokio::task::yield_now().await;
    };
    let now = controls_kept_at(Some(kept_at.clone()));
    now.take_remote_events_as_it_was_left().await;
    let found = now.the_project_of_remote_events_at(&gone_from).await;
    assert_eq!(found, Some(gone));
    now.turn_remote_events_off(gone)
        .await
        .expect("another project's port keeps none on");
    let of_the_other = now.remote_events_of(other).await;
    assert!(of_the_other.taking && of_the_other.not_taking_because.is_some());

    let after = controls_kept_at(Some(kept_at));
    assert!(!after.remote_events_of(gone).await.taking);
    assert!(after.remote_events_of(other).await.taking);
}
