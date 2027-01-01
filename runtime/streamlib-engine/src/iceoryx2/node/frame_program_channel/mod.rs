// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shared-memory channel each tick of a helper's retained frame programs
//! reaches the engine through, and its answer comes back on.
//!
//! One channel per helper spawn, which hosts one node: the engine creates it
//! at the first declaration of a retained program the helper makes, and the
//! declaration's reply names its two services. The helper publishes each
//! tick's [`FrameProgramDelta`] on the delta service and notifies the event
//! beside it; the engine answers each with a [`FrameProgramTickAnswered`] on
//! the answer service and notifies the event beside that. Each service holds
//! one publisher and one subscriber, keeps no history, and buffers as many
//! samples as a node may have frames in flight, and one more.

use std::time::{Duration, Instant};

use iceoryx2::node::Node;
use iceoryx2::port::listener::{Listener, ListenerWaitError};
use iceoryx2::port::notifier::Notifier;
use iceoryx2::port::publisher::Publisher;
use iceoryx2::port::subscriber::Subscriber;
use iceoryx2::prelude::*;
use iceoryx2::service::builder::publish_subscribe::Builder as PublishSubscribeServiceBuilder;
use iceoryx2::service::port_factory::event::PortFactory as EventPortFactory;
use iceoryx2::service::port_factory::publish_subscribe::PortFactory as PublishSubscribePortFactory;
use parking_lot::Mutex;

use super::{
    EventServiceLimits, ICEORYX2_NODES_ADMITTED_PER_PORT_SLOT, Iceoryx2Node,
    each_publish_event_service_builder, iceoryx2_service_name_of,
};
use crate::core::context::MOST_GRAPHICS_FRAMES_A_NODE_MAY_HAVE_IN_FLIGHT;
use crate::core::error::{Error, Result};
use crate::iceoryx2::{FrameProgramDelta, FrameProgramTickAnswered};

/// Samples each subscriber of the channel buffers: one per frame its node
/// may have in flight, and one more.
const FRAME_PROGRAM_CHANNEL_SUBSCRIBER_BUFFER_SIZE: usize =
    MOST_GRAPHICS_FRAMES_A_NODE_MAY_HAVE_IN_FLIGHT + 1;

/// Samples a subscriber of the channel borrows at once: it takes each, reads
/// it and lets it go before the next.
const FRAME_PROGRAM_CHANNEL_SUBSCRIBER_MAX_BORROWED_SAMPLES: usize = 1;

/// Samples a publisher of the channel loans at once: it loans, fills and
/// sends each before the next.
const FRAME_PROGRAM_CHANNEL_PUBLISHER_MAX_LOANS: usize = 1;

/// Samples each service replays to a subscriber that connects late: none.
const FRAME_PROGRAM_CHANNEL_HISTORY_SIZE: usize = 0;

/// Samples each service's one publisher keeps in its data segment: every one
/// its subscriber buffers or borrows, every one it loans, and its history.
const FRAME_PROGRAM_CHANNEL_SAMPLES_EACH_PUBLISHER_KEEPS: usize =
    FRAME_PROGRAM_CHANNEL_SUBSCRIBER_BUFFER_SIZE
        + FRAME_PROGRAM_CHANNEL_SUBSCRIBER_MAX_BORROWED_SAMPLES
        + FRAME_PROGRAM_CHANNEL_PUBLISHER_MAX_LOANS
        + FRAME_PROGRAM_CHANNEL_HISTORY_SIZE;

/// The shared memory one node's channel takes: its deltas' data segment and
/// its answers'.
const FRAME_PROGRAM_CHANNEL_SHARED_MEMORY_BYTES_OF_ONE_NODE: usize =
    FRAME_PROGRAM_CHANNEL_SAMPLES_EACH_PUBLISHER_KEEPS
        * (std::mem::size_of::<FrameProgramDelta>()
            + std::mem::size_of::<FrameProgramTickAnswered>());

/// Nodes each service of the channel admits: the engine's and its helper's,
/// with the headroom a channel gives each port slot for a node a crash left
/// behind.
const FRAME_PROGRAM_CHANNEL_MAX_NODES: usize = 2 * ICEORYX2_NODES_ADMITTED_PER_PORT_SLOT;

/// Notifiers the event each delta notifies admits: the helper's, and the
/// one the engine wakes its worker through at teardown.
const FRAME_PROGRAM_DELTA_EVENT_MAX_NOTIFIERS: usize = 2;

