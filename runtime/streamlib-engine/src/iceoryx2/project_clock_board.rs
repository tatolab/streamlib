// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The blackboard a scaled or stepped project publishes its clock on, and what
//! each of its helper processes reads project time off.
//!
//! One board per project start: the engine creates it before any helper of the
//! project spawns and is its one writer; every helper opens it by the service
//! name its `setup` command carries and reads each of its entries whole: the
//! clock, the GPU submissions of the project's renders, and whether the project
//! is recorded. Each publish of the
//! clock also notifies an event service beside the board, so a helper waiting
//! on a stepped project's next step wakes as it opens; a render submission
//! or a recording wakes no one.

use iceoryx2::port::listener::Listener;
use iceoryx2::port::notifier::Notifier;
use iceoryx2::port::reader::{EntryHandle, Reader};
use iceoryx2::port::writer::{EntryHandleMut, Writer};
use iceoryx2::prelude::*;
use iceoryx2::service::port_factory::blackboard::PortFactory as BlackboardPortFactory;
use iceoryx2::service::port_factory::event::PortFactory as EventPortFactory;
use parking_lot::Mutex;
use streamlib_ipc_types::{
    ProjectClockBoardEntry, ProjectClockBoardKey, ProjectPerformanceRecordingBoardEntry,
    ProjectRenderSubmissionsBoardEntry,
};

use super::listener_waited_descriptor::ListenerAThreadCanWaitOn;
use super::project_step_progress_event::ProjectStepProgressWait;
use crate::core::error::{Error, Result};
use crate::core::execution::readable_wake_descriptor::RawWaitedDescriptor;

/// The blackboard service a project clock board is.
pub(crate) type ProjectClockBoardService =
    BlackboardPortFactory<ipc_threadsafe::Service, ProjectClockBoardKey>;

/// The event service each publish on a project clock board notifies.
pub(crate) type ProjectClockBoardPublishEventService = EventPortFactory<ipc_threadsafe::Service>;

// =============================================================================
// The engine's board
// =============================================================================

/// A project's clock board as its engine holds it: the service it created, and
/// the write handle on each of its entries.
pub struct ProjectClockBoard {
    service_name: String,
    board_write_handles: Mutex<ProjectClockBoardWriteHandles>,
    step_progress_wait: ProjectStepProgressWait,
}

/// The writer and its entry handles, the render submissions last published,
/// and the notifier each publish of the clock wakes the helpers through,
/// dropped together.
///
/// Fields drop in declaration order: the handles, the writer they came from,
/// the notifier, then the services.
struct ProjectClockBoardWriteHandles {
    entry: EntryHandleMut<ipc_threadsafe::Service, ProjectClockBoardKey, ProjectClockBoardEntry>,
    render_submissions_entry: EntryHandleMut<
        ipc_threadsafe::Service,
        ProjectClockBoardKey,
        ProjectRenderSubmissionsBoardEntry,
    >,
    performance_recording_entry: EntryHandleMut<
        ipc_threadsafe::Service,
        ProjectClockBoardKey,
        ProjectPerformanceRecordingBoardEntry,
    >,
    render_submissions_published: ProjectRenderSubmissionsBoardEntry,
    _writer: Writer<ipc_threadsafe::Service, ProjectClockBoardKey>,
    each_publish_notifier: Notifier<ipc_threadsafe::Service>,
    _service: ProjectClockBoardService,
    _publish_event_service: ProjectClockBoardPublishEventService,
}

// SAFETY: as for the loss-count board's write handles: `Writer` holds
// iceoryx2's `SingleThreaded` `Rc`, the entry handle a clone of it, and both
// are made on one thread and dropped together in one `Drop`. A write,
// `EntryHandleMut::update_with_copy`, stores through the entry's single
// producer, which the surrounding `Mutex` serializes, and never touches the
// `Rc`. The notifier holds the same kind of `Rc`, made here and dropped here,
// and is only ever used under that `Mutex`. Re-check this against the source on
// any iceoryx2 upgrade.
unsafe impl Send for ProjectClockBoardWriteHandles {}

