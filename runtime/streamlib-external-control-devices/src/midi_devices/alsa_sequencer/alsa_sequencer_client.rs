// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One client of ALSA's sequencer, over the entry points of `libasound.so.2`.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::sync::OnceLock;

use libloading::Library;

use super::super::MidiDevicesUnavailable;
use super::sequencer_event::{SequencerAddress, SequencerEvent};

const ALSA_LIBRARY_SONAME: &str = "libasound.so.2";

const CLIENT_NAME: &CStr = c"Tatolab";

/// `SND_SEQ_OPEN_DUPLEX`.
const OPEN_DUPLEX: c_int = 3;
/// `SND_SEQ_NONBLOCK`.
const OPEN_NONBLOCK: c_int = 1;
/// `SND_SEQ_PORT_CAP_READ | SND_SEQ_PORT_CAP_SUBS_READ`: a port others may hear.
const CAN_BE_HEARD: c_uint = 1 | (1 << 5);
/// `SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_SUBS_WRITE`: a port others may send to.
const CAN_BE_SENT_TO: c_uint = (1 << 1) | (1 << 6);
/// `SND_SEQ_PORT_CAP_WRITE | SND_SEQ_PORT_CAP_NO_EXPORT`: this client's own port, which takes what
/// it subscribes to and which no other program is offered.
const OWN_PORT_CAPABILITIES: c_uint = (1 << 1) | (1 << 7);
/// `SND_SEQ_PORT_TYPE_APPLICATION`.
const PORT_TYPE_APPLICATION: c_uint = 1 << 20;
/// `SND_SEQ_CLIENT_SYSTEM`.
const SYSTEM_CLIENT: c_int = 0;

