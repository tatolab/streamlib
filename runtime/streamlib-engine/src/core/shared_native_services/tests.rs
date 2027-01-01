// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::core::runtime::a_temporary_directory_for_a_test::a_temporary_directory_at_owner_only_mode;
use std::os::unix::fs::PermissionsExt;
use streamlib_runtime_client_contract::resolved_path::resolve_every_link_in;

#[test]
fn a_service_finds_the_vulkan_drivers_this_process_enumerates() {
    for vulkan_driver_variable in ["VK_ICD_FILENAMES", "VK_DRIVER_FILES", "VK_ADD_DRIVER_FILES"] {
        assert!(
            SHARED_NATIVE_SERVICE_INHERITED_ENVIRONMENT_VARIABLES.contains(&vulkan_driver_variable),
            "{vulkan_driver_variable} is not handed to a shared native service"
        );
    }
}

/// A shell script standing in for a service: it binds its socket through
/// Python and serves until `SIGTERM`.
fn a_stand_in_service_executable(directory: &Path) -> PathBuf {
    a_stand_in_service_executable_that_exits_on_sigterm_after(directory, 0.0)
}

fn a_stand_in_service_executable_that_exits_on_sigterm_after(
    directory: &Path,
    seconds_before_exiting: f64,
) -> PathBuf {
    let executable = directory.join("stand-in-service");
    std::fs::write(
        &executable,
        format!(
        "#!/usr/bin/env python3\n\
         import signal, socket, sys, os, time\n\
         listen = sys.argv[sys.argv.index('--listen-socket') + 1]\n\
         try:\n    os.unlink(listen)\nexcept FileNotFoundError:\n    pass\n\
         server = socket.socket(socket.AF_UNIX)\n\
         server.bind(listen)\n\
         server.listen(8)\n\
         signal.signal(signal.SIGTERM, lambda *_: (time.sleep({seconds_before_exiting}), sys.exit(0)))\n\
         while True:\n    server.accept()[0].close()\n",
        ),
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    resolve_every_link_in(executable).unwrap()
}

fn services_offering_the_stand_in(
    directory: &Path,
    grace_after_the_last_lease: Duration,
) -> Arc<SharedNativeServicesOfTheEngine> {
    let services = SharedNativeServicesOfTheEngine::with_timings(
        directory.join("services"),
        grace_after_the_last_lease,
        SHARED_NATIVE_SERVICE_FIRST_READINESS_BUDGET,
    );
    services
        .offer(SharedNativeServiceOffer {
            service_name: "stand-in".to_string(),
            executable: a_stand_in_service_executable(directory),
            state_directory: directory.join("state"),
            most_leases_per_process: None,
        })
        .unwrap();
    services
}

impl SharedNativeServicesOfTheEngine {
    /// A lease nothing gives up on.
    fn lease(self: &Arc<Self>, service_name: &str) -> Result<SharedNativeServiceLease> {
        self.lease_unless_no_longer_wanted(service_name, &AtomicBool::new(false))
    }
}

fn wait_until(budget: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + budget;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}

#[test]
fn the_first_lease_starts_the_service_and_returns_once_it_accepts() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = services_offering_the_stand_in(directory.path(), Duration::from_secs(60));
    let lease = services.lease("stand-in").unwrap();
    assert_eq!(lease.state(), SharedNativeServiceState::Running);
    assert!(UnixStream::connect(lease.endpoint_socket_path()).is_ok());
    assert!(directory.path().join("state").is_dir());
    services.stop_every_service();
}

#[test]
fn a_second_lease_shares_the_running_service() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = services_offering_the_stand_in(directory.path(), Duration::from_secs(60));
    let first = services.lease("stand-in").unwrap();
    let process_id =
        std::fs::read_to_string(directory.path().join("services/stand-in.pid")).unwrap();
    let second = services.lease("stand-in").unwrap();
    assert_eq!(first.endpoint_socket_path(), second.endpoint_socket_path());
    assert_eq!(
        std::fs::read_to_string(directory.path().join("services/stand-in.pid")).unwrap(),
        process_id
    );
    services.stop_every_service();
}

