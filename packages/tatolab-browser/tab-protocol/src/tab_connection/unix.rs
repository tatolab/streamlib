// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::VecDeque;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

/// The most descriptors one read takes in.
const MOST_DESCRIPTORS_RECEIVED_PER_READ: usize = 8;

/// One end of a tab's connection.
pub type TabConnection = UnixStream;

/// A descriptor lent to one message, which hands the other end a duplicate.
pub type DescriptorLentToAMessage = RawFd;

/// A descriptor a message brought.
pub type DescriptorAMessageBrought = OwnedFd;

/// Connect to the browser host listening at `endpoint`.
pub fn connect_to_the_browser_host(endpoint: &Path) -> std::io::Result<TabConnection> {
    UnixStream::connect(endpoint)
}

/// The host's end, taking tab connections at one socket.
pub struct TabConnectionListener(UnixListener);

impl TabConnectionListener {
    /// Listen at `endpoint`, replacing a socket file an earlier host left.
    pub fn bind(endpoint: &Path) -> std::io::Result<Self> {
        if let Some(directory) = endpoint.parent() {
            std::fs::create_dir_all(directory).map_err(|failure| {
                std::io::Error::new(
                    failure.kind(),
                    format!("{} could not be created: {failure}", directory.display()),
                )
            })?;
        }
        let _ = std::fs::remove_file(endpoint);
        UnixListener::bind(endpoint).map(Self)
    }

    /// The next node's connection.
    pub fn accept(&mut self) -> std::io::Result<TabConnection> {
        self.0.accept().map(|(connection, _)| connection)
    }
}

/// Both ends of a new connection.
#[cfg(any(test, feature = "test-support"))]
pub fn a_pair_of_tab_connections() -> std::io::Result<(TabConnection, TabConnection)> {
    UnixStream::pair()
}

pub(crate) fn shut_down_both_ways(connection: &TabConnection) {
    let _ = connection.shutdown(std::net::Shutdown::Both);
}

fn control_message_space(descriptor_count: usize) -> usize {
    // SAFETY: CMSG_SPACE only computes a size.
    unsafe { libc::CMSG_SPACE((descriptor_count * std::mem::size_of::<RawFd>()) as u32) as usize }
}

pub(crate) fn send_with_descriptors(
    connection: &mut TabConnection,
    bytes: &[u8],
    descriptors: &[RawFd],
) -> std::io::Result<usize> {
    let mut control = vec![0u8; control_message_space(descriptors.len())];
    let mut io_vector = libc::iovec {
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    // SAFETY: zeroed is a valid msghdr; every pointer set below outlives the
    // sendmsg call, and the control buffer is CMSG_SPACE for the descriptors.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut io_vector;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast();
    header.msg_controllen = control.len() as _;
    unsafe {
        let control_header = libc::CMSG_FIRSTHDR(&header);
        (*control_header).cmsg_level = libc::SOL_SOCKET;
        (*control_header).cmsg_type = libc::SCM_RIGHTS;
        (*control_header).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(descriptors) as u32) as _;
        std::ptr::copy_nonoverlapping(
            descriptors.as_ptr(),
            libc::CMSG_DATA(control_header).cast::<RawFd>(),
            descriptors.len(),
        );
    }
    loop {
        // SAFETY: the header names live buffers for the length of the call.
        let sent = unsafe { libc::sendmsg(connection.as_raw_fd(), &header, 0) };
        if sent >= 0 {
            return Ok(sent as usize);
        }
        let failure = std::io::Error::last_os_error();
        if failure.kind() != std::io::ErrorKind::Interrupted {
            return Err(failure);
        }
    }
}

pub(crate) fn receive_with_descriptors(
    connection: &mut TabConnection,
    buffer: &mut [u8],
    received_descriptors: &mut VecDeque<OwnedFd>,
) -> std::io::Result<usize> {
    let mut control = vec![0u8; control_message_space(MOST_DESCRIPTORS_RECEIVED_PER_READ)];
    let mut io_vector = libc::iovec {
        iov_base: buffer.as_mut_ptr().cast(),
        iov_len: buffer.len(),
    };
    // SAFETY: as in `send_with_descriptors`.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut io_vector;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast();
    header.msg_controllen = control.len() as _;
    #[cfg(target_os = "linux")]
    let flags = libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = 0;
    let read = loop {
        // SAFETY: the header names live buffers for the length of the call.
        let read = unsafe { libc::recvmsg(connection.as_raw_fd(), &mut header, flags) };
        if read >= 0 {
            break read as usize;
        }
        let failure = std::io::Error::last_os_error();
        if failure.kind() != std::io::ErrorKind::Interrupted {
            return Err(failure);
        }
    };
    // SAFETY: the kernel filled `control` up to `msg_controllen` with whole
    // control messages, which the CMSG macros walk.
    unsafe {
        let mut control_header = libc::CMSG_FIRSTHDR(&header);
        while !control_header.is_null() {
            if (*control_header).cmsg_level == libc::SOL_SOCKET
                && (*control_header).cmsg_type == libc::SCM_RIGHTS
            {
                let data_bytes = (*control_header).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let data = libc::CMSG_DATA(control_header).cast::<RawFd>();
                for index in 0..data_bytes / std::mem::size_of::<RawFd>() {
                    let descriptor = std::ptr::read_unaligned(data.add(index));
                    #[cfg(not(target_os = "linux"))]
                    libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC);
                    received_descriptors.push_back(OwnedFd::from_raw_fd(descriptor));
                }
            }
            control_header = libc::CMSG_NXTHDR(&header, control_header);
        }
    }
    Ok(read)
}
