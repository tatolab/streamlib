// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One duplex byte channel between a process and a child it started, over a Windows named pipe,
//! reading and writing as a connected `UnixStream` does.

use std::hash::{BuildHasher as _, Hasher as _};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt as _;
use std::os::windows::io::{AsRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED,
    ERROR_PIPE_NOT_CONNECTED,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_OVERLAPPED, ReadFile, SECURITY_IDENTIFICATION, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, GetNamedPipeClientProcessId};
use windows_sys::Win32::System::Threading::INFINITE;

use crate::windows_event::{
    create_an_event_signaled_until_reset, signal_the_event, wait_for_the_first_of,
};
use crate::windows_named_pipe::{
    NamedPipeInstance, create_a_named_pipe_only_this_user_opens,
    every_instance_of_the_named_pipe_is_busy, is_the_named_pipe_closed_and_drained,
    refuse_a_named_pipe_another_user_owns,
};

/// The most bytes given to Windows in one write, so a write timeout measures how long the reader
/// has taken nothing rather than how long it takes a whole message.
const MOST_BYTES_WRITTEN_AT_ONCE: usize = 16 * 1024;

const PAUSE_BETWEEN_TRIES_FOR_A_FREE_INSTANCE: Duration = Duration::from_millis(1);

/// One end of a duplex byte channel over a named pipe.
///
/// A clone is the same end: they share the timeouts, and shutting one down shuts them all. The
/// other end reads what was written before the shutdown and then the end of the channel.
#[derive(Debug)]
pub struct NamedPipeStream {
    end: Arc<OneEndOfTheChannel>,
    /// Signaled as this handle's own read or write completes.
    operation_completed: OwnedHandle,
}

#[derive(Debug)]
struct OneEndOfTheChannel {
    /// `None` once shut down. An operation under way holds it open until it is canceled.
    pipe: Mutex<Option<Arc<OpenPipe>>>,
    was_shut_down: OwnedHandle,
    read_timeout_milliseconds: AtomicU32,
    write_timeout_milliseconds: AtomicU32,
}

#[derive(Debug)]
struct OpenPipe {
    handle: OwnedHandle,
    client_awaited: Option<ClientAwaited>,
}

/// The connection of the one client a pipe is served to.
struct ClientAwaited {
    connected: OwnedHandle,
    /// Written by Windows as the client connects, so it stays where it is until then.
    connecting: Box<OVERLAPPED>,
    process_that_connects: OnceLock<OwnedHandle>,
}

// SAFETY: `connecting` is written by Windows alone, and read only once `connected` is signaled.
unsafe impl Send for ClientAwaited {}
// SAFETY: as above.
unsafe impl Sync for ClientAwaited {}

impl std::fmt::Debug for ClientAwaited {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ClientAwaited")
            .field("connected", &self.connected)
            .field("process_that_connects", &self.process_that_connects)
            .finish_non_exhaustive()
    }
}

impl NamedPipeStream {
    /// Serve a channel to one client, and the pipe's path, which no other process can guess, for
    /// [`Self::connect`]. A read or write waits for the client, within its own timeout.
    ///
    /// The calling thread must live until the client connects, as Windows gives up on the
    /// connection with the thread that began it.
    pub fn serve_to_one_client() -> io::Result<(Self, PathBuf)> {
        let path = a_pipe_path_no_other_process_guesses("tatolab-channel");
        let stream = Self::serve_one_client_at(&path, NamedPipeInstance::TheFirst)?;
        Ok((stream, path))
    }

