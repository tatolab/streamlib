// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Native services the runtime runs once for the whole machine and lends to
//! its nodes: the browser host every `BrowserSource` opens its tabs in.
//!
//! The runtime's host offers a service by name, executable and state
//! directory. The first lease on it starts it under one
//! [`SupervisedChildProcess`]; it is kept running while any lease is held,
//! and stopped a grace after the last is given back, so a project that reloads
//! keeps the same service.
//!
//! Launch contract: a service is started as
//! `<executable> --listen-socket <socket> --state-directory <directory>`, with
//! an environment holding only the variables of this process that a native
//! child needs, and is ready once a connect on the socket succeeds. `SIGTERM`
//! asks it to end. On Windows the socket is a named pipe, and a service is
//! ended without being asked.

use std::collections::BTreeMap;
use std::ffi::OsString;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use crate::core::error::{Error, Result};
use crate::core::supervised_child_process::{
    SupervisedChildProcess, SupervisedChildProcessEvent, SupervisedChildProcessLaunch,
};
use streamlib_runtime_client_contract::process_umask_kept_from_iceoryx2_listener_binds::create_directory_and_its_missing_parents_at_the_process_umask;

pub use streamlib_runtime_client_contract::shared_native_service_command_line::{
    SHARED_NATIVE_SERVICE_LISTEN_SOCKET_SWITCH, SHARED_NATIVE_SERVICE_STATE_DIRECTORY_SWITCH,
};

/// How long a service is kept running after its last lease is given back.
pub const SHARED_NATIVE_SERVICE_GRACE_AFTER_THE_LAST_LEASE: Duration = Duration::from_secs(30);

/// How long a stopped service has to end on `SIGTERM` before it is killed.
/// None on Windows, which has no signal to ask it by.
const SHARED_NATIVE_SERVICE_GRACE_AFTER_SIGTERM: Duration = if cfg!(windows) {
    Duration::ZERO
} else {
    Duration::from_secs(10)
};

/// How long the first lease waits for a starting service to accept.
const SHARED_NATIVE_SERVICE_FIRST_READINESS_BUDGET: Duration = Duration::from_secs(30);

/// The variables of this process a native service is started with: what a
/// display, an audio server, the system's own libraries and the Vulkan
/// drivers this process enumerates are found by.
#[cfg(unix)]
const SHARED_NATIVE_SERVICE_INHERITED_ENVIRONMENT_VARIABLES: &[&str] = &[
    "HOME",
    "USER",
    "LANG",
    "LC_ALL",
    "PATH",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "PULSE_SERVER",
    "DBUS_SESSION_BUS_ADDRESS",
    "RUST_LOG",
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "VK_ADD_DRIVER_FILES",
];

/// The variables of this process a native service is started with: what
/// Windows' own libraries, a GPU driver's shader cache and the Vulkan drivers
/// this process enumerates are found by.
#[cfg(windows)]
const SHARED_NATIVE_SERVICE_INHERITED_ENVIRONMENT_VARIABLES: &[&str] = &[
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATH",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERNAME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "RUST_LOG",
    "VK_ICD_FILENAMES",
    "VK_DRIVER_FILES",
    "VK_ADD_DRIVER_FILES",
];

/// A native service the runtime's host offers its nodes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedNativeServiceOffer {
    /// The name a node leases it by.
    pub service_name: String,
    /// The executable, from the runtime unit.
    pub executable: PathBuf,
    /// Where it keeps what outlives it, such as each project's browser profile.
    pub state_directory: PathBuf,
    /// The most leases one process of the service takes before a lease
    /// starts another process of it; `None` runs one process for every
    /// lease.
    pub most_leases_per_process: Option<usize>,
}

/// Whether a shared native service is there to connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedNativeServiceState {
    /// Started, and not yet accepting.
    Starting,
    /// Accepting connections.
    Running,
    /// It ended, and starts again after a backoff.
    StartingAgain,
    /// It is not started again, and why.
    Failed(String),
    /// No lease holds it, and it is not running.
    Stopped,
}