/// Notifiers the event each answer notifies admits: the engine's.
const FRAME_PROGRAM_ANSWER_EVENT_MAX_NOTIFIERS: usize = 1;

/// How long a helper waits for the answer to one tick before it is refused;
/// its bridge gives a write to a helper that stopped reading its socket the
/// same bound.
pub const HOW_LONG_A_HELPER_WAITS_FOR_A_TICKS_ANSWER: Duration = Duration::from_secs(10);

/// The names of one channel's two services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameProgramChannelServiceNames {
    /// The service the helper publishes each delta on.
    pub delta: String,
    /// The service the engine publishes each answer on.
    pub answer: String,
}

impl FrameProgramChannelServiceNames {
    /// The names of a new channel of the helper running the node run
    /// `node_run_id`, unique to this spawn of it.
    pub fn of_a_new_channel_of(node_run_id: &str) -> Self {
        let channel = format!(
            "streamlib/frame-program/{node_run_id}/{}",
            crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
        );
        Self {
            delta: format!("{channel}/delta"),
            answer: format!("{channel}/answer"),
        }
    }
}

/// The builder of the publish-subscribe service `service_name` carrying
/// `Payload`, with the limits every opener presents.
fn frame_program_publish_subscribe_service_builder<Payload>(
    node: &Node<ipc_threadsafe::Service>,
    service_name: &str,
) -> Result<PublishSubscribeServiceBuilder<Payload, (), ipc_threadsafe::Service>>
where
    Payload: std::fmt::Debug + ZeroCopySend + 'static,
{
    Ok(node
        .service_builder(&iceoryx2_service_name_of(service_name)?)
        .publish_subscribe::<Payload>()
        .max_publishers(1)
        .max_subscribers(1)
        .max_nodes(FRAME_PROGRAM_CHANNEL_MAX_NODES)
        .subscriber_max_buffer_size(FRAME_PROGRAM_CHANNEL_SUBSCRIBER_BUFFER_SIZE)
        .subscriber_max_borrowed_samples(FRAME_PROGRAM_CHANNEL_SUBSCRIBER_MAX_BORROWED_SAMPLES)
        .history_size(FRAME_PROGRAM_CHANNEL_HISTORY_SIZE)
        .enable_safe_overflow(true))
}

/// A publish-subscribe service of the channel, carrying `Payload`.
type FrameProgramService<Payload> =
    PublishSubscribePortFactory<ipc_threadsafe::Service, Payload, ()>;

/// The four services of one channel: the deltas' and the event each
/// notifies, the answers' and the event each notifies.
struct FrameProgramChannelServices {
    delta: FrameProgramService<FrameProgramDelta>,
    delta_event: EventPortFactory<ipc_threadsafe::Service>,
    answer: FrameProgramService<FrameProgramTickAnswered>,
    answer_event: EventPortFactory<ipc_threadsafe::Service>,
}

/// Whether the engine creates a channel's services or its helper opens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CreateOrOpen {
    Create,
    Open,
}

/// The four services of the channel named `names` on `node`, created or
/// opened as `create_or_open` says, each with the limits every opener
/// presents.
fn frame_program_channel_services(
    node: &Node<ipc_threadsafe::Service>,
    names: &FrameProgramChannelServiceNames,
    create_or_open: CreateOrOpen,
) -> Result<FrameProgramChannelServices> {
    let what = match create_or_open {
        CreateOrOpen::Create => "could not be created",
        CreateOrOpen::Open => "could not be opened",
    };
    let event_limits = |max_notifiers| EventServiceLimits {
        max_notifiers,
        max_listeners: 1,
        max_nodes: FRAME_PROGRAM_CHANNEL_MAX_NODES,
    };
    let delta_builder =
        frame_program_publish_subscribe_service_builder::<FrameProgramDelta>(node, &names.delta)?;
    let delta_event_builder = each_publish_event_service_builder(
        node,
        &names.delta,
        event_limits(FRAME_PROGRAM_DELTA_EVENT_MAX_NOTIFIERS),
    )?;
    let answer_builder = frame_program_publish_subscribe_service_builder::<FrameProgramTickAnswered>(
        node,
        &names.answer,
    )?;
    let answer_event_builder = each_publish_event_service_builder(
        node,
        &names.answer,
        event_limits(FRAME_PROGRAM_ANSWER_EVENT_MAX_NOTIFIERS),
    )?;
    // One spelling for both arms: each builder is created or opened alike.
    macro_rules! created_or_opened {
        ($builder:expr, $service_name:expr) => {
            match create_or_open {
                CreateOrOpen::Create => $builder
                    .create()
                    .map_err(|refusal| refused_on($service_name, what, refusal))?,
                CreateOrOpen::Open => $builder
                    .open()
                    .map_err(|refusal| refused_on($service_name, what, refusal))?,
            }
        };
    }
    Ok(FrameProgramChannelServices {
        delta: created_or_opened!(delta_builder, &names.delta),
        delta_event: created_or_opened!(delta_event_builder, &names.delta),
        answer: created_or_opened!(answer_builder, &names.answer),
        answer_event: created_or_opened!(answer_event_builder, &names.answer),
    })
}