    /// Serve `instance` of the pipe `path` to the next client that connects there. A read or
    /// write waits for the client, within its own timeout.
    ///
    /// The calling thread must live until the client connects, as Windows gives up on the
    /// connection with the thread that began it.
    pub fn serve_one_client_at(path: &Path, instance: NamedPipeInstance) -> io::Result<Self> {
        let handle = create_a_named_pipe_only_this_user_opens(path, instance)?;
        let connected = create_an_event_signaled_until_reset()?;
        let mut connecting = Box::new(OVERLAPPED {
            hEvent: connected.as_raw_handle(),
            ..Default::default()
        });
        // SAFETY: the pipe is open for overlapped use, and `connecting` outlives the operation:
        // `OpenPipe` cancels it before letting go.
        if unsafe { ConnectNamedPipe(handle.as_raw_handle(), &mut *connecting) } == 0 {
            match last_error_code() {
                ERROR_IO_PENDING => {}
                // The client connected between the two calls, which signals nothing.
                ERROR_PIPE_CONNECTED => signal_the_event(&connected)?,
                refused => return Err(io::Error::from_raw_os_error(refused as i32)),
            }
        }
        Self::over(OpenPipe {
            handle,
            client_awaited: Some(ClientAwaited {
                connected,
                connecting,
                process_that_connects: OnceLock::new(),
            }),
        })
    }