impl ProjectClockBoard {
    /// Take the write handle of the board `service` just created, and the
    /// notifier of `publish_event_service`; the project's step coordinator
    /// waits on `step_progress_wait`.
    pub(crate) fn writing(
        service_name: String,
        service: ProjectClockBoardService,
        publish_event_service: ProjectClockBoardPublishEventService,
        step_progress_wait: ProjectStepProgressWait,
    ) -> Result<Self> {
        let writer = service.writer_builder().create().map_err(|refusal| {
            Error::Runtime(format!(
                "the project clock board '{service_name}' was created but refused its engine the \
                 writer: {refusal:?}"
            ))
        })?;
        let entry = writer
            .entry::<ProjectClockBoardEntry>(&ProjectClockBoardKey::PROJECT_CLOCK)
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the project clock board '{service_name}' was created without its clock \
                     entry: {refusal:?}"
                ))
            })?;
        let render_submissions_entry = writer
            .entry::<ProjectRenderSubmissionsBoardEntry>(&ProjectClockBoardKey::RENDER_SUBMISSIONS)
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the project clock board '{service_name}' was created without its render \
                     submissions entry: {refusal:?}"
                ))
            })?;
        let performance_recording_entry = writer
            .entry::<ProjectPerformanceRecordingBoardEntry>(
                &ProjectClockBoardKey::PERFORMANCE_RECORDING,
            )
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the project clock board '{service_name}' was created without its performance \
                     recording entry: {refusal:?}"
                ))
            })?;
        let each_publish_notifier =
            publish_event_service
                .notifier_builder()
                .create()
                .map_err(|refusal| {
                    Error::Runtime(format!(
                        "the project clock board '{service_name}' refused its engine the notifier \
                     each publish wakes its helpers through: {refusal:?}"
                    ))
                })?;
        Ok(Self {
            service_name,
            board_write_handles: Mutex::new(ProjectClockBoardWriteHandles {
                entry,
                render_submissions_entry,
                performance_recording_entry,
                render_submissions_published: ProjectRenderSubmissionsBoardEntry::default(),
                _writer: writer,
                each_publish_notifier,
                _service: service,
                _publish_event_service: publish_event_service,
            }),
            step_progress_wait,
        })
    }

    /// The name a helper opens this board by.
    pub fn service_name(&self) -> &str {
        &self.service_name
    }

    /// How the project's step coordinator waits for progress its helpers note.
    pub(crate) fn step_progress_wait(&self) -> &ProjectStepProgressWait {
        &self.step_progress_wait
    }

    /// Publish `entry` as the project's clock to every reader, and wake every
    /// helper listening for a publish.
    pub fn publish(&self, entry: ProjectClockBoardEntry) {
        let board_write_handles = self.board_write_handles.lock();
        board_write_handles.entry.update_with_copy(entry);
        if let Err(refusal) = board_write_handles.each_publish_notifier.notify() {
            tracing::warn!(
                "the project clock board '{}' published without waking its helpers: {refusal:?}",
                self.service_name
            );
        }
    }

    /// Publish the render submissions `after_one_more` makes of those this board last published,
    /// to every reader, waking no helper.
    pub(crate) fn publish_one_more_render_submission(
        &self,
        after_one_more: impl FnOnce(
            ProjectRenderSubmissionsBoardEntry,
        ) -> ProjectRenderSubmissionsBoardEntry,
    ) {
        let mut board_write_handles = self.board_write_handles.lock();
        let published = after_one_more(board_write_handles.render_submissions_published);
        board_write_handles.render_submissions_published = published;
        board_write_handles
            .render_submissions_entry
            .update_with_copy(published);
    }

    /// Publish whether the project is recorded to every reader, waking no helper.
    pub(crate) fn publish_whether_the_project_is_recorded(&self, it_is_recorded: bool) {
        self.board_write_handles
            .lock()
            .performance_recording_entry
            .update_with_copy(ProjectPerformanceRecordingBoardEntry {
                a_recording_is_under_way: u32::from(it_is_recorded),
            });
    }

    /// Mark `entry`, which must be the entry this board last published, as about to be
    /// replaced, without waking any helper: a reader waits for the replacement from here on.
    /// The engine marks it before it reads the machine time the replacement is taken at.
    pub(crate) fn mark_about_to_be_replaced(&self, entry: ProjectClockBoardEntry) {
        self.board_write_handles
            .lock()
            .entry
            .update_with_copy(ProjectClockBoardEntry {
                about_to_be_replaced: 1,
                ..entry
            });
        // The mark is stored before the engine reads the machine time the replacement is taken at.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
    }
}