/// The services the runtime's host offered, and the running ones.
pub(crate) struct SharedNativeServicesOfTheEngine {
    services_directory: PathBuf,
    /// Every endpoint pipe's path but for the service's name, which no other
    /// process guesses.
    #[cfg(windows)]
    endpoint_pipe_path_prefix: PathBuf,
    services_by_name: Mutex<BTreeMap<String, OneSharedNativeService>>,
    state_changed: Condvar,
    grace_after_the_last_lease: Duration,
    first_readiness_budget: Duration,
}

struct OneSharedNativeService {
    offer: SharedNativeServiceOffer,
    leases_held: usize,
    state: SharedNativeServiceState,
    supervisor: Option<SupervisedChildProcess>,
    /// Set while a supervisor taken out of the record is stopping, so a lease
    /// waits for it before starting a successor on the same pidfile.
    previous_supervisor_is_stopping: bool,
    /// Bumped by each start, so a stopped supervisor's last events are not
    /// taken for its successor's.
    supervisor_generation: u64,
    /// Bumped by each lease, so a grace stop scheduled before it does nothing.
    lease_generation: u64,
    /// The offered service this record is a further process of, when it is
    /// one.
    further_process_of: Option<String>,
}

/// One lease on a shared native service; dropping it gives it back.
pub(crate) struct SharedNativeServiceLease {
    services: Weak<SharedNativeServicesOfTheEngine>,
    service_name: String,
    endpoint_socket_path: PathBuf,
}

impl SharedNativeServicesOfTheEngine {
    /// None offered yet; each service's socket and pidfile go in
    /// `services_directory`.
    pub(crate) fn in_directory(services_directory: PathBuf) -> Arc<Self> {
        Self::with_timings(
            services_directory,
            SHARED_NATIVE_SERVICE_GRACE_AFTER_THE_LAST_LEASE,
            SHARED_NATIVE_SERVICE_FIRST_READINESS_BUDGET,
        )
    }

    fn with_timings(
        services_directory: PathBuf,
        grace_after_the_last_lease: Duration,
        first_readiness_budget: Duration,
    ) -> Arc<Self> {
        Arc::new(Self {
            services_directory,
            #[cfg(windows)]
            endpoint_pipe_path_prefix:
                streamlib_runtime_client_contract::windows_named_pipe_stream::a_pipe_path_no_other_process_guesses(
                    "tatolab-service",
                ),
            services_by_name: Mutex::new(BTreeMap::new()),
            state_changed: Condvar::new(),
            grace_after_the_last_lease,
            first_readiness_budget,
        })
    }

    /// Offer `offer` to every node, refusing a second offer of one name.
    pub(crate) fn offer(&self, offer: SharedNativeServiceOffer) -> Result<()> {
        let mut services_by_name = self.lock_services();
        if let Some(offered) = services_by_name.get(&offer.service_name) {
            return Err(Error::Runtime(format!(
                "the shared native service {} is already offered from {}, so {} was refused",
                offer.service_name,
                offered.offer.executable.display(),
                offer.executable.display()
            )));
        }
        services_by_name.insert(
            offer.service_name.clone(),
            OneSharedNativeService {
                offer,
                leases_held: 0,
                state: SharedNativeServiceState::Stopped,
                supervisor: None,
                previous_supervisor_is_stopping: false,
                supervisor_generation: 0,
                lease_generation: 0,
                further_process_of: None,
            },
        );
        Ok(())
    }

