// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The waiter a reactive scheduling loop blocks on: its input listener, its
//! input mailboxes' wake and its host's control arrival fd.

use std::time::Duration;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::os::fd::OwnedFd;

// =============================================================================
// The reactive loop's waiter
// =============================================================================

/// Outcome of one [`ReactiveLoopFdWaiter::wait`] call.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ReactiveLoopWakeOutcome {
    /// The listener fd turned readable, an upstream notify having arrived, or the input
    /// mailboxes' wake did, a fire having been queued or a listener installed.
    Notified,
    /// The control arrival fd turned readable.
    ControlArrived,
    /// A signal interrupted the wait (`EINTR`).
    Interrupted,
    /// Nothing fired within the bounded wait; the caller comes round to check
    /// whether its listener is still the one the mailboxes hold.
    TimedOut,
    /// The wait returned an unrecoverable error.
    Error,
}

/// How long a reactive wait blocks before returning empty-handed, so a loop
/// whose listener was replaced while it slept comes round to rebuild its
/// waiter rather than sleeping on a dead fd.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) const REACTIVE_WAIT_BOUND: Duration = Duration::from_millis(500);

/// The fds a reactive loop's waiter watches: the input listener, by the generation the
/// mailboxes assigned it, the mailboxes' own wake, and the host's control arrival fd. Each is
/// owned elsewhere and outlives the waiter.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReactiveLoopWaitedFds {
    pub(crate) listener: Option<(std::os::fd::RawFd, u64)>,
    pub(crate) reactive_loop_wake_fd: Option<std::os::fd::RawFd>,
    pub(crate) control_arrival_fd: Option<std::os::fd::RawFd>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopWaitedFds {
    fn none_to_wait_on(&self) -> bool {
        self.listener.is_none()
            && self.reactive_loop_wake_fd.is_none()
            && self.control_arrival_fd.is_none()
    }
}

/// Keep the waiter on the listener the mailboxes hold now.
///
/// A listener goes with a destination's last inbound link and comes back with
/// the next one, and a readiness queue never learns of the new fd on its own —
/// a closed fd simply leaves it. So a waiter built for another listener, or for
/// none when one is installed now, is released, and one is built for the fds
/// there are. Installing a listener makes the mailboxes' wake readable, so a
/// loop waiting with no listener comes round to register it at once.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn refresh_reactive_loop_waiter(
    node_name_for_logs: &str,
    waiter: &mut Option<ReactiveLoopFdWaiter>,
    waiter_setup_failed: &mut bool,
    waited_fds: ReactiveLoopWaitedFds,
) {
    let listener_generation = waited_fds.listener.map(|(_, generation)| generation);
    if waiter
        .as_ref()
        .is_some_and(|registered| registered.listener_generation != listener_generation)
    {
        *waiter = None;
    }
    if waiter.is_some() || *waiter_setup_failed || waited_fds.none_to_wait_on() {
        return;
    }
    match ReactiveLoopFdWaiter::new(waited_fds) {
        Ok(built) => *waiter = Some(built),
        Err(setup_failure) => {
            tracing::warn!(
                "[{node_name_for_logs}] its reactive waiter could not be set up, so it \
                 waits on the fallback interval instead: {setup_failure}"
            );
            *waiter_setup_failed = true;
        }
    }
}

/// Which of the waiter's fds a readiness-queue registration watches.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReactiveLoopFdRegistration {
    InputListener,
    InputMailboxesWake,
    ControlArrival,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopFdRegistration {
    /// The value carried in the kernel's per-registration user data.
    fn user_data(self) -> u64 {
        match self {
            Self::InputListener => 0,
            Self::ControlArrival => 1,
            Self::InputMailboxesWake => 2,
        }
    }

    fn from_user_data(user_data: u64) -> Self {
        if user_data == Self::ControlArrival.user_data() {
            Self::ControlArrival
        } else if user_data == Self::InputMailboxesWake.user_data() {
            Self::InputMailboxesWake
        } else {
            Self::InputListener
        }
    }
}