// =============================================================================
// A helper's reader
// =============================================================================

/// A project's clock board as one of its helpers reads it.
pub struct ProjectClockBoardReader {
    service_name: String,
    board_read_handles: ProjectClockBoardReadHandles,
}

/// The reader and its entry handles, dropped together.
struct ProjectClockBoardReadHandles {
    entry: EntryHandle<ipc_threadsafe::Service, ProjectClockBoardKey, ProjectClockBoardEntry>,
    render_submissions_entry: EntryHandle<
        ipc_threadsafe::Service,
        ProjectClockBoardKey,
        ProjectRenderSubmissionsBoardEntry,
    >,
    performance_recording_entry: EntryHandle<
        ipc_threadsafe::Service,
        ProjectClockBoardKey,
        ProjectPerformanceRecordingBoardEntry,
    >,
    _reader: Reader<ipc_threadsafe::Service, ProjectClockBoardKey>,
    _service: ProjectClockBoardService,
}

// SAFETY: as for the loss-count board's read handles: the reader's `Rc` and
// the entry handle's clone of it are made on one thread and dropped together in
// one `Drop`, and a read, `EntryHandle::get`, loads the entry's lock-free
// atomic without touching the `Rc`. Re-check on any iceoryx2 upgrade.
unsafe impl Send for ProjectClockBoardReadHandles {}
unsafe impl Sync for ProjectClockBoardReadHandles {}

impl ProjectClockBoardReader {
    /// Take the read handle of the board `service` opened.
    pub(crate) fn reading(service_name: String, service: ProjectClockBoardService) -> Result<Self> {
        let reader = service.reader_builder().create().map_err(|refusal| {
            Error::Runtime(format!(
                "the project clock board '{service_name}' refused this helper a reader: \
                 {refusal:?}"
            ))
        })?;
        let entry = reader
            .entry::<ProjectClockBoardEntry>(&ProjectClockBoardKey::PROJECT_CLOCK)
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the project clock board '{service_name}' carries no clock entry: {refusal:?}"
                ))
            })?;
        let render_submissions_entry = reader
            .entry::<ProjectRenderSubmissionsBoardEntry>(&ProjectClockBoardKey::RENDER_SUBMISSIONS)
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the project clock board '{service_name}' carries no render submissions \
                     entry: {refusal:?}"
                ))
            })?;
        let performance_recording_entry = reader
            .entry::<ProjectPerformanceRecordingBoardEntry>(
                &ProjectClockBoardKey::PERFORMANCE_RECORDING,
            )
            .map_err(|refusal| {
                Error::Runtime(format!(
                    "the project clock board '{service_name}' carries no performance recording \
                     entry: {refusal:?}"
                ))
            })?;
        Ok(Self {
            service_name,
            board_read_handles: ProjectClockBoardReadHandles {
                entry,
                render_submissions_entry,
                performance_recording_entry,
                _reader: reader,
                _service: service,
            },
        })
    }

    /// The name this board was opened by.
    pub fn service_name(&self) -> &str {
        &self.service_name
    }

    /// The project's clock as its engine last published it.
    pub fn read(&self) -> ProjectClockBoardEntry {
        *self.board_read_handles.entry.get()
    }

    /// The GPU submissions of the project's renders as its engine last published them.
    pub fn read_the_render_submissions(&self) -> ProjectRenderSubmissionsBoardEntry {
        *self.board_read_handles.render_submissions_entry.get()
    }

    /// Whether the project is recorded, as its engine last published it.
    pub fn read_whether_the_project_is_recorded(&self) -> bool {
        self.board_read_handles
            .performance_recording_entry
            .get()
            .a_recording_is_under_way
            != 0
    }

    /// `on_the_clock` of the project's clock at the machine time `machine_ns` reads, read between
    /// two reads of the board that find the same entry, none of it about to be replaced.
    ///
    /// The engine marks the entry before it reads the machine time a hold, release or rescale
    /// lands on, and publishes the replacement after, so a machine time read while the board
    /// holds one unmarked entry is earlier than any replacement's: project time read here never
    /// runs past where a replacement published meanwhile puts it, and never steps back.
    pub fn read_at_a_machine_time<T>(
        &self,
        machine_ns: impl Fn() -> i64,
        on_the_clock: impl FnOnce(&ProjectClockBoardEntry, i64) -> T,
    ) -> T {
        read_a_steady_entry_at_a_machine_time(|| self.read(), machine_ns, on_the_clock)
    }
}