/// The end of a wait on the channel: woken, timed out or interrupted by a
/// signal, which wakes it spuriously; or refused, as only a broken contract
/// or an internal failure refuses it.
fn a_wait_that_ended(
    waited: std::result::Result<u64, ListenerWaitError>,
) -> std::result::Result<(), ListenerWaitError> {
    match waited {
        Ok(_) | Err(ListenerWaitError::InterruptSignal) => Ok(()),
        Err(refusal) => Err(refusal),
    }
}

/// How the next wait on one side of a channel ends once it wakes, for a
/// test of what that side does then: as it ended, refused, or interrupted
/// by a signal.
#[cfg(test)]
#[derive(Clone, Default)]
pub(crate) struct TheNextWaitForTests(std::sync::Arc<std::sync::atomic::AtomicU8>);

#[cfg(test)]
impl TheNextWaitForTests {
    const AS_IT_ENDED: u8 = 0;
    const REFUSED: u8 = 1;
    const INTERRUPTED: u8 = 2;

    /// Have the next wait refused, as a broken contract refuses it.
    pub(crate) fn is_refused(&self) {
        self.0
            .store(Self::REFUSED, std::sync::atomic::Ordering::SeqCst);
    }

    /// Have the next wait interrupted by a signal.
    pub(crate) fn is_interrupted(&self) {
        self.0
            .store(Self::INTERRUPTED, std::sync::atomic::Ordering::SeqCst);
    }

    /// `waited`, or what the test made of the wait.
    fn ending(
        &self,
        waited: std::result::Result<u64, ListenerWaitError>,
    ) -> std::result::Result<u64, ListenerWaitError> {
        match self
            .0
            .swap(Self::AS_IT_ENDED, std::sync::atomic::Ordering::SeqCst)
        {
            Self::REFUSED => Err(ListenerWaitError::ContractViolation),
            Self::INTERRUPTED => Err(ListenerWaitError::InterruptSignal),
            _ => waited,
        }
    }
}

/// What a refusal of the channel's service `service_name` says.
fn refused_on(service_name: &str, what: &str, refusal: impl std::fmt::Debug) -> Error {
    Error::Runtime(format!(
        "the frame program channel's service '{service_name}' {what}: {refusal:?}"
    ))
}

// =============================================================================
// The engine's side
// =============================================================================

/// The engine's side of one helper's channel: the deltas' subscriber and the
/// wake on each, and the answers' publisher and the wake it notifies.
///
/// Fields drop in declaration order: the ports, then the services.
pub struct FrameProgramChannelOfTheEngine {
    service_names: FrameProgramChannelServiceNames,
    delta_subscriber: Subscriber<ipc_threadsafe::Service, FrameProgramDelta, ()>,
    each_delta_listener: Listener<ipc_threadsafe::Service>,
    answer_publisher: Publisher<ipc_threadsafe::Service, FrameProgramTickAnswered, ()>,
    each_answer_notifier: Notifier<ipc_threadsafe::Service>,
    /// How the next wait for a delta ends once it wakes, for a test.
    #[cfg(test)]
    the_next_wait: TheNextWaitForTests,
    services: FrameProgramChannelServices,
}

/// A notifier on the event each delta of one channel notifies, which wakes
/// the engine's worker waiting on it without a delta, as its bridge's
/// teardown does.
pub struct FrameProgramChannelWorkerWake {
    notifier: Notifier<ipc_threadsafe::Service>,
    delta_service_name: String,
}