/// What one wait found readable; nothing means it timed out.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[derive(Debug, Default, Clone, Copy)]
struct ReactiveLoopReadableRegistrations {
    an_input_arrived: bool,
    control_arrival: bool,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopReadableRegistrations {
    fn mark_readable(&mut self, registration: ReactiveLoopFdRegistration) {
        match registration {
            ReactiveLoopFdRegistration::InputListener
            | ReactiveLoopFdRegistration::InputMailboxesWake => self.an_input_arrived = true,
            ReactiveLoopFdRegistration::ControlArrival => self.control_arrival = true,
        }
    }
}

/// The reactive loop's readiness queue — an epoll set on Linux, a kqueue on
/// macOS. Level-triggered on both, so an undrained fd wakes every wait.
#[cfg(any(target_os = "linux", target_os = "macos"))]
struct ReactiveLoopReadinessQueue {
    readiness_queue_fd: OwnedFd,
}

/// The waiter a reactive loop blocks in: its readiness queue watching each fd
/// of [`ReactiveLoopWaitedFds`] there is.
///
/// Registers the fds without owning them; their owners outlive the loop.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) struct ReactiveLoopFdWaiter {
    readiness_queue: ReactiveLoopReadinessQueue,
    /// Which of the destination's listeners this waiter registered, by the
    /// generation the mailboxes assigned it, or `None` for none. A listener
    /// created after the last inbound link went away is a new fd the readiness
    /// queue never saw.
    listener_generation: Option<u64>,
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
impl ReactiveLoopFdWaiter {
    pub(crate) fn new(waited_fds: ReactiveLoopWaitedFds) -> std::io::Result<Self> {
        let readiness_queue = ReactiveLoopReadinessQueue::create()?;
        let registrations = [
            (
                waited_fds.listener.map(|(fd, _)| fd),
                ReactiveLoopFdRegistration::InputListener,
            ),
            (
                waited_fds.reactive_loop_wake_fd,
                ReactiveLoopFdRegistration::InputMailboxesWake,
            ),
            (
                waited_fds.control_arrival_fd,
                ReactiveLoopFdRegistration::ControlArrival,
            ),
        ];
        for (fd, registration) in registrations {
            if let Some(fd) = fd {
                readiness_queue.register_readable_fd(fd, registration)?;
            }
        }
        Ok(Self {
            readiness_queue,
            listener_generation: waited_fds.listener.map(|(_, generation)| generation),
        })
    }

    /// Block until a registered fd is readable, a signal interrupts the call,
    /// or `wait_bound` elapses with nothing to report.
    pub(crate) fn wait(&self, wait_bound: Duration) -> ReactiveLoopWakeOutcome {
        match self.readiness_queue.wait_for_readable(wait_bound) {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                ReactiveLoopWakeOutcome::Interrupted
            }
            Err(e) => {
                tracing::warn!("reactive loop wait failed: {}", e);
                ReactiveLoopWakeOutcome::Error
            }
            // A control outranks a notify reported by the same wait, so a stop
            // ends the loop before it drains one more frame.
            Ok(readable) if readable.control_arrival => ReactiveLoopWakeOutcome::ControlArrived,
            Ok(readable) if readable.an_input_arrived => ReactiveLoopWakeOutcome::Notified,
            Ok(_) => ReactiveLoopWakeOutcome::TimedOut,
        }
    }
}

