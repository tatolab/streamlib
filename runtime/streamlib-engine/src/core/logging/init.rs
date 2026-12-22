// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Install the unified logging pathway: one tracing subscriber per process
//! (env filter + the layer that routes each record to the project that
//! emitted it) and the drain worker thread behind it, installed once and kept
//! for the process's life.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use parking_lot::Mutex;
use tracing::{Dispatch, Level, Metadata};
use tracing_subscriber::filter::{FilterFn, filter_fn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{EnvFilter, Registry};

use crate::core::logging::config::{ResolvedTunables, StreamlibLoggingConfig};
use crate::core::logging::layer::JsonlSinkLayer;
#[cfg(unix)]
use crate::core::logging::stdio_interceptor::{self, StdioInterceptor};
use crate::core::logging::worker::{
    DrainWorkerRecordQueue, WorkerConfig, WorkerHandle, WorkerSignal, spawn as spawn_worker,
};
use streamlib_runtime_client_contract::runtime_log_event::Source;

/// How long dropping the last hold on the process pathway waits for the drain
/// worker to write what is queued.
const QUEUED_RECORDS_WRITTEN_AS_THE_LAST_HOLD_DROPS_BUDGET: Duration = Duration::from_secs(2);

pub(super) const DEFER_LOGGING_TO_HOST_ENV: &str = "STREAMLIB_DANGEROUSLY_DEFER_LOGGING_TO_HOST";

fn host_owns_logging() -> bool {
    matches!(
        std::env::var(DEFER_LOGGING_TO_HOST_ENV).ok().as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    )
}

/// The process's logging pathway: its drain worker, its dispatcher, and the
/// stdio interception its holds keep installed.
struct ProcessLoggingPathway {
    record_queue: DrainWorkerRecordQueue,
    /// Never joined: the worker drains for the process's life.
    _drain_worker: WorkerHandle,
    #[cfg_attr(not(unix), allow(dead_code, reason = "only Unix builds use it"))]
    dispatch: Dispatch,
    #[cfg_attr(not(unix), allow(dead_code, reason = "only Unix builds use it"))]
    intercepts_the_standard_streams: bool,
    holds: Mutex<HoldsOnTheProcessLoggingPathway>,
}

/// How many holds the pathway has, and the interception they keep installed.
#[derive(Default)]
struct HoldsOnTheProcessLoggingPathway {
    hold_count: usize,
    #[cfg(unix)]
    stdio_interceptor: Option<StdioInterceptor>,
}

/// Whether this process's pathway is installed.
enum ProcessLoggingPathwayInstallation {
    NotInstalled,
    DeferredToTheHost,
    Installed(Arc<ProcessLoggingPathway>),
}

static PROCESS_LOGGING_PATHWAY: Mutex<ProcessLoggingPathwayInstallation> =
    Mutex::new(ProcessLoggingPathwayInstallation::NotInstalled);

/// A hold on the process's logging pathway: while any hold lives, the
/// process's standard streams are intercepted (when the pathway was installed
/// to intercept them). Dropping the last hold restores them and waits for the
/// drain worker to write every queued record.
pub struct ProcessLoggingPathwayHold {
    /// `None` where the host owns logging, and once let go of.
    pathway: Mutex<Option<Arc<ProcessLoggingPathway>>>,
}

impl ProcessLoggingPathwayHold {
    /// Hand fds 1 and 2 back to the process now, before this hold drops.
    ///
    /// For an engine that is never dropped, so whatever the process writes to
    /// its standard streams on its way out — an error naming what kept the
    /// engine alive — reaches them rather than a reader that may not forward
    /// it before the process ends. Idempotent.
    pub fn stop_intercepting_the_standard_streams(&self) {
        #[cfg(unix)]
        if let Some(pathway) = &*self.pathway.lock() {
            let stdio_interceptor = pathway.holds.lock().stdio_interceptor.take();
            drop(stdio_interceptor);
        }
    }

    /// Let go of the pathway now, as dropping this hold does, for an engine
    /// that is never dropped: every other hold keeps the standard streams
    /// intercepted, and the last gives them back. The later drop, if any, then
    /// does nothing.
    pub(crate) fn let_go(&self) {
        let Some(pathway) = self.pathway.lock().take() else {
            return;
        };
        #[cfg(unix)]
        let stdio_interceptor_of_the_last_hold = {
            let mut holds = pathway.holds.lock();
            holds.hold_count -= 1;
            if holds.hold_count == 0 {
                holds.stdio_interceptor.take()
            } else {
                None
            }
        };
        #[cfg(not(unix))]
        {
            pathway.holds.lock().hold_count -= 1;
        }
        // Restored before the wait: the readers' last lines reach the queue
        // as they see end of file.
        #[cfg(unix)]
        drop(stdio_interceptor_of_the_last_hold);
        pathway
            .record_queue
            .wait_until_every_queued_record_is_written(
                QUEUED_RECORDS_WRITTEN_AS_THE_LAST_HOLD_DROPS_BUDGET,
            );
    }
}

impl Drop for ProcessLoggingPathwayHold {
    fn drop(&mut self) {
        self.let_go();
    }
}

/// Install the process's logging pathway as the **global** tracing
/// subscriber the first time it is called, and hold it. The pathway is the
/// process's, kept for its life: a later call holds the one already
/// installed, `config` unread. Used by production entrypoints (`Runner::new`).
///
/// When [`DEFER_LOGGING_TO_HOST_ENV`] is set, nothing is installed and the
/// host process keeps full control of the global subscriber. See the
/// constant's docs for the precise behavioral demotions.
pub fn hold_the_process_logging_pathway(
    config: StreamlibLoggingConfig,
) -> Result<ProcessLoggingPathwayHold> {
    let pathway = {
        let mut installation = PROCESS_LOGGING_PATHWAY.lock();
        match &*installation {
            ProcessLoggingPathwayInstallation::Installed(pathway) => Arc::clone(pathway),
            ProcessLoggingPathwayInstallation::DeferredToTheHost => {
                return Ok(ProcessLoggingPathwayHold {
                    pathway: Mutex::new(None),
                });
            }
            ProcessLoggingPathwayInstallation::NotInstalled if host_owns_logging() => {
                *installation = ProcessLoggingPathwayInstallation::DeferredToTheHost;
                #[allow(
                    clippy::disallowed_macros,
                    reason = "the subscriber belongs to the host, so this one line goes to raw stderr"
                )]
                {
                    eprintln!(
                        "streamlib::logging: {}=1 — deferring all logging initialization to the \
                         host process (project JSONL logs, stdio interception, and panic hook are \
                         disabled)",
                        DEFER_LOGGING_TO_HOST_ENV,
                    );
                }
                return Ok(ProcessLoggingPathwayHold {
                    pathway: Mutex::new(None),
                });
            }
            ProcessLoggingPathwayInstallation::NotInstalled => {
                let pathway = Arc::new(install_the_process_logging_pathway(config)?);
                *installation = ProcessLoggingPathwayInstallation::Installed(Arc::clone(&pathway));
                pathway
            }
        }
    };

    Ok(one_more_hold_on(pathway))
}