    /// The process of `service_name` a new lease goes to: the one holding the
    /// fewest leases while it holds fewer than the offer's most per process,
    /// or else a further process of it, recorded here and started by the
    /// lease. A service offered with no most leases per process is its own
    /// one process.
    fn the_process_a_new_lease_of_the_service_goes_to(&self, service_name: &str) -> String {
        let mut services_by_name = self.lock_services();
        let Some(most_leases_per_process) = services_by_name
            .get(service_name)
            .and_then(|service| service.offer.most_leases_per_process)
        else {
            return service_name.to_string();
        };
        let processes_of_the_service = || {
            services_by_name.iter().filter(|(process_name, process)| {
                process_name.as_str() == service_name
                    || process.further_process_of.as_deref() == Some(service_name)
            })
        };
        if let Some((process_name, _)) = processes_of_the_service()
            .filter(|(_, process)| {
                process.leases_held < most_leases_per_process
                    && !matches!(process.state, SharedNativeServiceState::Failed(_))
            })
            .min_by_key(|(_, process)| process.leases_held)
        {
            return process_name.clone();
        }
        let process_number = (2..)
            .find(|process_number| {
                !services_by_name.contains_key(&further_process_name(service_name, *process_number))
            })
            .unwrap_or(2);
        let process_name = further_process_name(service_name, process_number);
        let Some(offered) = services_by_name.get(service_name) else {
            return service_name.to_string();
        };
        let further_offer = SharedNativeServiceOffer {
            service_name: process_name.clone(),
            executable: offered.offer.executable.clone(),
            state_directory: further_process_state_directory(
                &offered.offer.state_directory,
                process_number,
            ),
            most_leases_per_process: None,
        };
        tracing::info!(
            "every process of the shared native service {service_name} holds \
             {most_leases_per_process} leases, so {process_name} is started for the next"
        );
        services_by_name.insert(
            process_name.clone(),
            OneSharedNativeService {
                offer: further_offer,
                leases_held: 0,
                state: SharedNativeServiceState::Stopped,
                supervisor: None,
                previous_supervisor_is_stopping: false,
                supervisor_generation: 0,
                lease_generation: 0,
                further_process_of: Some(service_name.to_string()),
            },
        );
        process_name
    }

    /// The socket `service_name` listens on.
    #[cfg(unix)]
    pub(crate) fn endpoint_socket_path_of(&self, service_name: &str) -> PathBuf {
        self.services_directory.join(format!("{service_name}.sock"))
    }

    /// The named pipe `service_name` listens on.
    #[cfg(windows)]
    pub(crate) fn endpoint_socket_path_of(&self, service_name: &str) -> PathBuf {
        let mut endpoint = self.endpoint_pipe_path_prefix.clone().into_os_string();
        endpoint.push(format!("-{service_name}"));
        endpoint.into()
    }

    fn pidfile_path_of(&self, service_name: &str) -> PathBuf {
        self.services_directory.join(format!("{service_name}.pid"))
    }

    /// Lease `service_name` on the process of it a new lease goes to,
    /// starting that process when no lease holds it, and wait for a process
    /// starting, for the first time or again, to accept.
    /// Refused as soon as `no_longer_wanted` is set and
    /// [`Self::wake_every_waiting_lease`] called.
    pub(crate) fn lease_unless_no_longer_wanted(
        self: &Arc<Self>,
        service_name: &str,
        no_longer_wanted: &AtomicBool,
    ) -> Result<SharedNativeServiceLease> {
        let process_name = self.the_process_a_new_lease_of_the_service_goes_to(service_name);
        self.lease_the_process(&process_name, no_longer_wanted)
    }

    /// Wake every lease waiting on a service, so each looks again at whether
    /// it is still wanted.
    pub(crate) fn wake_every_waiting_lease(&self) {
        // Taken so a lease between its look and its wait is not missed.
        let _services_by_name = self.lock_services();
        self.state_changed.notify_all();
    }

