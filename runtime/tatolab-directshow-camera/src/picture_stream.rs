// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The one thread that hands pictures on, alive while the camera is paused or running.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use streamlib_windows_virtual_camera_contract::camera_format::CameraFormatAtARate;
use streamlib_windows_virtual_camera_contract::camera_picture::{CameraPictureDrawer, still_card};
use streamlib_windows_virtual_camera_contract::shared_picture_memory::YuyvPicture;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::DirectShow::{IMediaSample, VFW_E_BUFFER_OVERFLOW};
use windows::Win32::Media::IReferenceClock;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE,
    SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
};
use windows::core::{Owned, Result};

use crate::camera_state::ConnectionToTheReceivingPin;
use crate::com_boundary::{locked, stopping_panics};
use crate::pictures_a_project_sends::PicturesAProjectSends;

/// The clock a running graph's picture times are read off, and what it read when the graph ran.
struct StreamTime {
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

/// The connection as the stream's thread takes it.
struct ConnectionForTheThread(ConnectionToTheReceivingPin);

// SAFETY: a DirectShow input pin and its allocator are called from the source's thread by design.
unsafe impl Send for ConnectionForTheThread {}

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
        let for_the_thread = ConnectionForTheThread(connection.clone());
        let shared_with_the_thread = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("tato-studio-camera".to_owned())
            .spawn(move || {
                let for_the_thread = for_the_thread;
                // A panic ends the pictures and nothing else.
                let _ = stopping_panics(|| {
                    hand_on_pictures_until_asked_to_stop(&for_the_thread.0, &shared_with_the_thread)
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

    /// Stamp pictures with the time since `started_at` on `reference_clock`, from now on.
    pub(crate) fn run(&self, reference_clock: Option<IReferenceClock>, started_at: i64) {
        *locked(&self.shared.stream_time) = reference_clock.map(|reference_clock| StreamTime {
            reference_clock,
            started_at,
        });
    }

    /// Leave pictures unstamped again.
    pub(crate) fn pause(&self) {
        *locked(&self.shared.stream_time) = None;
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
            Ok(WaitForMultipleObjects(&[asked_to_stop, *self.0], false, INFINITE) != WAIT_OBJECT_0)
        }
    }
}

fn hand_on_pictures_until_asked_to_stop(
    connection: &ConnectionToTheReceivingPin,
    shared: &SharedWithTheStream,
) -> Result<()> {
    let _apartment = MultithreadedApartmentOfThisThread::enter()?;
    let timer = PictureTimer::new()?;
    let interval_units = connection.format.picture_interval;
    let interval = Duration::from_nanos(interval_units.unsigned_abs() * 100);
    let mut pictures = PicturesAProjectSends::default();
    let mut drawer = CameraPictureDrawer::default();
    let still_card = still_card(
        connection.format.format.width,
        connection.format.format.height,
    );
    let mut is_the_first = true;
    let mut due = Instant::now();
    while timer.wait_until(due, *shared.asked_to_stop)? {
        let now = Instant::now();
        let picture = pictures.newest(now).or(still_card.as_ref());
        // A picture the receiver will not take now is lost, as with any camera; the next may be
        // taken.
        let handed_on = hand_on(
            connection,
            shared,
            picture,
            &mut drawer,
            interval_units,
            is_the_first,
        );
        is_the_first &= handed_on.is_err();
        due += interval;
        if due < now {
            due = now + interval;
        }
    }
    Ok(())
}

/// Hand `picture` on in the connection's format.
fn hand_on(
    connection: &ConnectionToTheReceivingPin,
    shared: &SharedWithTheStream,
    picture: Option<&YuyvPicture>,
    drawer: &mut CameraPictureDrawer,
    interval: i64,
    is_the_first: bool,
) -> Result<()> {
    let CameraFormatAtARate { format, .. } = connection.format;
    let picture_bytes = format.picture_bytes();
    let mut sample: Option<IMediaSample> = None;
    // SAFETY: the allocator is committed, and the sample's buffer is as long as it says it is.
    unsafe {
        connection
            .picture_allocator
            .GetBuffer(&mut sample, None, None, 0)?;
        let sample = sample.ok_or(VFW_E_BUFFER_OVERFLOW)?;
        if usize::try_from(sample.GetSize()).unwrap_or(0) < picture_bytes {
            return Err(VFW_E_BUFFER_OVERFLOW.into());
        }
        let buffer = std::slice::from_raw_parts_mut(sample.GetPointer()?, picture_bytes);
        if !picture.is_some_and(|picture| drawer.draw(picture, format, buffer)) {
            buffer.fill(128);
        }
        sample.SetActualDataLength(picture_bytes as i32)?;
        sample.SetSyncPoint(true)?;
        sample.SetDiscontinuity(is_the_first)?;
        let time_since_the_graph_ran =
            locked(&shared.stream_time)
                .as_ref()
                .and_then(|stream_time| {
                    let now = stream_time.reference_clock.GetTime().ok()?;
                    Some(now.saturating_sub(stream_time.started_at).max(0))
                });
        match time_since_the_graph_ran {
            Some(from) => {
                let until = from.saturating_add(interval);
                sample.SetTime(Some(&from), Some(&until))?;
            }
            None => sample.SetTime(None, None)?,
        }
        connection.picture_input.Receive(&sample)
    }
}