/// Hold `pathway` once more, its first hold intercepting the standard streams
/// where it was installed to.
fn one_more_hold_on(pathway: Arc<ProcessLoggingPathway>) -> ProcessLoggingPathwayHold {
    let mut holds = pathway.holds.lock();
    holds.hold_count += 1;
    #[cfg(unix)]
    if holds.hold_count == 1 && pathway.intercepts_the_standard_streams {
        holds.stdio_interceptor = match stdio_interceptor::install_redirects() {
            Ok(pending) => Some(pending.start_readers(pathway.dispatch.clone())),
            Err(e) => {
                tracing::warn!(
                    "the standard streams are not intercepted: the redirect failed to install: {e}"
                );
                None
            }
        };
    }
    drop(holds);
    ProcessLoggingPathwayHold {
        pathway: Mutex::new(Some(pathway)),
    }
}

fn install_the_process_logging_pathway(
    config: StreamlibLoggingConfig,
) -> Result<ProcessLoggingPathway> {
    let tunables = ResolvedTunables::from_config(&config.tunables);
    let (mut drain_worker, dispatch) = build_components(&config, tunables, config.intercept_stdio);
    if let Err(already_installed) = tracing::dispatcher::set_global_default(dispatch.clone()) {
        drain_worker.shutdown_and_join();
        return Err(anyhow::anyhow!(
            "set_global_default failed: {already_installed}"
        ));
    }
    install_panic_hook(&drain_worker.record_queue);
    Ok(ProcessLoggingPathway {
        record_queue: drain_worker.record_queue.clone(),
        _drain_worker: drain_worker,
        dispatch,
        intercepts_the_standard_streams: config.intercept_stdio,
        holds: Mutex::new(HoldsOnTheProcessLoggingPathway::default()),
    })
}

