// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one thread that hands pictures on, alive while the camera is paused or running.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use streamlib_windows_virtual_camera_contract::camera_picture::{CameraPictureDrawer, still_card};
use streamlib_windows_virtual_camera_contract::shared_picture_memory::YuyvPicture;
use windows::Win32::Foundation::{HANDLE, WAIT_EVENT, WAIT_OBJECT_0};
use windows::Win32::Media::DirectShow::{
    IMediaSample, VFW_E_BUFFER_OVERFLOW, VFW_E_INVALIDMEDIATYPE,
};
use windows::Win32::Media::IReferenceClock;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE,
    SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
};
use windows::core::{Error, Owned, Result};

use crate::camera_state::ConnectionToTheReceivingPin;
use crate::com_boundary::{locked, stopping_panics};
use crate::media_type::MediaTypeGivenToTheCamera;
use crate::pictures_a_project_sends::PicturesAProjectSends;

/// The clock a running graph's picture times are read off, and what it read when the graph ran.
/// Reading the clock and letting go of it are calls into another filter, so neither is done under
/// a lock.
#[derive(Clone)]
pub(crate) struct StreamTime {
    reference_clock: IReferenceClock,
    started_at: i64,
}

/// What the stream's thread and the filter that started it share.
struct SharedWithTheStream {
    asked_to_stop: Owned<HANDLE>,
    /// `None` until the graph runs, and where it has no clock.
    stream_time: Mutex<Option<StreamTime>>,
}

// SAFETY: an event is set and waited on from any thread, and DirectShow's clocks are read from any.
unsafe impl Send for SharedWithTheStream {}
// SAFETY: as above; the clock is behind a lock.
unsafe impl Sync for SharedWithTheStream {}

/// Pictures being handed on, until [`PictureStream::stop`].
pub(crate) struct PictureStream {
    shared: Arc<SharedWithTheStream>,
    connection: ConnectionToTheReceivingPin,
    thread: Option<JoinHandle<()>>,
}

impl PictureStream {
    /// Start handing pictures to `connection`, the first at once.
    pub(crate) fn start(connection: ConnectionToTheReceivingPin) -> Result<Self> {
        // SAFETY: an unnamed manual-reset event, owned from here on.
        let asked_to_stop = unsafe { Owned::new(CreateEventW(None, true, false, None)?) };
        let shared = Arc::new(SharedWithTheStream {
            asked_to_stop,
            stream_time: Mutex::new(None),
        });
        // SAFETY: the allocator was agreed on as the pins connected.
        unsafe { connection.picture_allocator.Commit()? };
        let connection_of_the_thread = connection.clone();
        let shared_with_the_thread = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("tato-studio-camera".to_owned())
            .spawn(move || {
                // A panic ends the pictures and nothing else.
                let _ = stopping_panics(|| {
                    hand_on_pictures_until_asked_to_stop(
                        &connection_of_the_thread,
                        &shared_with_the_thread,
                    )
                });
            });
        let mut stream = Self {
            shared,
            connection,
            thread: None,
        };
        stream.thread = Some(thread?);
        Ok(stream)
    }

    /// Stamp pictures with the time since `started_at` on `reference_clock`, from now on. What they
    /// were stamped with before is the caller's to drop, once it holds no lock.
    #[must_use]
    pub(crate) fn run(
        &self,
        reference_clock: Option<IReferenceClock>,
        started_at: i64,
    ) -> Option<StreamTime> {
        let stream_time = reference_clock.map(|reference_clock| StreamTime {
            reference_clock,
            started_at,
        });
        std::mem::replace(&mut *locked(&self.shared.stream_time), stream_time)
    }

    /// Leave pictures unstamped again; the caller drops what this answers as it does [`Self::run`]'s.
    #[must_use]
    pub(crate) fn pause(&self) -> Option<StreamTime> {
        locked(&self.shared.stream_time).take()
    }

    /// Stop, and wait for the thread to end.
    pub(crate) fn stop(self) {}
}