    fn lease_the_process(
        self: &Arc<Self>,
        service_name: &str,
        no_longer_wanted: &AtomicBool,
    ) -> Result<SharedNativeServiceLease> {
        let readiness_deadline = Instant::now() + self.first_readiness_budget;
        let mut services_by_name = self.lock_services();
        loop {
            if no_longer_wanted.load(Ordering::Acquire) {
                return Err(the_lease_is_no_longer_wanted(service_name));
            }
            let service = services_by_name.get(service_name).ok_or_else(|| {
                Error::Runtime(format!(
                    "no shared native service named {service_name} is offered by this runtime's \
                     host"
                ))
            })?;
            if !service.previous_supervisor_is_stopping {
                break;
            }
            let now = Instant::now();
            if now >= readiness_deadline {
                return Err(Error::Runtime(format!(
                    "the shared native service {service_name} was still stopping after {:?}",
                    self.first_readiness_budget
                )));
            }
            services_by_name = self
                .state_changed
                .wait_timeout(services_by_name, readiness_deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        let Some(service) = services_by_name.get_mut(service_name) else {
            return Err(Error::Runtime(format!(
                "no shared native service named {service_name} is offered by this runtime's host"
            )));
        };
        if let SharedNativeServiceState::Failed(why) = &service.state {
            return Err(Error::Runtime(format!(
                "the shared native service {service_name} failed and is not started again: {why}"
            )));
        }
        service.leases_held += 1;
        service.lease_generation += 1;
        if service.supervisor.is_none() {
            service.supervisor_generation += 1;
            match self.start_the_service(&service.offer, service.supervisor_generation) {
                Ok(supervisor) => {
                    service.supervisor = Some(supervisor);
                    service.state = SharedNativeServiceState::Starting;
                }
                Err(failure) => {
                    service.leases_held -= 1;
                    return Err(failure);
                }
            }
        }
        let lease = SharedNativeServiceLease {
            services: Arc::downgrade(self),
            service_name: service_name.to_string(),
            endpoint_socket_path: self.endpoint_socket_path_of(service_name),
        };
        loop {
            if no_longer_wanted.load(Ordering::Acquire) {
                drop(services_by_name);
                drop(lease);
                return Err(the_lease_is_no_longer_wanted(service_name));
            }
            let state = services_by_name
                .get(service_name)
                .map(|service| service.state.clone());
            match state {
                Some(
                    SharedNativeServiceState::Starting | SharedNativeServiceState::StartingAgain,
                ) => {}
                Some(SharedNativeServiceState::Failed(why)) => {
                    drop(services_by_name);
                    drop(lease);
                    return Err(Error::Runtime(format!(
                        "the shared native service {service_name} failed as it started: {why}"
                    )));
                }
                _ => return Ok(lease),
            }
            let now = Instant::now();
            if now >= readiness_deadline {
                drop(services_by_name);
                drop(lease);
                return Err(Error::Runtime(format!(
                    "the shared native service {service_name} did not accept within {:?}",
                    self.first_readiness_budget
                )));
            }
            services_by_name = self
                .state_changed
                .wait_timeout(services_by_name, readiness_deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    /// Whether `service_name` is there to connect to.
    pub(crate) fn state_of(&self, service_name: &str) -> SharedNativeServiceState {
        self.lock_services()
            .get(service_name)
            .map_or(SharedNativeServiceState::Stopped, |service| {
                service.state.clone()
            })
    }

    /// Stop every running service, whatever leases it, as the engine shuts
    /// down.
    pub(crate) fn stop_every_service(&self) {
        let supervisors: Vec<(String, SupervisedChildProcess)> = self
            .lock_services()
            .iter_mut()
            .filter_map(|(service_name, service)| {
                let supervisor = service.supervisor.take()?;
                service.previous_supervisor_is_stopping = true;
                Some((service_name.clone(), supervisor))
            })
            .collect();
        for (service_name, supervisor) in supervisors {
            self.stop_the_service_and_remove_its_socket(&service_name, supervisor);
        }
    }

    fn stop_the_service_and_remove_its_socket(
        &self,
        service_name: &str,
        mut supervisor: SupervisedChildProcess,
    ) {
        supervisor.stop();
        let mut services_by_name = self.lock_services();
        let Some(service) = services_by_name.get_mut(service_name) else {
            return;
        };
        if service.supervisor.is_none() {
            remove_the_socket_of_a_stopped_service(
                service_name,
                &self.endpoint_socket_path_of(service_name),
            );
        }
        service.previous_supervisor_is_stopping = false;
        self.state_changed.notify_all();
    }

    fn start_the_service(
        self: &Arc<Self>,
        offer: &SharedNativeServiceOffer,
        supervisor_generation: u64,
    ) -> Result<SupervisedChildProcess> {
        for directory in [&self.services_directory, &offer.state_directory] {
            create_directory_and_its_missing_parents_at_the_process_umask(directory).map_err(
                |failure| {
                    Error::Runtime(format!(
                        "{} for the shared native service {} could not be created: {failure}",
                        directory.display(),
                        offer.service_name
                    ))
                },
            )?;
        }
        let endpoint_socket_path = self.endpoint_socket_path_of(&offer.service_name);
        let launch = SupervisedChildProcessLaunch {
            child_name_for_the_log: format!("the shared native service {}", offer.service_name),
            executable: offer.executable.clone(),
            arguments: vec![
                SHARED_NATIVE_SERVICE_LISTEN_SOCKET_SWITCH.into(),
                endpoint_socket_path.clone().into(),
                SHARED_NATIVE_SERVICE_STATE_DIRECTORY_SWITCH.into(),
                offer.state_directory.clone().into(),
            ],
            environment: the_environment_a_shared_native_service_inherits(),
            pidfile_path: self.pidfile_path_of(&offer.service_name),
            gives_up_at_the_crash_loop_limit: true,
            grace_after_sigterm: SHARED_NATIVE_SERVICE_GRACE_AFTER_SIGTERM,
        };
        let services = Arc::downgrade(self);
        let service_name = offer.service_name.clone();
        SupervisedChildProcess::start(
            launch,
            Box::new(move || a_connect_on_the_socket_succeeds(&endpoint_socket_path)),
            Box::new(move |event| {
                if let Some(services) = services.upgrade() {
                    services.record_what_became_of(&service_name, supervisor_generation, event);
                }
            }),
        )
        .map_err(|failure| {
            Error::Runtime(format!(
                "the supervisor of the shared native service {} did not start: {failure}",
                offer.service_name
            ))
        })
    }

    fn record_what_became_of(
        &self,
        service_name: &str,
        supervisor_generation: u64,
        event: SupervisedChildProcessEvent,
    ) {
        let mut services_by_name = self.lock_services();
        let Some(service) = services_by_name.get_mut(service_name) else {
            return;
        };
        if service.supervisor_generation != supervisor_generation {
            return;
        }
        service.state = match event {
            SupervisedChildProcessEvent::Started { .. } => match service.state {
                SharedNativeServiceState::Starting | SharedNativeServiceState::Stopped => {
                    SharedNativeServiceState::Starting
                }
                _ => SharedNativeServiceState::StartingAgain,
            },
            SupervisedChildProcessEvent::Ready => SharedNativeServiceState::Running,
            SupervisedChildProcessEvent::NotRunning { .. } => match service.state {
                SharedNativeServiceState::Starting => SharedNativeServiceState::Starting,
                _ => SharedNativeServiceState::StartingAgain,
            },
            SupervisedChildProcessEvent::GivenUp { why } => SharedNativeServiceState::Failed(why),
            SupervisedChildProcessEvent::Stopped => SharedNativeServiceState::Stopped,
        };
        drop(services_by_name);
        self.state_changed.notify_all();
    }

    fn give_back_one_lease_of(self: &Arc<Self>, service_name: &str) {
        let mut services_by_name = self.lock_services();
        let Some(service) = services_by_name.get_mut(service_name) else {
            return;
        };
        service.leases_held = service.leases_held.saturating_sub(1);
        if service.leases_held > 0 || service.supervisor.is_none() {
            return;
        }
        let lease_generation_at_the_last_release = service.lease_generation;
        drop(services_by_name);
        let services = Arc::downgrade(self);
        let service_name = service_name.to_string();
        let grace_after_the_last_lease = self.grace_after_the_last_lease;
        let scheduled = std::thread::Builder::new()
            .name("service-grace".to_string())
            .spawn(move || {
                std::thread::sleep(grace_after_the_last_lease);
                if let Some(services) = services.upgrade() {
                    services.stop_unless_leased_since(
                        &service_name,
                        lease_generation_at_the_last_release,
                    );
                }
            });
        if let Err(failure) = scheduled {
            tracing::warn!(
                "the stop of the unleased shared native service could not be scheduled, so it \
                 runs until the engine shuts down: {failure}"
            );
        }
    }

    fn stop_unless_leased_since(&self, service_name: &str, lease_generation: u64) {
        let supervisor = {
            let mut services_by_name = self.lock_services();
            let Some(service) = services_by_name.get_mut(service_name) else {
                return;
            };
            if service.leases_held > 0 || service.lease_generation != lease_generation {
                return;
            }
            let supervisor = service.supervisor.take();
            service.previous_supervisor_is_stopping = supervisor.is_some();
            supervisor
        };
        if let Some(supervisor) = supervisor {
            tracing::info!(
                "the shared native service {service_name} is stopped, no node having leased it \
                 for {:?}",
                self.grace_after_the_last_lease
            );
            self.stop_the_service_and_remove_its_socket(service_name, supervisor);
        }
    }

    fn lock_services(&self) -> MutexGuard<'_, BTreeMap<String, OneSharedNativeService>> {
        self.services_by_name
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl SharedNativeServiceLease {
    /// The socket the service accepts connections on.
    pub(crate) fn endpoint_socket_path(&self) -> &Path {
        &self.endpoint_socket_path
    }

    /// Whether the leased service is there to connect to.
    pub(crate) fn state(&self) -> SharedNativeServiceState {
        self.services
            .upgrade()
            .map_or(SharedNativeServiceState::Stopped, |services| {
                services.state_of(&self.service_name)
            })
    }
}

impl Drop for SharedNativeServiceLease {
    fn drop(&mut self) {
        if let Some(services) = self.services.upgrade() {
            services.give_back_one_lease_of(&self.service_name);
        }
    }
}

impl std::fmt::Debug for SharedNativeServiceLease {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SharedNativeServiceLease")
            .field("service_name", &self.service_name)
            .field("endpoint_socket_path", &self.endpoint_socket_path)
            .finish()
    }
}

fn the_environment_a_shared_native_service_inherits() -> Vec<(OsString, OsString)> {
    SHARED_NATIVE_SERVICE_INHERITED_ENVIRONMENT_VARIABLES
        .iter()
        .filter_map(|name| std::env::var_os(name).map(|value| ((*name).into(), value)))
        .collect()
}

fn the_lease_is_no_longer_wanted(service_name: &str) -> Error {
    Error::Runtime(format!(
        "the lease of the shared native service {service_name} was given up, the node asking \
         for it being stopped"
    ))
}

/// The name of the `process_number`th process of `service_name`.
fn further_process_name(service_name: &str, process_number: usize) -> String {
    format!("{service_name}-{process_number}")
}

/// Where the `process_number`th process of a service keeps its state: beside
/// the first's, since two processes of one service cannot share a state
/// directory.
fn further_process_state_directory(state_directory: &Path, process_number: usize) -> PathBuf {
    let mut directory_name = state_directory
        .file_name()
        .map(std::ffi::OsStr::to_os_string)
        .unwrap_or_default();
    directory_name.push(format!("-{process_number}"));
    state_directory.with_file_name(directory_name)
}

#[cfg(unix)]
fn a_connect_on_the_socket_succeeds(endpoint_socket_path: &Path) -> bool {
    UnixStream::connect(endpoint_socket_path).is_ok()
}

#[cfg(windows)]
fn a_connect_on_the_socket_succeeds(endpoint_pipe_path: &Path) -> bool {
    streamlib_runtime_client_contract::windows_named_pipe_stream::NamedPipeStream::connect(
        endpoint_pipe_path,
    )
    .is_ok()
}

#[cfg(unix)]
fn remove_the_socket_of_a_stopped_service(service_name: &str, endpoint_socket_path: &Path) {
    match std::fs::remove_file(endpoint_socket_path) {
        Ok(()) => {}
        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => {}
        Err(failure) => tracing::warn!(
            "the stopped shared native service {service_name}'s socket {} was not removed: \
             {failure}",
            endpoint_socket_path.display()
        ),
    }
}

/// A named pipe is gone with the last process that had it open.
#[cfg(windows)]
fn remove_the_socket_of_a_stopped_service(_service_name: &str, _endpoint_pipe_path: &Path) {}

#[cfg(all(test, unix))]
mod tests;