#[cfg(target_os = "linux")]
impl ReactiveLoopReadinessQueue {
    fn create() -> std::io::Result<Self> {
        use std::os::fd::FromRawFd;
        // SAFETY: epoll_create1 returns -1 on failure; checked below.
        let raw_epoll_fd = unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) };
        if raw_epoll_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: raw_epoll_fd was just opened here and nothing else owns it.
        let readiness_queue_fd = unsafe { OwnedFd::from_raw_fd(raw_epoll_fd) };
        Ok(Self { readiness_queue_fd })
    }

    fn register_readable_fd(
        &self,
        watched_fd: std::os::fd::RawFd,
        registration: ReactiveLoopFdRegistration,
    ) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let mut event = libc::epoll_event {
            events: libc::EPOLLIN as u32,
            u64: registration.user_data(),
        };
        // SAFETY: epoll_ctl with EPOLL_CTL_ADD takes a pointer to a valid
        // epoll_event for the duration of the call.
        let result = unsafe {
            libc::epoll_ctl(
                self.readiness_queue_fd.as_raw_fd(),
                libc::EPOLL_CTL_ADD,
                watched_fd,
                &mut event,
            )
        };
        if result < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait_for_readable(
        &self,
        wait_bound: Duration,
    ) -> std::io::Result<ReactiveLoopReadableRegistrations> {
        use std::os::fd::AsRawFd;
        let mut events = [libc::epoll_event { events: 0, u64: 0 }; 3];
        let timeout_ms = wait_bound.as_millis().min(i32::MAX as u128) as i32;
        // SAFETY: epoll_wait writes up to events.len() events into the buffer.
        let ready_count = unsafe {
            libc::epoll_wait(
                self.readiness_queue_fd.as_raw_fd(),
                events.as_mut_ptr(),
                events.len() as i32,
                timeout_ms,
            )
        };
        if ready_count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut readable = ReactiveLoopReadableRegistrations::default();
        for event in &events[..ready_count as usize] {
            readable.mark_readable(ReactiveLoopFdRegistration::from_user_data(event.u64));
        }
        Ok(readable)
    }
}