macro_rules! alsa_sequencer_entry_points {
    ($($(#[$doc:meta])* $field:ident = $symbol:ident($($argument:ty),*) $(-> $answer:ty)?;)+) => {
        /// The entry points this client calls, each found once.
        struct AlsaSequencerLibrary {
            $($(#[$doc])* $field: unsafe extern "C" fn($($argument),*) $(-> $answer)?,)+
            _library: Library,
        }

        impl AlsaSequencerLibrary {
            fn open() -> Result<Self, libloading::Error> {
                // SAFETY: `libasound` runs no code as it loads that asks anything of its opener.
                let library = unsafe { Library::new(ALSA_LIBRARY_SONAME) }?;
                Ok(Self {
                    // SAFETY: each type is the prototype `<alsa/asoundlib.h>` declares, and the
                    // library is held beside the entry points found in it.
                    $($field: *unsafe {
                        library.get(concat!(stringify!($symbol), "\0").as_bytes())
                    }?,)+
                    _library: library,
                })
            }
        }
    };
}

alsa_sequencer_entry_points! {
    error_words = snd_strerror(c_int) -> *const c_char;
    open_client = snd_seq_open(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
    close_client = snd_seq_close(*mut c_void) -> c_int;
    set_client_name = snd_seq_set_client_name(*mut c_void, *const c_char) -> c_int;
    client_id = snd_seq_client_id(*mut c_void) -> c_int;
    create_port = snd_seq_create_simple_port(*mut c_void, *const c_char, c_uint, c_uint) -> c_int;
    connect_from = snd_seq_connect_from(*mut c_void, c_int, c_int, c_int) -> c_int;
    event_input = snd_seq_event_input(*mut c_void, *mut *mut SequencerEvent) -> c_int;
    event_output_direct = snd_seq_event_output_direct(*mut c_void, *mut SequencerEvent) -> c_int;
    poll_descriptor_count = snd_seq_poll_descriptors_count(*mut c_void, libc::c_short) -> c_int;
    poll_descriptors = snd_seq_poll_descriptors(*mut c_void, *mut libc::pollfd, c_uint, libc::c_short) -> c_int;
    client_info_new = snd_seq_client_info_malloc(*mut *mut c_void) -> c_int;
    client_info_free = snd_seq_client_info_free(*mut c_void);
    client_info_set_client = snd_seq_client_info_set_client(*mut c_void, c_int);
    client_info_client = snd_seq_client_info_get_client(*const c_void) -> c_int;
    client_info_name = snd_seq_client_info_get_name(*mut c_void) -> *const c_char;
    client_info_process = snd_seq_client_info_get_pid(*const c_void) -> c_int;
    next_client = snd_seq_query_next_client(*mut c_void, *mut c_void) -> c_int;
    port_info_new = snd_seq_port_info_malloc(*mut *mut c_void) -> c_int;
    port_info_free = snd_seq_port_info_free(*mut c_void);
    port_info_set_client = snd_seq_port_info_set_client(*mut c_void, c_int);
    port_info_set_port = snd_seq_port_info_set_port(*mut c_void, c_int);
    port_info_port = snd_seq_port_info_get_port(*const c_void) -> c_int;
    port_info_name = snd_seq_port_info_get_name(*const c_void) -> *const c_char;
    port_info_capabilities = snd_seq_port_info_get_capability(*const c_void) -> c_uint;
    next_port = snd_seq_query_next_port(*mut c_void, *mut c_void) -> c_int;
}

/// `libasound`, opened the first time it is asked for and kept.
fn the_alsa_library() -> Result<&'static AlsaSequencerLibrary, MidiDevicesUnavailable> {
    static OPENED: OnceLock<Result<AlsaSequencerLibrary, String>> = OnceLock::new();
    OPENED
        .get_or_init(|| AlsaSequencerLibrary::open().map_err(|refused| refused.to_string()))
        .as_ref()
        .map_err(|refused| {
            MidiDevicesUnavailable(format!(
                "MIDI on Linux goes through ALSA's {ALSA_LIBRARY_SONAME}, which did not open: \
                 {refused}"
            ))
        })
}

/// One port of a device, or of a program that offers MIDI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SequencerPort {
    pub(super) address: SequencerAddress,
    pub(super) name: String,
    pub(super) sends: bool,
    pub(super) takes: bool,
}

/// An open sequencer client with one port of its own.
pub(super) struct AlsaSequencerClient {
    alsa: &'static AlsaSequencerLibrary,
    sequencer: *mut c_void,
    address: SequencerAddress,
}

// SAFETY: a `snd_seq_t` is bound to no thread; it may be used by one at a time, which its one
// owner keeps to.
unsafe impl Send for AlsaSequencerClient {}

/// What a client takes from its queue.
pub(super) enum NextEvent {
    Delivered(SequencerEvent),
    /// The queue was full, so some events never reached it.
    SomeWereLost,
}

impl AlsaSequencerClient {
    pub(super) fn open() -> Result<Self, MidiDevicesUnavailable> {
        let alsa = the_alsa_library()?;
        let mut sequencer = std::ptr::null_mut();
        // SAFETY: the out-pointer and the name both outlive the call.
        let opened = unsafe {
            (alsa.open_client)(
                &raw mut sequencer,
                c"default".as_ptr(),
                OPEN_DUPLEX,
                OPEN_NONBLOCK,
            )
        };
        or_why_alsa_refused(alsa, "ALSA's MIDI sequencer did not open", opened)?;
        let mut client = Self {
            alsa,
            sequencer,
            address: SequencerAddress::default(),
        };
        // SAFETY: an open sequencer, and names that outlive the calls.
        let (named, id, port) = unsafe {
            (
                (alsa.set_client_name)(sequencer, CLIENT_NAME.as_ptr()),
                (alsa.client_id)(sequencer),
                (alsa.create_port)(
                    sequencer,
                    CLIENT_NAME.as_ptr(),
                    OWN_PORT_CAPABILITIES,
                    PORT_TYPE_APPLICATION,
                ),
            )
        };
        or_why_alsa_refused(alsa, "ALSA's MIDI sequencer took no name", named)?;
        client.address = SequencerAddress {
            client: the_byte(or_why_alsa_refused(
                alsa,
                "ALSA's MIDI sequencer gave no client",
                id,
            )?),
            port: the_byte(or_why_alsa_refused(
                alsa,
                "ALSA's MIDI sequencer made no port",
                port,
            )?),
        };
        Ok(client)
    }

    /// Have every event of `port` delivered to this client, if it is not already.
    pub(super) fn hear(&self, port: SequencerAddress) -> Result<(), MidiDevicesUnavailable> {
        // SAFETY: an open sequencer and plain numbers.
        let connected = unsafe {
            (self.alsa.connect_from)(
                self.sequencer,
                c_int::from(self.address.port),
                c_int::from(port.client),
                c_int::from(port.port),
            )
        };
        if connected == -libc::EBUSY {
            return Ok(());
        }
        or_why_alsa_refused(
            self.alsa,
            "ALSA's MIDI sequencer did not connect a port",
            connected,
        )
        .map(drop)
    }

    /// Send `event` to `port` at once.
    pub(super) fn send_now(
        &self,
        event: &SequencerEvent,
        port: SequencerAddress,
    ) -> Result<(), MidiDevicesUnavailable> {
        let mut event = *event;
        event.source = self.address;
        event.destination = port;
        // SAFETY: an open sequencer and an event of no pointer, held for the call.
        let sent = unsafe { (self.alsa.event_output_direct)(self.sequencer, &raw mut event) };
        or_why_alsa_refused(self.alsa, "ALSA's MIDI sequencer sent nothing", sent).map(drop)
    }

    /// The next event delivered to this client; `None` when none waits.
    pub(super) fn take_the_next_event(&self) -> Option<NextEvent> {
        let mut event = std::ptr::null_mut();
        // SAFETY: an open sequencer and an out-pointer held for the call.
        let taken = unsafe { (self.alsa.event_input)(self.sequencer, &raw mut event) };
        if taken == -libc::ENOSPC {
            return Some(NextEvent::SomeWereLost);
        }
        if taken < 0 {
            return None;
        }
        // SAFETY: null, or an event the sequencer holds until the next call on it.
        unsafe { event.as_ref() }.copied().map(NextEvent::Delivered)
    }

    /// What to wait on for the next event.
    pub(super) fn poll_descriptors(&self) -> Vec<libc::pollfd> {
        // SAFETY: an open sequencer.
        let count =
            unsafe { (self.alsa.poll_descriptor_count)(self.sequencer, libc::POLLIN) }.max(0);
        let mut descriptors = vec![
            libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0,
            };
            count.unsigned_abs() as usize
        ];
        // SAFETY: an open sequencer, and room for as many descriptors as it is told of.
        let filled = unsafe {
            (self.alsa.poll_descriptors)(
                self.sequencer,
                descriptors.as_mut_ptr(),
                count.unsigned_abs(),
                libc::POLLIN,
            )
        };
        descriptors.truncate(filled.max(0).unsigned_abs() as usize);
        descriptors
    }

    /// Every port that can be heard or sent to now, of each device and of each other program.
    pub(super) fn ports_of_devices(&self) -> Vec<SequencerPort> {
        let alsa = self.alsa;
        let (Some(client_info), Some(port_info)) = (
            AlsaInfo::new(alsa.client_info_new, alsa.client_info_free),
            AlsaInfo::new(alsa.port_info_new, alsa.port_info_free),
        ) else {
            return Vec::new();
        };
        let mut ports = Vec::new();
        // SAFETY: an open sequencer and two infos of its own library, held until the walk ends. A
        // name is read before the call that replaces it.
        unsafe {
            (alsa.client_info_set_client)(client_info.pointer, -1);
            while (alsa.next_client)(self.sequencer, client_info.pointer) >= 0 {
                let client = (alsa.client_info_client)(client_info.pointer);
                let is_this_program =
                    u32::try_from((alsa.client_info_process)(client_info.pointer))
                        .is_ok_and(|process| process == std::process::id());
                if client == SYSTEM_CLIENT || is_this_program {
                    continue;
                }
                let client_name = text_at((alsa.client_info_name)(client_info.pointer));
                (alsa.port_info_set_client)(port_info.pointer, client);
                (alsa.port_info_set_port)(port_info.pointer, -1);
                while (alsa.next_port)(self.sequencer, port_info.pointer) >= 0 {
                    let capabilities = (alsa.port_info_capabilities)(port_info.pointer);
                    let port = SequencerPort {
                        address: SequencerAddress {
                            client: the_byte(client),
                            port: the_byte((alsa.port_info_port)(port_info.pointer)),
                        },
                        name: the_name_of_a_port(
                            &client_name,
                            &text_at((alsa.port_info_name)(port_info.pointer)),
                        ),
                        sends: capabilities & CAN_BE_HEARD == CAN_BE_HEARD,
                        takes: capabilities & CAN_BE_SENT_TO == CAN_BE_SENT_TO,
                    };
                    if port.sends || port.takes {
                        ports.push(port);
                    }
                }
            }
        }
        ports
    }
}

impl Drop for AlsaSequencerClient {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, and closed once.
        unsafe { (self.alsa.close_client)(self.sequencer) };
    }
}

/// An info structure `libasound` allocates and frees.
struct AlsaInfo {
    pointer: *mut c_void,
    free: unsafe extern "C" fn(*mut c_void),
}

impl AlsaInfo {
    fn new(
        allocate: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
        free: unsafe extern "C" fn(*mut c_void),
    ) -> Option<Self> {
        let mut pointer = std::ptr::null_mut();
        // SAFETY: an out-pointer held for the call.
        let allocated = unsafe { allocate(&raw mut pointer) };
        (allocated >= 0 && !pointer.is_null()).then_some(Self { pointer, free })
    }
}

impl Drop for AlsaInfo {
    fn drop(&mut self) {
        // SAFETY: allocated by the library whose `free` this is, and freed once.
        unsafe { (self.free)(self.pointer) };
    }
}

/// `answer`, or `what` failed in ALSA's words when it is an error.
fn or_why_alsa_refused(
    alsa: &AlsaSequencerLibrary,
    what: &str,
    answer: c_int,
) -> Result<c_int, MidiDevicesUnavailable> {
    if answer >= 0 {
        return Ok(answer);
    }
    // SAFETY: takes any number, and answers a string the library keeps.
    let why = unsafe { text_at((alsa.error_words)(answer)) };
    Err(MidiDevicesUnavailable(format!("{what}: {why}")))
}

/// The text at `text`; empty for null.
///
/// # Safety
///
/// `text` is null or ends at a zero, and is not changed during the call.
unsafe fn text_at(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: as the caller holds to.
    unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

/// A client or port number, which the sequencer keeps within a byte.
fn the_byte(number: c_int) -> u8 {
    u8::try_from(number).unwrap_or(u8::MAX)
}

/// The name a port is known by: its own, after its client's unless it begins with that.
fn the_name_of_a_port(client: &str, port: &str) -> String {
    if port.starts_with(client) {
        port.to_owned()
    } else {
        format!("{client} {port}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_is_named_after_its_client_once() {
        assert_eq!(
            the_name_of_a_port("nanoKONTROL2", "nanoKONTROL2 _ CTRL"),
            "nanoKONTROL2 _ CTRL"
        );
        assert_eq!(
            the_name_of_a_port("Launchpad X", "LPX MIDI"),
            "Launchpad X LPX MIDI"
        );
    }

    #[test]
    fn a_machine_with_no_sequencer_says_why_or_lists_its_ports() {
        match AlsaSequencerClient::open() {
            Ok(client) => assert!(
                client
                    .ports_of_devices()
                    .iter()
                    .all(|port| port.sends || port.takes)
            ),
            Err(unavailable) => assert!(unavailable.to_string().contains("ALSA"), "{unavailable}"),
        }
    }
}