#[test]
fn the_service_stops_a_grace_after_its_last_lease_unless_leased_again() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = services_offering_the_stand_in(directory.path(), Duration::from_millis(300));
    let pidfile = directory.path().join("services/stand-in.pid");
    let endpoint_socket = directory.path().join("services/stand-in.sock");

    drop(services.lease("stand-in").unwrap());
    let leased_again = services.lease("stand-in").unwrap();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        services.state_of("stand-in"),
        SharedNativeServiceState::Running
    );
    assert!(pidfile.is_file());

    drop(leased_again);
    assert!(wait_until(Duration::from_secs(15), || {
        services.state_of("stand-in") == SharedNativeServiceState::Stopped
    }));
    assert!(!pidfile.exists());
    assert!(wait_until(Duration::from_secs(5), || !endpoint_socket.exists()));
}

#[test]
fn a_lease_taken_while_the_service_starts_again_returns_once_it_accepts() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = services_offering_the_stand_in(directory.path(), Duration::from_secs(60));
    let first = services.lease("stand-in").unwrap();
    let process_id: i32 = std::fs::read_to_string(directory.path().join("services/stand-in.pid"))
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    // SAFETY: the pid names the stand-in this test's supervisor started.
    unsafe { libc::kill(process_id, libc::SIGKILL) };
    assert!(wait_until(Duration::from_secs(10), || {
        first.state() == SharedNativeServiceState::StartingAgain
    }));

    let leased_while_starting_again = services.lease("stand-in").unwrap();

    assert_eq!(
        leased_while_starting_again.state(),
        SharedNativeServiceState::Running
    );
    assert!(UnixStream::connect(leased_while_starting_again.endpoint_socket_path()).is_ok());
    services.stop_every_service();
}

#[test]
fn a_lease_taken_while_the_unleased_service_stops_starts_it_once_it_has_stopped() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = SharedNativeServicesOfTheEngine::with_timings(
        directory.path().join("services"),
        Duration::from_millis(100),
        SHARED_NATIVE_SERVICE_FIRST_READINESS_BUDGET,
    );
    services
        .offer(SharedNativeServiceOffer {
            service_name: "stand-in".to_string(),
            executable: a_stand_in_service_executable_that_exits_on_sigterm_after(
                directory.path(),
                1.0,
            ),
            state_directory: directory.path().join("state"),
            most_leases_per_process: None,
        })
        .unwrap();
    drop(services.lease("stand-in").unwrap());
    assert!(wait_until(Duration::from_secs(10), || {
        services
            .lock_services()
            .get("stand-in")
            .is_some_and(|service| service.previous_supervisor_is_stopping)
    }));

    let leased_while_stopping = services.lease("stand-in").unwrap();

    assert_eq!(
        leased_while_stopping.state(),
        SharedNativeServiceState::Running
    );
    assert!(UnixStream::connect(leased_while_stopping.endpoint_socket_path()).is_ok());
    services.stop_every_service();
}

#[test]
fn leases_past_the_most_per_process_go_to_a_further_process_with_its_own_state() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = SharedNativeServicesOfTheEngine::with_timings(
        directory.path().join("services"),
        Duration::from_secs(60),
        SHARED_NATIVE_SERVICE_FIRST_READINESS_BUDGET,
    );
    services
        .offer(SharedNativeServiceOffer {
            service_name: "stand-in".to_string(),
            executable: a_stand_in_service_executable(directory.path()),
            state_directory: directory.path().join("state"),
            most_leases_per_process: Some(2),
        })
        .unwrap();
    let leases: Vec<SharedNativeServiceLease> = (0..4)
        .map(|_| services.lease("stand-in").unwrap())
        .collect();
    let endpoint_of = |lease: &SharedNativeServiceLease| {
        lease
            .endpoint_socket_path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(
        leases.iter().map(endpoint_of).collect::<Vec<_>>(),
        [
            "stand-in.sock",
            "stand-in.sock",
            "stand-in-2.sock",
            "stand-in-2.sock"
        ]
    );
    for lease in &leases {
        assert_eq!(lease.state(), SharedNativeServiceState::Running);
        assert!(UnixStream::connect(lease.endpoint_socket_path()).is_ok());
    }
    assert!(directory.path().join("state").is_dir());
    assert!(directory.path().join("state-2").is_dir());
    assert_ne!(
        std::fs::read_to_string(directory.path().join("services/stand-in.pid")).unwrap(),
        std::fs::read_to_string(directory.path().join("services/stand-in-2.pid")).unwrap(),
    );

    let mut leases = leases.into_iter();
    drop(leases.next());
    let fifth = services.lease("stand-in").unwrap();
    assert_eq!(
        endpoint_of(&fifth),
        "stand-in.sock",
        "a new lease goes to the process holding the fewest"
    );
    services.stop_every_service();
}