    /// Connect to the channel a process of this same user serves at `path`.
    pub fn connect(path: &Path) -> io::Result<Self> {
        let pipe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(FILE_FLAG_OVERLAPPED)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)?;
        refuse_a_named_pipe_another_user_owns(&pipe)?;
        Self::over(OpenPipe {
            handle: pipe.into(),
            client_awaited: None,
        })
    }

    /// [`Self::connect`], waiting up to `longest_wait` for an instance of the pipe that serves no
    /// client yet.
    pub fn connect_once_an_instance_is_free(
        path: &Path,
        longest_wait: Duration,
    ) -> io::Result<Self> {
        let gives_up_at = Instant::now() + longest_wait;
        loop {
            match Self::connect(path) {
                Err(failure)
                    if every_instance_of_the_named_pipe_is_busy(&failure)
                        && Instant::now() < gives_up_at =>
                {
                    std::thread::sleep(PAUSE_BETWEEN_TRIES_FOR_A_FREE_INSTANCE);
                }
                settled => return settled,
            }
        }
    }

    /// Connect to the host at `path` that every project of the machine shares, giving it a few
    /// seconds to take the connection.
    pub fn connect_to_a_host_projects_share(path: &Path) -> io::Result<Self> {
        const LONGEST_WAIT_FOR_THE_HOST: Duration = Duration::from_secs(5);
        Self::connect_once_an_instance_is_free(path, LONGEST_WAIT_FOR_THE_HOST)
    }

    /// Both ends of a new channel.
    pub fn pair() -> io::Result<(Self, Self)> {
        let (served, path) = Self::serve_to_one_client()?;
        let connected = Self::connect(&path)?;
        Ok((served, connected))
    }

    /// End the wait for a client once `process`, the only one told the path, has ended: the
    /// channel then reads as closed.
    pub fn wait_for_a_client_only_while_this_process_runs(
        &self,
        process: OwnedHandle,
    ) -> io::Result<()> {
        if let Some(pipe) = self.end.open_pipe()
            && let Some(client_awaited) = &pipe.client_awaited
        {
            client_awaited
                .process_that_connects
                .set(process)
                .map_err(|_| io::Error::other("the process that connects is already named"))?;
        }
        Ok(())
    }

    /// Wait up to `longest_wait` for the client this end is served to, failing with
    /// [`io::ErrorKind::TimedOut`] while it has not connected and with
    /// [`io::ErrorKind::BrokenPipe`] once it never will.
    pub fn wait_until_the_client_connects(&self, longest_wait: Duration) -> io::Result<()> {
        let pipe = self.end.open_pipe().ok_or_else(the_channel_is_shut_down)?;
        let deadline = Deadline::after(milliseconds_rounded_up(longest_wait));
        self.wait_for_the_client(&pipe, &deadline)
    }

    /// The process that connected to this end, as Windows names it.
    pub fn process_id_of_the_client(&self) -> io::Result<u32> {
        let pipe = self.end.open_pipe().ok_or_else(the_channel_is_shut_down)?;
        let mut process_id = 0u32;
        // SAFETY: the handle is an open pipe, and the out-pointer is to a live local.
        let named =
            unsafe { GetNamedPipeClientProcessId(pipe.handle.as_raw_handle(), &mut process_id) };
        if named == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(process_id)
    }

    fn over(pipe: OpenPipe) -> io::Result<Self> {
        Self::of_the_end(Arc::new(OneEndOfTheChannel {
            pipe: Mutex::new(Some(Arc::new(pipe))),
            was_shut_down: create_an_event_signaled_until_reset()?,
            read_timeout_milliseconds: AtomicU32::new(INFINITE),
            write_timeout_milliseconds: AtomicU32::new(INFINITE),
        }))
    }

    fn of_the_end(end: Arc<OneEndOfTheChannel>) -> io::Result<Self> {
        Ok(Self {
            end,
            operation_completed: create_an_event_signaled_until_reset()?,
        })
    }

    /// This same end, for another thread to read or write.
    pub fn try_clone(&self) -> io::Result<Self> {
        Self::of_the_end(Arc::clone(&self.end))
    }

    /// Close this end for every clone, ending a read or write under way.
    pub fn shut_down_both_ways(&self) {
        drop(self.end.pipe_slot().take());
        // An event this end owns is always open to be signaled.
        let _ = signal_the_event(&self.end.was_shut_down);
    }

    /// How long a read waits for a byte before it fails with [`io::ErrorKind::TimedOut`].
    pub fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        keep_the_timeout(&self.end.read_timeout_milliseconds, timeout)
    }

    /// How long a write waits while the other end takes nothing before it fails with
    /// [`io::ErrorKind::TimedOut`].
    pub fn set_write_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        keep_the_timeout(&self.end.write_timeout_milliseconds, timeout)
    }

    /// Run one overlapped operation, begun by `begin` on the pipe, to the bytes it moved.
    fn run_to_completion(
        &self,
        pipe: &OpenPipe,
        timeout_milliseconds: u32,
        begin: impl FnOnce(RawHandle, *mut OVERLAPPED) -> i32,
    ) -> io::Result<usize> {
        let deadline = Deadline::after(timeout_milliseconds);
        self.wait_for_the_client(pipe, &deadline)?;
        let mut operation = OVERLAPPED {
            hEvent: self.operation_completed.as_raw_handle(),
            ..Default::default()
        };
        let handle = pipe.handle.as_raw_handle();
        if begin(handle, &mut operation) == 0 {
            let refused = last_error_code();
            if refused != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(refused as i32));
            }
        }
        let waited = wait_for_the_first_of(
            &[&self.operation_completed, &self.end.was_shut_down],
            deadline.milliseconds_left(),
        );
        if !matches!(waited, Ok(Some(0))) {
            // SAFETY: the handle is open and `operation` is the one just begun on it.
            unsafe { CancelIoEx(handle, &operation) };
        }
        let mut moved = 0;
        // Waits out the cancellation, after which Windows no longer writes to `operation` or the
        // buffer. An operation that completed first still counts.
        // SAFETY: the handle is open, and both pointers are to live locals.
        let completed = unsafe { GetOverlappedResult(handle, &operation, &mut moved, 1) } != 0;
        if completed {
            return Ok(moved as usize);
        }
        let failure = io::Error::last_os_error();
        match waited? {
            Some(0) => Err(failure),
            Some(_) => Err(the_channel_is_shut_down()),
            None => Err(io::ErrorKind::TimedOut.into()),
        }
    }

    fn wait_for_the_client(&self, pipe: &OpenPipe, deadline: &Deadline) -> io::Result<()> {
        let Some(client_awaited) = &pipe.client_awaited else {
            return Ok(());
        };
        let mut waited_on = vec![&client_awaited.connected, &self.end.was_shut_down];
        waited_on.extend(client_awaited.process_that_connects.get());
        match wait_for_the_first_of(&waited_on, deadline.milliseconds_left())? {
            Some(0) => Ok(()),
            Some(1) => Err(the_channel_is_shut_down()),
            Some(_) => Err(io::ErrorKind::BrokenPipe.into()),
            None => Err(io::ErrorKind::TimedOut.into()),
        }
    }
}