#[cfg(target_os = "macos")]
impl ReactiveLoopReadinessQueue {
    fn create() -> std::io::Result<Self> {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: kqueue returns -1 on failure; checked below.
        let raw_kqueue_fd = unsafe { libc::kqueue() };
        if raw_kqueue_fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: raw_kqueue_fd was just opened here and nothing else owns it.
        let readiness_queue_fd = unsafe { OwnedFd::from_raw_fd(raw_kqueue_fd) };
        // Darwin has no `kqueue1`, so close-on-exec is set before the fd is used.
        // SAFETY: fcntl on a live fd this function owns.
        if unsafe {
            libc::fcntl(
                readiness_queue_fd.as_raw_fd(),
                libc::F_SETFD,
                libc::FD_CLOEXEC,
            )
        } < 0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self { readiness_queue_fd })
    }

    /// No `EV_CLEAR`, which is what keeps the registration level-triggered.
    fn register_readable_fd(
        &self,
        watched_fd: std::os::fd::RawFd,
        registration: ReactiveLoopFdRegistration,
    ) -> std::io::Result<()> {
        use std::os::fd::AsRawFd;
        let change = libc::kevent {
            ident: watched_fd as libc::uintptr_t,
            filter: libc::EVFILT_READ,
            flags: libc::EV_ADD,
            fflags: 0,
            data: 0,
            udata: std::ptr::without_provenance_mut(registration.user_data() as usize),
        };
        // SAFETY: one valid change in, no event slots out; a failed
        // registration returns -1 when the event list is empty.
        let result = unsafe {
            libc::kevent(
                self.readiness_queue_fd.as_raw_fd(),
                &change,
                1,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
            )
        };
        if result < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait_for_readable(
        &self,
        wait_bound: Duration,
    ) -> std::io::Result<ReactiveLoopReadableRegistrations> {
        use std::os::fd::AsRawFd;
        let timeout = libc::timespec {
            tv_sec: wait_bound.as_secs().min(libc::time_t::MAX as u64) as libc::time_t,
            tv_nsec: wait_bound.subsec_nanos() as libc::c_long,
        };
        // SAFETY: an all-zero `kevent` is a valid out-slot.
        let mut events: [libc::kevent; 3] = unsafe { std::mem::zeroed() };
        // SAFETY: kevent writes up to events.len() events into the buffer; the
        // timeout is a valid stack slot.
        let ready_count = unsafe {
            libc::kevent(
                self.readiness_queue_fd.as_raw_fd(),
                std::ptr::null(),
                0,
                events.as_mut_ptr(),
                events.len() as libc::c_int,
                &timeout,
            )
        };
        if ready_count < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut readable = ReactiveLoopReadableRegistrations::default();
        for event in &events[..ready_count as usize] {
            if event.flags & libc::EV_ERROR != 0 {
                return Err(std::io::Error::from_raw_os_error(event.data as i32));
            }
            readable.mark_readable(ReactiveLoopFdRegistration::from_user_data(
                event.udata.addr() as u64,
            ));
        }
        Ok(readable)
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix;
    use iceoryx2::prelude::*;
    use std::os::fd::AsRawFd;

    fn unique_suffix(tag: &str) -> String {
        format!(
            "test/scheduling-loop/{tag}/{}",
            mint_machine_global_unique_name_suffix()
        )
    }

    fn listener_fd_of(
        listener: &iceoryx2::port::listener::Listener<ipc_threadsafe::Service>,
    ) -> i32 {
        // SAFETY: every caller uses the fd only while `listener` is alive.
        unsafe { listener.file_descriptor().native_handle() }
    }

    /// A destination that loses its last inbound link drops its listener, and
    /// the next connect creates a new one the readiness queue never saw. The runner
    /// keeps its waiter on the listener the mailboxes hold now, so a frame on
    /// the reconnected link wakes it. Revert lock: register the listener once
    /// before the loop and the second notify below wakes nothing.
    #[test]
    fn the_waiter_follows_a_listener_replaced_after_the_last_link_went_away() {
        let node = crate::iceoryx2::create_iceoryx2_node_for_this_test_process();
        let open_event_service = |suffix: &str| {
            node.service_builder(&ServiceName::new(&unique_suffix(suffix)).unwrap())
                .event()
                .max_notifiers(1)
                .max_listeners(1)
                .open_or_create()
                .unwrap()
        };
        let mut waiter = None;
        let mut waiter_setup_failed = false;

        let first = open_event_service("replaced-first");
        let first_listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&first)
                .unwrap();
        let first_fd = listener_fd_of(&first_listener);
        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: Some((first_fd, 1)),
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        let first_readiness_queue_fd = waiter
            .as_ref()
            .expect("a waiter for the first listener")
            .readiness_queue
            .readiness_queue_fd
            .as_raw_fd();

        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: Some((first_fd, 1)),
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        assert_eq!(
            waiter
                .as_ref()
                .map(|registered| registered.readiness_queue.readiness_queue_fd.as_raw_fd()),
            Some(first_readiness_queue_fd),
            "the same listener keeps the same waiter"
        );

        // The last link goes, and the listener with it.
        drop(first_listener);
        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: None,
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        assert!(
            waiter.is_none(),
            "a waiter on a dropped listener is released"
        );

        // A reconnect creates a new listener, on a fresh notify service.
        let second = open_event_service("replaced-second");
        let second_listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(&second)
                .unwrap();
        let second_fd = listener_fd_of(&second_listener);
        refresh_reactive_loop_waiter(
            "Preactive",
            &mut waiter,
            &mut waiter_setup_failed,
            ReactiveLoopWaitedFds {
                listener: Some((second_fd, 2)),
                reactive_loop_wake_fd: None,
                control_arrival_fd: None,
            },
        );
        let waiter = waiter.expect("a waiter for the new listener");
        let notifier = second.notifier_builder().create().unwrap();

        notifier.notify().unwrap();
        let outcome = waiter.wait(std::time::Duration::ZERO);
        assert!(
            matches!(outcome, ReactiveLoopWakeOutcome::Notified),
            "a notify on the reconnected link must wake the runner; got {outcome:?}"
        );
        second_listener.try_wait(|_| {}).unwrap();
    }
}