impl FrameProgramChannelWorkerWake {
    /// Wake the worker waiting on the channel's deltas.
    pub fn wake(&self) {
        if let Err(refusal) = self.notifier.notify() {
            tracing::warn!(
                "the frame program channel '{}' refused to wake its engine's worker: \
                 {refusal:?}",
                self.delta_service_name
            );
        }
    }
}

impl FrameProgramChannelOfTheEngine {
    /// The names the helper opens the channel by.
    pub fn service_names(&self) -> &FrameProgramChannelServiceNames {
        &self.service_names
    }

    /// A wake of whatever waits on this channel's deltas.
    pub fn a_wake_of_its_worker(&self) -> Result<FrameProgramChannelWorkerWake> {
        let notifier = self
            .services
            .delta_event
            .notifier_builder()
            .create()
            .map_err(|refusal| {
                refused_on(
                    &self.service_names.delta,
                    "refused the engine the notifier that wakes its worker",
                    refusal,
                )
            })?;
        Ok(FrameProgramChannelWorkerWake {
            notifier,
            delta_service_name: self.service_names.delta.clone(),
        })
    }

    /// The hook ending this side's next wait for a delta as a test says.
    #[cfg(test)]
    pub(crate) fn its_next_wait(&self) -> TheNextWaitForTests {
        self.the_next_wait.clone()
    }

    /// Wait until the helper notified a delta or something woke this side;
    /// a wait a signal interrupted ends as a wake does.
    pub fn wait_for_a_delta(&self) -> Result<()> {
        let waited = self
            .each_delta_listener
            .blocking_wait(|_delta_published| {});
        #[cfg(test)]
        let waited = self.the_next_wait.ending(waited);
        a_wait_that_ended(waited).map_err(|refusal| {
            refused_on(
                &self.service_names.delta,
                "refused the engine its wait",
                refusal,
            )
        })
    }

    /// Whether a delta waits to be answered, besides one being answered now;
    /// none where the channel can't be read, which its next receive meets.
    pub fn a_delta_waits(&self) -> bool {
        self.delta_subscriber.has_samples().unwrap_or(false)
    }

    /// Wait until the helper notified a delta that waits to be answered, or
    /// `timeout` passed. A wake with no delta is waited past: a notification
    /// sent as an earlier wait ended can arrive after it, as on Windows.
    #[cfg(test)]
    pub(crate) fn wait_for_a_delta_within(&self, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            self.each_delta_listener
                .timed_wait(|_delta_published| {}, remaining)
                .map_err(|refusal| {
                    refused_on(
                        &self.service_names.delta,
                        "refused the engine its wait",
                        refusal,
                    )
                })?;
            if self.a_delta_waits() || Instant::now() >= deadline {
                return Ok(());
            }
        }
    }

    /// Answer each delta received with what `answer_one` makes of it,
    /// published on the answer service with a notification; a delta
    /// `answer_one` makes nothing of is taken unanswered, and the rest are
    /// left. `answer_one` may publish its answer before it is done with the
    /// delta, through what it is handed: each delta is answered once, so what it
    /// returns after is not published. Answers how many deltas it answered.
    pub fn answer_each_delta_received(
        &self,
        mut answer_one: impl FnMut(
            &FrameProgramDelta,
            &mut dyn FnMut(FrameProgramTickAnswered),
        ) -> Option<FrameProgramTickAnswered>,
    ) -> Result<usize> {
        let mut answered = 0;
        loop {
            let Some(delta) = self.delta_subscriber.receive().map_err(|refusal| {
                refused_on(
                    &self.service_names.delta,
                    "refused the engine a delta",
                    refusal,
                )
            })?
            else {
                return Ok(answered);
            };
            let mut published_at_once = None;
            let answer = answer_one(delta.payload(), &mut |answer| {
                published_at_once.get_or_insert_with(|| self.publish(answer));
            });
            drop(delta);
            let done_with_the_delta = answer.is_some();
            match (published_at_once, answer) {
                (Some(published), _) => published?,
                (None, Some(answer)) => self.publish(answer)?,
                (None, None) => return Ok(answered),
            }
            answered += 1;
            if !done_with_the_delta {
                return Ok(answered);
            }
        }
    }

    /// Publish `answer` and wake the helper waiting on it.
    fn publish(&self, answer: FrameProgramTickAnswered) -> Result<()> {
        let loaned = self.answer_publisher.loan_uninit().map_err(|refusal| {
            refused_on(
                &self.service_names.answer,
                "refused the engine a loan",
                refusal,
            )
        })?;
        loaned.write_payload(answer).send().map_err(|refusal| {
            refused_on(
                &self.service_names.answer,
                "refused to send an answer",
                refusal,
            )
        })?;
        self.each_answer_notifier.notify().map_err(|refusal| {
            refused_on(
                &self.service_names.answer,
                "answered without waking its helper",
                refusal,
            )
        })?;
        Ok(())
    }
}