impl Read for NamedPipeStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let most_bytes = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
        if most_bytes == 0 {
            return Ok(0);
        }
        loop {
            let Some(pipe) = self.end.open_pipe() else {
                return Ok(0);
            };
            let timeout_milliseconds = self.end.read_timeout_milliseconds.load(Ordering::Relaxed);
            let read = self.run_to_completion(&pipe, timeout_milliseconds, |handle, operation| {
                // SAFETY: the buffer and `operation` outlive the read, which
                // `run_to_completion` waits out.
                unsafe {
                    ReadFile(
                        handle,
                        buffer.as_mut_ptr(),
                        most_bytes,
                        std::ptr::null_mut(),
                        operation,
                    )
                }
            });
            match read {
                // An empty write of the other end reads as no bytes, and ends nothing.
                Ok(0) if !is_the_named_pipe_closed_and_drained(&pipe.handle) => {}
                Err(failure) if says_the_channel_is_closed(&failure) => return Ok(0),
                read => return read,
            }
        }
    }
}

impl Write for NamedPipeStream {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let bytes = bytes.get(..MOST_BYTES_WRITTEN_AT_ONCE).unwrap_or(bytes);
        if bytes.is_empty() {
            return Ok(0);
        }
        let Some(pipe) = self.end.open_pipe() else {
            return Err(the_channel_is_shut_down());
        };
        let timeout_milliseconds = self.end.write_timeout_milliseconds.load(Ordering::Relaxed);
        self.run_to_completion(&pipe, timeout_milliseconds, |handle, operation| {
            // SAFETY: the bytes and `operation` outlive the write, which `run_to_completion`
            // waits out.
            unsafe {
                WriteFile(
                    handle,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                    std::ptr::null_mut(),
                    operation,
                )
            }
        })
        .map_err(|failure| {
            if says_the_channel_is_closed(&failure) {
                io::Error::new(io::ErrorKind::BrokenPipe, failure)
            } else {
                failure
            }
        })
    }

    /// Nothing is held back: each write reaches the pipe before it returns.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl OneEndOfTheChannel {
    fn pipe_slot(&self) -> MutexGuard<'_, Option<Arc<OpenPipe>>> {
        self.pipe
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn open_pipe(&self) -> Option<Arc<OpenPipe>> {
        self.pipe_slot().clone()
    }
}

impl Drop for OpenPipe {
    fn drop(&mut self) {
        let Some(client_awaited) = &self.client_awaited else {
            return;
        };
        let handle = self.handle.as_raw_handle();
        let connecting: *const OVERLAPPED = &*client_awaited.connecting;
        let mut moved = 0;
        // SAFETY: the pipe is open, and `connecting` is the connect begun on it, which Windows
        // no longer writes to once the second call returns. A connect that has completed is
        // canceled to no effect.
        unsafe {
            CancelIoEx(handle, connecting);
            GetOverlappedResult(handle, connecting, &mut moved, 1);
        }
    }
}

/// When a wait gives up, `None` for never.
struct Deadline(Option<Instant>);

impl Deadline {
    fn after(timeout_milliseconds: u32) -> Self {
        Self(
            (timeout_milliseconds != INFINITE)
                .then(|| Instant::now() + Duration::from_millis(u64::from(timeout_milliseconds))),
        )
    }

    fn milliseconds_left(&self) -> u32 {
        self.0.map_or(INFINITE, |deadline| {
            milliseconds_rounded_up(deadline.saturating_duration_since(Instant::now()))
        })
    }
}

fn milliseconds_rounded_up(duration: Duration) -> u32 {
    u32::try_from(duration.as_nanos().div_ceil(1_000_000)).unwrap_or(INFINITE - 1)
}