/// Ask the process pathway's drain worker to flush what it holds, without
/// waiting for it.
///
/// For a path that is about to `_exit`, where no hold will ever drop.
///
/// Never blocks and never panics: its callers are the paths that must not.
pub(crate) fn request_a_best_effort_flush() {
    let Some(installation) = PROCESS_LOGGING_PATHWAY.try_lock() else {
        return;
    };
    if let ProcessLoggingPathwayInstallation::Installed(pathway) = &*installation {
        pathway.record_queue.request_flush();
    }
}

/// A logging pathway installed as one thread's default subscriber, for
/// tests and benches. On `Drop`, restores the thread's previous dispatcher,
/// then writes every queued record, `fdatasync`s every project file it wrote
/// to, and joins its drain worker.
pub struct StreamlibLoggingGuard {
    worker: Option<WorkerHandle>,
    default_scope: Option<tracing::dispatcher::DefaultGuard>,
    #[cfg_attr(not(unix), allow(dead_code, reason = "only Unix builds use it"))]
    dispatch: Dispatch,
    /// Dropped BEFORE the worker so the reader threads' tail events drain
    /// into the worker queue before shutdown.
    #[cfg(unix)]
    interceptor: Option<StdioInterceptor>,
}

impl StreamlibLoggingGuard {
    /// Request a best-effort flush without shutting down the worker.
    pub fn request_flush(&self) {
        if let Some(w) = self.worker.as_ref() {
            w.record_queue.request_flush();
        }
    }

    /// Intercept the standard streams until this guard drops, the readers
    /// carrying the project route of the calling thread.
    #[cfg(unix)]
    pub(crate) fn intercept_the_standard_streams_carrying_this_threads_route(
        &mut self,
    ) -> Result<()> {
        self.interceptor =
            Some(stdio_interceptor::install_redirects()?.start_readers(self.dispatch.clone()));
        Ok(())
    }
}

impl Drop for StreamlibLoggingGuard {
    fn drop(&mut self) {
        drop(self.default_scope.take());
        #[cfg(unix)]
        drop(self.interceptor.take());
        if let Some(mut worker) = self.worker.take() {
            worker.shutdown_and_join();
        }
    }
}

/// Install a logging pathway as the calling thread's default subscriber.
/// Used by tests that run with `#[serial]` to stay off the process pathway
/// and by criterion benches measuring hot-path latency. A project route opened
/// on this thread while the guard lives writes through this pathway.
pub fn init_for_tests(config: StreamlibLoggingConfig) -> Result<StreamlibLoggingGuard> {
    #[cfg_attr(not(unix), allow(unused_mut, reason = "only Unix builds mutate it"))]
    let mut guard = init_for_tests_intercepting_nothing_yet(&config)?;
    #[cfg(unix)]
    if config.intercept_stdio {
        guard.intercept_the_standard_streams_carrying_this_threads_route()?;
    }
    Ok(guard)
}

/// [`init_for_tests`] with the interception `config` asks for left to the
/// caller; the pretty mirror already writes past it.
pub(crate) fn init_for_tests_intercepting_nothing_yet(
    config: &StreamlibLoggingConfig,
) -> Result<StreamlibLoggingGuard> {
    let tunables = ResolvedTunables::from_config(&config.tunables);
    let (worker, dispatch) = build_components(config, tunables, config.intercept_stdio);
    let default_scope = tracing::dispatcher::set_default(&dispatch);
    Ok(StreamlibLoggingGuard {
        worker: Some(worker),
        default_scope: Some(default_scope),
        dispatch,
        #[cfg(unix)]
        interceptor: None,
    })
}

/// The filter every engine process runs at when `RUST_LOG` says nothing.
///
/// `rmcp` records each MCP request's service start and finish at `info`; held
/// to `warn` here, a host polling a node's control plane stays out of the app's
/// own log. Below `warn` it prints messages whole, so the engine never admits
/// it there whatever `RUST_LOG` says.
pub const ENGINE_DEFAULT_TRACING_FILTER_DIRECTIVES: &str = "info,rmcp=warn";

/// The level and target filtering every engine process runs at: `RUST_LOG`,
/// or [`ENGINE_DEFAULT_TRACING_FILTER_DIRECTIVES`] where it says nothing.
///
/// One spelling for the app process and for a helper, so a record captured in
/// a child is the record the same call site would make in the parent.
pub(crate) fn the_engines_configured_tracing_filter() -> EnvFilter {
    EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(ENGINE_DEFAULT_TRACING_FILTER_DIRECTIVES))
}