/// [`ProjectClockBoardReader::read_at_a_machine_time`] over `read_the_board`.
fn read_a_steady_entry_at_a_machine_time<T>(
    read_the_board: impl Fn() -> ProjectClockBoardEntry,
    machine_ns: impl Fn() -> i64,
    on_the_clock: impl FnOnce(&ProjectClockBoardEntry, i64) -> T,
) -> T {
    loop {
        let before = read_the_board();
        if before.is_about_to_be_replaced() {
            std::thread::yield_now();
            continue;
        }
        let machine_now_ns = machine_ns();
        // The machine time is read before the board is read again.
        std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
        if read_the_board() == before {
            return on_the_clock(&before, machine_now_ns);
        }
    }
}

// =============================================================================
// A helper's wake on each publish
// =============================================================================

/// A helper's listener on the event each publish of its project's clock board
/// notifies: readable on its descriptor once the engine published.
pub struct ProjectClockBoardPublishListener {
    listener: ListenerAThreadCanWaitOn,
    /// Dropped after the listener that came from it.
    _publish_event_service: ProjectClockBoardPublishEventService,
}

impl ProjectClockBoardPublishListener {
    /// Listen on `publish_event_service` through `listener`.
    pub(crate) fn listening(
        listener: Listener<ipc_threadsafe::Service>,
        publish_event_service: ProjectClockBoardPublishEventService,
    ) -> std::io::Result<Self> {
        Ok(Self {
            listener: ListenerAThreadCanWaitOn::new(listener)?,
            _publish_event_service: publish_event_service,
        })
    }

    /// The descriptor that turns readable once the engine published; valid as
    /// long as this listener lives.
    pub fn waited_descriptor(&self) -> RawWaitedDescriptor {
        self.listener.waited_descriptor()
    }