#[test]
fn a_service_that_was_not_offered_or_offered_twice_is_refused_by_name() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = services_offering_the_stand_in(directory.path(), Duration::from_secs(60));
    let refusal = services.lease("browser-host").unwrap_err().to_string();
    assert!(
        refusal.contains("no shared native service named browser-host"),
        "{refusal}"
    );
    let refusal = services
        .offer(SharedNativeServiceOffer {
            service_name: "stand-in".to_string(),
            executable: PathBuf::from("/elsewhere"),
            state_directory: PathBuf::from("/elsewhere-state"),
            most_leases_per_process: None,
        })
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("already offered"), "{refusal}");
}

#[test]
fn a_lease_given_up_waits_for_neither_a_starting_nor_a_stopping_service() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let services = SharedNativeServicesOfTheEngine::in_directory(directory.path().join("s"));
    for service_name in ["starting", "stopping"] {
        services
            .offer(SharedNativeServiceOffer {
                service_name: service_name.to_string(),
                executable: directory.path().join("no-such-executable"),
                state_directory: directory.path().join("state"),
                most_leases_per_process: None,
            })
            .unwrap();
    }
    services
        .lock_services()
        .get_mut("stopping")
        .unwrap()
        .previous_supervisor_is_stopping = true;
    for service_name in ["starting", "stopping"] {
        let no_longer_wanted = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let waiting = scope
                .spawn(|| services.lease_unless_no_longer_wanted(service_name, &no_longer_wanted));
            // A lease on the starting service is counted as its wait
            // begins; one behind a stopping service is counted only after
            // that wait, so it is given time to begin.
            if service_name == "starting" {
                let deadline = Instant::now() + Duration::from_secs(10);
                while services.lock_services()[service_name].leases_held == 0 {
                    assert!(Instant::now() < deadline, "no lease waits");
                    std::thread::sleep(Duration::from_millis(5));
                }
            } else {
                std::thread::sleep(Duration::from_millis(300));
            }
            assert!(!waiting.is_finished(), "{service_name}");
            let given_up_at = Instant::now();
            no_longer_wanted.store(true, Ordering::Release);
            services.wake_every_waiting_lease();
            let refusal = waiting.join().unwrap().unwrap_err().to_string();
            assert!(refusal.contains("was given up"), "{refusal}");
            assert!(
                given_up_at.elapsed() < Duration::from_secs(5),
                "{service_name}"
            );
        });
        assert_eq!(services.lock_services()[service_name].leases_held, 0);
    }
    services.stop_every_service();
}

#[test]
fn a_lease_on_a_service_that_never_accepts_is_refused_after_its_budget() {
    let directory = a_temporary_directory_at_owner_only_mode().unwrap();
    let readiness_budget = Duration::from_secs(2);
    let services = SharedNativeServicesOfTheEngine::with_timings(
        directory.path().join("services"),
        Duration::from_secs(60),
        readiness_budget,
    );
    services
        .offer(SharedNativeServiceOffer {
            service_name: "missing".to_string(),
            executable: directory.path().join("no-such-executable"),
            state_directory: directory.path().join("state"),
            most_leases_per_process: None,
        })
        .unwrap();
    // The supervisor keeps trying a service that ships with the runtime,
    // so the lease is refused by its readiness budget.
    let started = Instant::now();
    let refusal = services.lease("missing").unwrap_err().to_string();
    assert!(refusal.contains("did not accept within"), "{refusal}");
    assert!(started.elapsed() >= readiness_budget);
    services.stop_every_service();
}