// =============================================================================
// The helper's side
// =============================================================================

/// The helper's side of its channel: the deltas' publisher and the wake it
/// notifies, and the answers' subscriber and the wake on each, used by one
/// tick at a time.
pub struct FrameProgramChannelOfTheHelper {
    service_names: FrameProgramChannelServiceNames,
    ports: Mutex<FrameProgramChannelPortsOfTheHelper>,
    /// How the next wait for an answer ends once it wakes, for a test.
    #[cfg(test)]
    the_next_wait: TheNextWaitForTests,
}

/// The helper's ports, then the services they came from, dropped in that
/// order.
struct FrameProgramChannelPortsOfTheHelper {
    delta_publisher: Publisher<ipc_threadsafe::Service, FrameProgramDelta, ()>,
    each_delta_notifier: Notifier<ipc_threadsafe::Service>,
    answer_subscriber: Subscriber<ipc_threadsafe::Service, FrameProgramTickAnswered, ()>,
    each_answer_listener: Listener<ipc_threadsafe::Service>,
    _services: FrameProgramChannelServices,
}

impl FrameProgramChannelOfTheHelper {
    /// The names this channel was opened by.
    pub fn service_names(&self) -> &FrameProgramChannelServiceNames {
        &self.service_names
    }

    /// The hook ending this side's next wait for an answer as a test says.
    #[cfg(test)]
    pub(crate) fn its_next_wait(&self) -> TheNextWaitForTests {
        self.the_next_wait.clone()
    }

    /// Publish a delta, every field zero until `fill` writes it in the
    /// sample loaned for it, wake the engine, and wait up to `within` for
    /// the answer naming its program and tick. An answer to another tick,
    /// one whose wait ran out before it came, is passed over. Refused at
    /// once where the engine no longer takes the channel's deltas.
    pub fn send_a_delta_and_wait_for_its_answer(
        &self,
        fill: impl FnOnce(&mut FrameProgramDelta),
        within: Duration,
    ) -> Result<FrameProgramTickAnswered> {
        let names = &self.service_names;
        let ports = self.ports.lock();
        let mut loaned = ports
            .delta_publisher
            .loan_uninit()
            .map_err(|refusal| refused_on(&names.delta, "refused the helper a loan", refusal))?;
        // SAFETY: every field of a `FrameProgramDelta` is an integer or an
        // array of integers, so all zero bytes is one, the one
        // `FrameProgramDelta::zeroed` builds; the sample is written whole
        // before it is taken as initialized.
        let mut delta = unsafe {
            std::ptr::write_bytes(loaned.payload_mut().as_mut_ptr(), 0, 1);
            loaned.assume_init()
        };
        fill(delta.payload_mut());
        let (program_id, tick) = (delta.payload().program_id, delta.payload().tick);
        let engines_taking_it = delta
            .send()
            .map_err(|refusal| refused_on(&names.delta, "refused to send a delta", refusal))?;
        if engines_taking_it == 0 {
            return Err(Error::Runtime(format!(
                "the engine no longer takes this helper's frame program ticks on '{}', so \
                 tick {tick} of frame program {program_id} cannot run",
                names.delta
            )));
        }
        ports.each_delta_notifier.notify().map_err(|refusal| {
            refused_on(
                &names.delta,
                "took a delta without waking the engine",
                refusal,
            )
        })?;
        let deadline = Instant::now() + within;
        loop {
            while let Some(answer) = ports.answer_subscriber.receive().map_err(|refusal| {
                refused_on(&names.answer, "refused the helper an answer", refusal)
            })? {
                let answered = answer.payload();
                if answered.program_id == program_id && answered.tick == tick {
                    return Ok(*answered);
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Error::Runtime(format!(
                    "the engine did not answer tick {tick} of frame program {program_id} on \
                     '{}' within {within:?}",
                    names.answer
                )));
            }
            let waited = ports
                .each_answer_listener
                .timed_wait(|_answer_published| {}, remaining);
            #[cfg(test)]
            let waited = self.the_next_wait.ending(waited);
            a_wait_that_ended(waited).map_err(|refusal| {
                refused_on(&names.answer, "refused the helper its wait", refusal)
            })?;
        }
    }
}