impl Drop for PictureStream {
    fn drop(&mut self) {
        // SAFETY: the event lives as long as `shared`. Decommitting frees a thread waiting for a
        // buffer.
        unsafe {
            let _ = SetEvent(*self.shared.asked_to_stop);
            let _ = self.connection.picture_allocator.Decommit();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// This thread's place in the multithreaded apartment, left when this drops.
struct MultithreadedApartmentOfThisThread;

impl MultithreadedApartmentOfThisThread {
    fn enter() -> Result<Self> {
        // SAFETY: paired with the call in `drop`, on this same thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self)
    }
}

impl Drop for MultithreadedApartmentOfThisThread {
    fn drop(&mut self) {
        // SAFETY: pairs the call in `enter`.
        unsafe { CoUninitialize() };
    }
}

/// Wakes the thread at each picture's time. A plain wait is only as fine as the machine's timer
/// tick, 15.6 milliseconds, which two pictures of 60 a second fit in.
struct PictureTimer(Owned<HANDLE>);

/// What the wait answers for the timer, the second handle waited on.
const PICTURE_IS_DUE: WAIT_EVENT = WAIT_EVENT(WAIT_OBJECT_0.0 + 1);

impl PictureTimer {
    fn new() -> Result<Self> {
        // SAFETY: an unnamed timer, owned from here on. Windows before 10 version 1803 refuses the
        // high resolution.
        unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .or_else(|_| CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS.0))
            .map(|timer| Self(Owned::new(timer)))
        }
    }

    /// Wait until `due`; `false` when asked to stop first.
    fn wait_until(&self, due: Instant, asked_to_stop: HANDLE) -> Result<bool> {
        let hundreds_of_nanoseconds =
            due.saturating_duration_since(Instant::now()).as_nanos() / 100;
        // A negative time counts from now.
        let from_now = -i64::try_from(hundreds_of_nanoseconds).unwrap_or(i64::MAX);
        // SAFETY: both handles are open, and the due time outlives the call.
        unsafe {
            SetWaitableTimer(*self.0, &from_now, 0, None, None, false)?;
            match WaitForMultipleObjects(&[asked_to_stop, *self.0], false, INFINITE) {
                WAIT_OBJECT_0 => Ok(false),
                PICTURE_IS_DUE => Ok(true),
                // Waited for again, a wait that fails at once would take the program a whole
                // processor.
                _ => Err(Error::from_thread()),
            }
        }
    }
}

fn hand_on_pictures_until_asked_to_stop(
    connection: &ConnectionToTheReceivingPin,
    shared: &SharedWithTheStream,
) -> Result<()> {
    let _apartment = MultithreadedApartmentOfThisThread::enter()?;
    let timer = PictureTimer::new()?;
    let format = connection.format.format;
    let interval = Duration::from_nanos(connection.format.picture_interval.unsigned_abs() * 100);
    let mut pictures = PicturesAProjectSends::default();
    let still_card = still_card(format.width, format.height);
    let mut handing_on = PicturesHandedOn {
        connection,
        shared,
        drawer: CameraPictureDrawer::default(),
        pixels_a_row: Some(format.width),
        none_was_taken_yet: true,
    };
    let mut due = Instant::now();
    while timer.wait_until(due, *shared.asked_to_stop)? {
        let now = Instant::now();
        // A picture the receiver will not take now is lost, as with any camera; the next may be
        // taken.
        let _lost = handing_on.hand_on(pictures.newest(now).or(still_card.as_ref()));
        due += interval;
        if due < now {
            due = now + interval;
        }
    }
    Ok(())
}

/// One picture after another handed to the receiver.
struct PicturesHandedOn<'stream> {
    connection: &'stream ConnectionToTheReceivingPin,
    shared: &'stream SharedWithTheStream,
    drawer: CameraPictureDrawer,
    /// The pixels each row takes the room of in the receiver's buffers, which it may change with
    /// any buffer. `None` once it asked for a layout the camera has not, until it asks for another.
    pixels_a_row: Option<u32>,
    none_was_taken_yet: bool,
}

impl PicturesHandedOn<'_> {
    /// Hand `picture` on in the connection's format, or a gray one for `None`.
    fn hand_on(&mut self, picture: Option<&YuyvPicture>) -> Result<()> {
        let sample = self.an_empty_sample()?;
        let picture_bytes = self.draw_into(&sample, picture)?;
        // SAFETY: the sample is this thread's until the receiver is handed it.
        unsafe {
            sample.SetActualDataLength(picture_bytes as i32)?;
            sample.SetSyncPoint(true)?;
            sample.SetDiscontinuity(self.none_was_taken_yet)?;
            match self.time_since_the_graph_ran() {
                Some(from) => {
                    let until = from.saturating_add(self.connection.format.picture_interval);
                    sample.SetTime(Some(&from), Some(&until))?;
                }
                None => sample.SetTime(None, None)?,
            }
            self.connection.picture_input.Receive(&sample)?;
        }
        self.none_was_taken_yet = false;
        Ok(())
    }

    /// A buffer of the receiver's, waited for while it holds them all.
    fn an_empty_sample(&mut self) -> Result<IMediaSample> {
        let mut sample = None;
        // SAFETY: the allocator is committed until the stream is asked to stop, which frees the
        // wait.
        unsafe {
            self.connection
                .picture_allocator
                .GetBuffer(&mut sample, None, None, 0)?;
        }
        let sample: IMediaSample = sample.ok_or(VFW_E_BUFFER_OVERFLOW)?;
        if let Some(media_type) = MediaTypeGivenToTheCamera::attached_to(&sample)? {
            self.pixels_a_row = media_type.pixels_a_row_for(self.connection.format.format);
        }
        Ok(sample)
    }

    /// Draw `picture` into `sample` in the layout the receiver asks for; the bytes drawn.
    fn draw_into(&mut self, sample: &IMediaSample, picture: Option<&YuyvPicture>) -> Result<usize> {
        let format = self.connection.format.format;
        let pixels_a_row = self.pixels_a_row.ok_or(VFW_E_INVALIDMEDIATYPE)?;
        let picture_bytes = format.bytes_with_rows_of(pixels_a_row);
        // SAFETY: the sample's buffer is as long as it says it is, and this thread's alone.
        let buffer = unsafe {
            if usize::try_from(sample.GetSize()).unwrap_or(0) < picture_bytes {
                return Err(VFW_E_BUFFER_OVERFLOW.into());
            }
            std::slice::from_raw_parts_mut(sample.GetPointer()?, picture_bytes)
        };
        let is_drawn = picture.is_some_and(|picture| self.drawer.draw(picture, format, buffer))
            && format.move_packed_rows_apart(buffer, pixels_a_row);
        if !is_drawn {
            buffer.fill(128);
        }
        Ok(picture_bytes)
    }

    /// `None` until the graph runs, and where it has no clock.
    fn time_since_the_graph_ran(&self) -> Option<i64> {
        let stream_time = locked(&self.shared.stream_time).clone()?;
        // SAFETY: the clock is held by this copy of the stream's time.
        let now = unsafe { stream_time.reference_clock.GetTime() }.ok()?;
        Some(now.saturating_sub(stream_time.started_at).max(0))
    }
}