    /// Take every publish noted so far, so the descriptor waits for the next.
    pub fn take_every_publish_noted(&self) {
        if let Err(refusal) = self.listener.take_every_notification() {
            tracing::trace!("taking the project clock board's publishes failed: {refusal:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::core::context::{
        DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS, ProjectClock, ProjectClockSpec,
        assert_project_time_never_steps_back_while, machine_monotonic_now_ns,
        project_clock_reading_of_a_published_clock, project_time_ns_on_a_published_clock,
    };
    use crate::core::test_support::is_readable_within;
    use crate::iceoryx2::Iceoryx2Node;

    fn a_board_service_name() -> String {
        format!(
            "streamlib-test/project-clock/{}",
            crate::core::machine_global_unique_name::mint_machine_global_unique_name_suffix()
        )
    }

    #[test]
    fn a_helper_reads_the_scaled_clock_its_engine_published() {
        let service_name = a_board_service_name();
        let started_at = 3_000_000_000;
        let clock = ProjectClock::starting_at(
            ProjectClockSpec::Scaled {
                scale: 0.5,
                step_ns: 1_000,
            },
            started_at,
        );
        let engine_node = Iceoryx2Node::for_this_test_process();
        let board = engine_node
            .create_project_clock_board(&service_name, clock.published())
            .expect("the engine creates its project's clock board");
        let clock = clock.published_on(board);
        assert_eq!(
            clock.board_service_name_for_helpers(),
            Some(service_name.as_str())
        );

        let helper_node = Iceoryx2Node::for_this_test_process();
        let reader = helper_node
            .open_project_clock_board_reader(&service_name)
            .expect("a helper opens the board its engine named");
        let read = reader.read();

        assert_eq!(read, clock.published());
        let machine_now_ns = started_at + 8_000;
        assert_eq!(
            project_time_ns_on_a_published_clock(&read, machine_now_ns),
            clock.project_time_ns_at(machine_now_ns),
        );
        assert_eq!(project_clock_reading_of_a_published_clock(&read).scale, 0.5);
    }

    #[test]
    fn a_helper_sees_what_its_engine_publishes_next() {
        let service_name = a_board_service_name();
        let engine_node = Iceoryx2Node::for_this_test_process();
        let first = ProjectClock::starting_at(
            ProjectClockSpec::Scaled {
                scale: 0.5,
                step_ns: 1_000,
            },
            10,
        )
        .published();
        let board = engine_node
            .create_project_clock_board(&service_name, first)
            .expect("the engine creates its project's clock board");
        let reader = Iceoryx2Node::for_this_test_process()
            .open_project_clock_board_reader(&service_name)
            .expect("a helper opens the board its engine named");

        let next = streamlib_ipc_types::ProjectClockBoardEntry {
            base_ns: 99,
            anchor_ns: 77,
            scale_f64_bits: 0.25f64.to_bits(),
            ..first
        };
        board.publish(next);

        assert_eq!(reader.read(), next);
    }

    #[test]
    fn a_helper_reads_a_real_time_projects_time_held_and_carried_on_off_its_board() {
        let service_name = a_board_service_name();
        let clock = ProjectClock::starting_at(ProjectClockSpec::real(), 1_000);
        let board = Iceoryx2Node::for_this_test_process()
            .create_project_clock_board(&service_name, clock.published())
            .expect("the engine creates a real-time project's clock board");
        let clock = clock.published_on(board);
        let reader = Iceoryx2Node::for_this_test_process()
            .open_project_clock_board_reader(&service_name)
            .expect("a helper opens the board its engine named");

        clock.hold_where_it_stands_at(4_000);
        let held = reader.read();
        assert_eq!(project_time_ns_on_a_published_clock(&held, 4_000), 4_000);
        assert_eq!(project_time_ns_on_a_published_clock(&held, 60_000), 4_000);

        clock.carry_on_from_where_it_was_held_at(60_000);
        let carried_on = reader.read();
        assert_eq!(
            project_time_ns_on_a_published_clock(&carried_on, 60_000),
            4_000
        );
        assert_eq!(
            project_time_ns_on_a_published_clock(&carried_on, 61_000),
            5_000
        );
    }

    fn a_clock_on_a_board_and_a_helper_reading_it(
        spec: ProjectClockSpec,
        started_at: i64,
    ) -> (ProjectClock, super::ProjectClockBoardReader) {
        let service_name = a_board_service_name();
        let clock = ProjectClock::starting_at(spec, started_at);
        let board = Iceoryx2Node::for_this_test_process()
            .create_project_clock_board(&service_name, clock.published())
            .expect("the engine creates its project's clock board");
        let reader = Iceoryx2Node::for_this_test_process()
            .open_project_clock_board_reader(&service_name)
            .expect("a helper opens the board its engine named");
        (clock.published_on(board), reader)
    }

    fn a_real_time_clock_on_a_board_and_a_helper_reading_it(
        started_at: i64,
    ) -> (ProjectClock, super::ProjectClockBoardReader) {
        a_clock_on_a_board_and_a_helper_reading_it(ProjectClockSpec::real(), started_at)
    }

    fn a_half_speed_clock_on_a_board_and_a_helper_reading_it(
        started_at: i64,
    ) -> (ProjectClock, super::ProjectClockBoardReader) {
        a_clock_on_a_board_and_a_helper_reading_it(
            ProjectClockSpec::Scaled {
                scale: 0.5,
                step_ns: DEFAULT_SCALED_PROJECT_CLOCK_STEP_NS,
            },
            started_at,
        )
    }

    /// The beat a project's real clock names reaches every helper of the
    /// project, which follows the same ticks as the engine's own nodes.
    ///
    /// Fail-without-fix: the board carries no beat, and a helper reads 60/1
    /// whatever the project names.
    #[test]
    fn a_helper_reads_the_beat_its_projects_real_clock_names() {
        let ntsc = crate::core::context::ProjectBeat::new(60_000, 1_001).unwrap();
        let (clock, reader) =
            a_clock_on_a_board_and_a_helper_reading_it(ProjectClockSpec::real_at(ntsc), 1_000);
        assert_eq!(clock.beat(), ntsc);
        assert_eq!(
            crate::core::context::beat_of_a_published_clock(&reader.read()),
            ntsc
        );
    }

    #[test]
    fn a_helper_reading_while_a_hold_lands_reads_the_held_time_not_a_later_one() {
        let (clock, reader) = a_real_time_clock_on_a_board_and_a_helper_reading_it(1_000);
        let machine_times_read = std::cell::Cell::new(0);

        let read = reader.read_at_a_machine_time(
            || {
                if machine_times_read.replace(machine_times_read.get() + 1) == 0 {
                    clock.hold_where_it_stands_at(5_000);
                }
                6_000
            },
            project_time_ns_on_a_published_clock,
        );

        assert_eq!(
            read, 5_000,
            "the hold published between the helper's two board reads sends it round again, so it \
             reads the held time rather than 6 000 ns off the entry the hold replaced"
        );
        assert_eq!(machine_times_read.get(), 2);
    }

    #[test]
    fn a_helper_waits_for_the_hold_its_engine_marked_the_board_for() {
        let (clock, reader) = a_real_time_clock_on_a_board_and_a_helper_reading_it(1_000);
        let (the_board_is_marked, the_helper_starts) = std::sync::mpsc::channel();

        let read = std::thread::scope(|scope| {
            let reader = &reader;
            let helper = scope.spawn(move || {
                the_helper_starts
                    .recv()
                    .expect("the engine marks the board");
                reader.read_at_a_machine_time(|| 6_000, project_time_ns_on_a_published_clock)
            });
            clock.hold_where_it_stands_when(move || {
                assert!(reader.read().is_about_to_be_replaced());
                the_board_is_marked
                    .send(())
                    .expect("the helper waits to read");
                std::thread::sleep(std::time::Duration::from_millis(50));
                5_000
            });
            helper.join().expect("the helper reads")
        });

        assert_eq!(
            read, 5_000,
            "a helper reading after the engine marked the board, even at a machine time past the \
             one the hold lands on, reads the held time once it is published"
        );
        assert!(!reader.read().is_about_to_be_replaced());
    }

    #[test]
    fn a_helpers_project_time_never_steps_back_while_its_engine_holds_and_releases_it() {
        let (clock, reader) =
            a_real_time_clock_on_a_board_and_a_helper_reading_it(machine_monotonic_now_ns());

        assert_project_time_never_steps_back_while(
            || {
                clock.hold_where_it_stands();
                clock.carry_on_from_where_it_was_held();
            },
            || {
                reader.read_at_a_machine_time(
                    machine_monotonic_now_ns,
                    project_time_ns_on_a_published_clock,
                )
            },
        );
    }

    #[test]
    fn a_helper_waits_for_the_rescale_its_engine_marked_the_board_for() {
        let (clock, reader) = a_half_speed_clock_on_a_board_and_a_helper_reading_it(1_000);
        let (the_board_is_marked, the_helper_starts) = std::sync::mpsc::channel();

        let read = std::thread::scope(|scope| {
            let reader = &reader;
            let helper = scope.spawn(move || {
                the_helper_starts
                    .recv()
                    .expect("the engine marks the board");
                reader.read_at_a_machine_time(|| 6_000, project_time_ns_on_a_published_clock)
            });
            clock
                .rescale_when(
                    "warped",
                    0.25,
                    move || {
                        assert!(reader.read().is_about_to_be_replaced());
                        the_board_is_marked
                            .send(())
                            .expect("the helper waits to read");
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        5_000
                    },
                    || None,
                )
                .expect("a scaled clock rescales");
            helper.join().expect("the helper reads")
        });

        assert_eq!(
            read, 3_250,
            "a helper reading after the engine marked the board, at a machine time past the one \
             the rescale lands on, reads the new quarter-speed clock (3 000 ns at 5 000 ns, plus \
             250) rather than 3 500 ns off the half-speed entry it replaced"
        );
        assert!(!reader.read().is_about_to_be_replaced());
    }

    #[test]
    fn a_helpers_project_time_never_steps_back_while_its_engine_rescales_it_slower_and_faster() {
        let (clock, reader) =
            a_half_speed_clock_on_a_board_and_a_helper_reading_it(machine_monotonic_now_ns());

        assert_project_time_never_steps_back_while(
            || {
                clock
                    .rescale("warped", 0.25)
                    .expect("a scaled clock rescales");
                clock
                    .rescale("warped", 0.5)
                    .expect("a scaled clock rescales");
            },
            || {
                reader.read_at_a_machine_time(
                    machine_monotonic_now_ns,
                    project_time_ns_on_a_published_clock,
                )
            },
        );
    }

    #[test]
    fn a_steady_read_waits_out_a_marked_entry_and_goes_round_again_on_a_changed_one() {
        let first = ProjectClock::starting_at(ProjectClockSpec::real(), 1_000).published();
        let marked = streamlib_ipc_types::ProjectClockBoardEntry {
            about_to_be_replaced: 1,
            ..first
        };
        let held = streamlib_ipc_types::ProjectClockBoardEntry {
            time_is_held: 1,
            held_at_project_ns: 4_000,
            ..first
        };
        let board_reads = [first, marked, marked, first, held, held, held];
        let board_reads_taken = std::cell::Cell::new(0);
        let machine_times_read = std::cell::Cell::new(0);

        let read = super::read_a_steady_entry_at_a_machine_time(
            || {
                let taken = board_reads_taken.get();
                board_reads_taken.set(taken + 1);
                board_reads[taken]
            },
            || {
                machine_times_read.set(machine_times_read.get() + 1);
                9_000
            },
            |entry, machine_now_ns| (*entry, machine_now_ns),
        );

        assert_eq!(read, (held, 9_000));
        assert_eq!(
            board_reads_taken.get(),
            board_reads.len(),
            "a read of the first entry that turns marked goes round, two marked reads are \
             waited out, a read of the first entry that turns held goes round, and the held \
             entry read twice is the one read"
        );
        assert_eq!(
            machine_times_read.get(),
            3,
            "the machine time is read only against an unmarked entry"
        );
    }

    #[test]
    fn a_helper_listening_for_a_publish_wakes_when_its_engine_publishes() {
        let service_name = a_board_service_name();
        let engine_node = Iceoryx2Node::for_this_test_process();
        let first = ProjectClock::starting_at(
            ProjectClockSpec::Stepped {
                step_ns: 1_000,
                pace: None,
                stop_after_steps: None,
            },
            10,
        )
        .published();
        let board = engine_node
            .create_project_clock_board(&service_name, first)
            .expect("the engine creates its project's clock board");
        let listener = Iceoryx2Node::for_this_test_process()
            .listen_for_each_project_clock_board_publish(&service_name)
            .expect("a helper listens on the board its engine named");
        let is_readable_within = |timeout_ms: u64| {
            is_readable_within(
                listener.waited_descriptor(),
                std::time::Duration::from_millis(timeout_ms),
            )
        };
        assert!(!is_readable_within(0));

        board.publish(streamlib_ipc_types::ProjectClockBoardEntry {
            step_index: 1,
            ..first
        });
        assert!(is_readable_within(1_000));
        listener.take_every_publish_noted();
        assert!(
            !is_readable_within(0),
            "a publish taken wakes nothing again"
        );
    }
}