// =============================================================================
// Creating and opening a channel
// =============================================================================

impl Iceoryx2Node {
    /// Create the channel named `service_names` as the engine's side of it:
    /// its four services, the deltas' subscriber and wake, and the answers'
    /// publisher and wake.
    pub fn create_frame_program_channel_of_the_engine(
        &self,
        service_names: FrameProgramChannelServiceNames,
    ) -> Result<FrameProgramChannelOfTheEngine> {
        let services = frame_program_channel_services(
            &*self.opening_services()?,
            &service_names,
            CreateOrOpen::Create,
        )?;
        let delta_subscriber = services
            .delta
            .subscriber_builder()
            .create()
            .map_err(|refusal| {
                refused_on(
                    &service_names.delta,
                    "refused the engine a subscriber",
                    refusal,
                )
            })?;
        let each_delta_listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(
                &services.delta_event,
            )
            .map_err(|refusal| {
                refused_on(
                    &service_names.delta,
                    "refused the engine a listener",
                    refusal,
                )
            })?;
        let answer_publisher = services
            .answer
            .publisher_builder()
            .max_loaned_samples(FRAME_PROGRAM_CHANNEL_PUBLISHER_MAX_LOANS)
            .create()
            .map_err(|refusal| {
                refused_on(
                    &service_names.answer,
                    "refused the engine a publisher",
                    refusal,
                )
            })?;
        let each_answer_notifier =
            services
                .answer_event
                .notifier_builder()
                .create()
                .map_err(|refusal| {
                    refused_on(
                        &service_names.answer,
                        "refused the engine a notifier",
                        refusal,
                    )
                })?;
        tracing::debug!(
            delta_service = service_names.delta.as_str(),
            answer_service = service_names.answer.as_str(),
            shared_memory_bytes = FRAME_PROGRAM_CHANNEL_SHARED_MEMORY_BYTES_OF_ONE_NODE,
            "a helper's frame program channel is created"
        );
        Ok(FrameProgramChannelOfTheEngine {
            service_names,
            delta_subscriber,
            each_delta_listener,
            answer_publisher,
            each_answer_notifier,
            #[cfg(test)]
            the_next_wait: TheNextWaitForTests::default(),
            services,
        })
    }

    /// Open the channel the engine named `service_names` as the helper's
    /// side of it: the deltas' publisher and wake, and the answers'
    /// subscriber and wake.
    pub fn open_frame_program_channel_of_the_helper(
        &self,
        service_names: FrameProgramChannelServiceNames,
    ) -> Result<FrameProgramChannelOfTheHelper> {
        let services = frame_program_channel_services(
            &*self.opening_services()?,
            &service_names,
            CreateOrOpen::Open,
        )?;
        let delta_publisher = services
            .delta
            .publisher_builder()
            .max_loaned_samples(FRAME_PROGRAM_CHANNEL_PUBLISHER_MAX_LOANS)
            .create()
            .map_err(|refusal| {
                refused_on(
                    &service_names.delta,
                    "refused the helper a publisher",
                    refusal,
                )
            })?;
        let each_delta_notifier =
            services
                .delta_event
                .notifier_builder()
                .create()
                .map_err(|refusal| {
                    refused_on(
                        &service_names.delta,
                        "refused the helper a notifier",
                        refusal,
                    )
                })?;
        let answer_subscriber =
            services
                .answer
                .subscriber_builder()
                .create()
                .map_err(|refusal| {
                    refused_on(
                        &service_names.answer,
                        "refused the helper a subscriber",
                        refusal,
                    )
                })?;
        let each_answer_listener =
            crate::iceoryx2::bind_an_iceoryx2_listener_outside_every_child_process_start(
                &services.answer_event,
            )
            .map_err(|refusal| {
                refused_on(
                    &service_names.answer,
                    "refused the helper a listener",
                    refusal,
                )
            })?;
        Ok(FrameProgramChannelOfTheHelper {
            service_names,
            ports: Mutex::new(FrameProgramChannelPortsOfTheHelper {
                delta_publisher,
                each_delta_notifier,
                answer_subscriber,
                each_answer_listener,
                _services: services,
            }),
            #[cfg(test)]
            the_next_wait: TheNextWaitForTests::default(),
        })
    }
}

#[cfg(test)]
mod tests;