fn keep_the_timeout(kept: &AtomicU32, timeout: Option<Duration>) -> io::Result<()> {
    if timeout == Some(Duration::ZERO) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    kept.store(
        timeout.map_or(INFINITE, milliseconds_rounded_up),
        Ordering::Relaxed,
    );
    Ok(())
}

fn last_error_code() -> u32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
}

fn the_channel_is_shut_down() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "this end was shut down")
}

fn says_the_channel_is_closed(failure: &io::Error) -> bool {
    failure.kind() == io::ErrorKind::BrokenPipe
        || failure.raw_os_error().is_some_and(|code| {
            [ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_PIPE_NOT_CONNECTED].contains(&(code as u32))
        })
}

/// The serving end of a pipe path any number of clients connect to, one after another or at once.
#[derive(Debug)]
pub struct NamedPipeListener {
    path: PathBuf,
    awaiting_the_next_client: NamedPipeStream,
}

impl NamedPipeListener {
    /// Listen at `path`, refused while any process serves a pipe of that name.
    ///
    /// The calling thread must be the one that accepts, as Windows gives up on a connection with
    /// the thread that began waiting for it.
    pub fn bind(path: &Path) -> io::Result<Self> {
        Self::listen_from(path, NamedPipeInstance::TheFirst)
    }

    /// Listen at `path` in the place of a server that ended, whose clients may still have their
    /// ends open: a pipe keeps its name until the last of them closes. For a path
    /// [`a_pipe_path_no_other_process_guesses`] made, since another server of it is not noticed.
    ///
    /// The calling thread must be the one that accepts, as for [`Self::bind`].
    pub fn bind_in_the_place_of_a_server_that_ended(path: &Path) -> io::Result<Self> {
        Self::listen_from(path, NamedPipeInstance::OneMore)
    }

    fn listen_from(path: &Path, first_served: NamedPipeInstance) -> io::Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            awaiting_the_next_client: NamedPipeStream::serve_one_client_at(path, first_served)?,
        })
    }

    /// The next client's connection, `None` when none came within `longest_wait`.
    pub fn accept_within(&mut self, longest_wait: Duration) -> io::Result<Option<NamedPipeStream>> {
        match self
            .awaiting_the_next_client
            .wait_until_the_client_connects(longest_wait)
        {
            Ok(()) => {}
            Err(failure) if failure.kind() == io::ErrorKind::TimedOut => return Ok(None),
            Err(failure) => return Err(failure),
        }
        let next_instance =
            NamedPipeStream::serve_one_client_at(&self.path, NamedPipeInstance::OneMore)?;
        Ok(Some(std::mem::replace(
            &mut self.awaiting_the_next_client,
            next_instance,
        )))
    }

    /// The next client, however long it takes to come.
    pub fn accept(&mut self) -> io::Result<NamedPipeStream> {
        const ONE_WAIT_FOR_A_CLIENT: Duration = Duration::from_secs(60 * 60);
        loop {
            if let Some(connection) = self.accept_within(ONE_WAIT_FOR_A_CLIENT)? {
                return Ok(connection);
            }
        }
    }
}

/// The path of a pipe this process may serve, named after `what_it_is_for` and unlike any other.
pub fn a_pipe_path_no_other_process_guesses(what_it_is_for: &str) -> PathBuf {
    PathBuf::from(format!(
        r"\\.\pipe\{}",
        a_name_no_other_process_guesses(what_it_is_for)
    ))
}

/// A name for something Windows names machine-wide, starting with `what_it_is_for` and unlike any
/// other.
pub fn a_name_no_other_process_guesses(what_it_is_for: &str) -> String {
    let a_random_number = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    format!(
        "{what_it_is_for}-{}-{:016x}{:016x}",
        std::process::id(),
        a_random_number(),
        a_random_number()
    )
}

#[cfg(test)]
mod tests;