/// The crates whose `info`, `debug` and `trace` records print a secret whole:
/// `rmcp` each MCP message, a tool call's arguments and a relay's secret among
/// them; `web_transport_moq` each WebTransport CONNECT request, `tungstenite`
/// and `tokio_tungstenite` each WebSocket request and URI, and `reqwest` each
/// redirect, all carrying a relay's dial URL with the token in its path or
/// query.
const CRATE_TARGETS_PRINTING_A_SECRET_BELOW_WARN: [&str; 5] = [
    "rmcp",
    "web_transport_moq",
    "tungstenite",
    "tokio_tungstenite",
    "reqwest",
];

/// Whether `target` is one of [`CRATE_TARGETS_PRINTING_A_SECRET_BELOW_WARN`]
/// or one of its modules'.
fn is_a_target_printing_a_secret_below_warn(target: &str) -> bool {
    CRATE_TARGETS_PRINTING_A_SECRET_BELOW_WARN
        .iter()
        .any(|crate_target| {
            target
                .strip_prefix(crate_target)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        })
}

/// Drops every record of [`CRATE_TARGETS_PRINTING_A_SECRET_BELOW_WARN`] below
/// `warn`, whatever `RUST_LOG` admits, so a secret handed over the local API or
/// carried in a relay's dial URL reaches no log line.
pub(crate) fn secret_carrying_records_kept_off_the_log() -> FilterFn<fn(&Metadata<'_>) -> bool> {
    filter_fn(|metadata| {
        !(matches!(*metadata.level(), Level::INFO | Level::DEBUG | Level::TRACE)
            && is_a_target_printing_a_secret_below_warn(metadata.target()))
    })
}

/// The drain worker and the dispatcher feeding it. With `mirror_past_an_interceptor`,
/// the pretty mirror writes to copies of the real fds 1/2 taken now, so it
/// writes past any interception installed later instead of feeding it.
fn build_components(
    config: &StreamlibLoggingConfig,
    tunables: ResolvedTunables,
    mirror_past_an_interceptor: bool,
) -> (WorkerHandle, Dispatch) {
    #[cfg(not(unix))]
    let _ = mirror_past_an_interceptor;
    let pretty_log_mirror_sink: Option<Box<dyn std::io::Write + Send>> = config
        .effective_pretty_log_mirror_stream()
        .map(|pretty_log_mirror_stream| {
            #[cfg(unix)]
            if mirror_past_an_interceptor {
                match stdio_interceptor::duplicate_the_real_standard_streams_for_the_pretty_mirror()
                {
                    Ok(files) => {
                        return Box::new(
                            pretty_log_mirror_stream.pick(files.real_stdout, files.real_stderr),
                        ) as Box<dyn std::io::Write + Send>;
                    }
                    Err(e) => {
                        #[allow(clippy::disallowed_macros, reason = "the subscriber does not exist yet, so the error goes to raw stderr")]
                        {
                            eprintln!(
                                "streamlib::logging: failed to copy the real standard streams \
                                 for the pretty mirror: {e} — mirroring through fds 1/2"
                            );
                        }
                    }
                }
            }
            pretty_log_mirror_stream.pick(
                Box::new(std::io::stdout()) as Box<dyn std::io::Write + Send>,
                Box::new(std::io::stderr()),
            )
        });

    let worker = spawn_worker(WorkerConfig {
        source: Source::Rust,
        tunables,
        pretty_log_mirror_sink,
    });

    let layer = JsonlSinkLayer::feeding_a_drain_worker_that_writes_project_log_files(
        worker.record_queue.clone(),
        tunables,
    );
    let subscriber = Registry::default()
        .with(the_engines_configured_tracing_filter())
        .with(secret_carrying_records_kept_off_the_log())
        .with(layer);
    (worker, Dispatch::new(subscriber))
}

/// Install a panic hook that requests a best-effort flush from the drain
/// worker before the default panic behavior runs. Composes with any
/// previously installed hook.
fn install_panic_hook(record_queue: &DrainWorkerRecordQueue) {
    let doorbell = record_queue.doorbell.clone();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = doorbell.try_send(WorkerSignal::Flush);
        std::thread::sleep(std::time::Duration::from_millis(50));
        previous(info);
    }));
}

#[cfg(test)]
mod secret_carrying_records_tests {
    use std::sync::{Arc, Mutex as StdMutex};

    use tracing_subscriber::layer::Context;

    use super::*;

    #[derive(Clone, Default)]
    struct CapturedEventTargets(Arc<StdMutex<Vec<(String, Level)>>>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CapturedEventTargets {
        fn on_event(&self, event: &tracing::Event<'_>, _context: Context<'_, S>) {
            self.0.lock().unwrap().push((
                event.metadata().target().to_string(),
                *event.metadata().level(),
            ));
        }
    }

    fn make_one_event_at_each_level_at_secret_printing_targets_and_another_crates() {
        tracing::trace!(target: "rmcp::service", "a message whole");
        tracing::debug!(target: "rmcp::service", "a message whole");
        tracing::trace!(target: "rmcp::transport::streamable_http_server::tower", "a message whole");
        tracing::debug!(target: "rmcp::transport::async_rw", "a line whole");
        tracing::debug!(target: "rmcp", "a message whole");
        tracing::info!(target: "rmcp::service", "a notification whole");
        tracing::warn!(target: "rmcp::service", "a service failed");
        tracing::debug!(target: "web_transport_moq::connect", "a CONNECT request whole");
        tracing::trace!(target: "tungstenite::handshake::client", "a request whole");
        tracing::debug!(target: "tokio_tungstenite", "a URI whole");
        tracing::debug!(target: "reqwest::async_impl::client", "a redirect whole");
        tracing::warn!(target: "web_transport_moq::session", "a session failed");
        tracing::debug!(target: "rmcpx", "another crate");
        tracing::debug!(target: "web_transport_moqx", "another crate");
    }

    #[test]
    fn a_secret_printing_crate_reaches_the_log_at_warn_alone_even_where_rust_log_admits_trace() {
        let captured = CapturedEventTargets::default();
        let subscriber = Registry::default()
            .with(EnvFilter::new("trace"))
            .with(secret_carrying_records_kept_off_the_log())
            .with(captured.clone());
        tracing::subscriber::with_default(subscriber, || {
            make_one_event_at_each_level_at_secret_printing_targets_and_another_crates();
            tracing::callsite::rebuild_interest_cache();
            captured.0.lock().unwrap().clear();
            make_one_event_at_each_level_at_secret_printing_targets_and_another_crates();
        });
        assert_eq!(
            *captured.0.lock().unwrap(),
            [
                ("rmcp::service".to_string(), Level::WARN),
                ("web_transport_moq::session".to_string(), Level::WARN),
                ("rmcpx".to_string(), Level::DEBUG),
                ("web_transport_moqx".to_string(), Level::DEBUG),
            ]
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use serial_test::serial;

    use super::*;

    /// An engine kept for the life of the process lets go of its hold, so it
    /// neither ends the capture another engine holds nor keeps a later engine
    /// from starting its own.
    #[test]
    #[serial]
    fn a_hold_let_go_of_leaves_the_capture_to_the_other_holds() {
        let config = StreamlibLoggingConfig {
            service_name: "test".into(),
            pretty_log_mirror_stream: None,
            intercept_stdio: true,
            tunables: Default::default(),
        };
        let (drain_worker, dispatch) = build_components(
            &config,
            ResolvedTunables::from_config(&config.tunables),
            config.intercept_stdio,
        );
        let pathway = Arc::new(ProcessLoggingPathway {
            record_queue: drain_worker.record_queue.clone(),
            _drain_worker: drain_worker,
            dispatch,
            intercepts_the_standard_streams: true,
            holds: Mutex::new(HoldsOnTheProcessLoggingPathway::default()),
        });
        let held_and_intercepted = || {
            let holds = pathway.holds.lock();
            (holds.hold_count, holds.stdio_interceptor.is_some())
        };

        let kept = one_more_hold_on(Arc::clone(&pathway));
        let another = one_more_hold_on(Arc::clone(&pathway));
        kept.let_go();
        let beside_another = held_and_intercepted();
        drop(another);
        let with_none_left = held_and_intercepted();
        let later = one_more_hold_on(Arc::clone(&pathway));
        drop(kept);
        let with_a_later_one = held_and_intercepted();
        drop(later);

        assert_eq!(beside_another, (1, true));
        assert_eq!(with_none_left, (0, false));
        assert_eq!(with_a_later_one, (1, true));
        assert_eq!(held_and_intercepted(), (0, false));
    }
}
