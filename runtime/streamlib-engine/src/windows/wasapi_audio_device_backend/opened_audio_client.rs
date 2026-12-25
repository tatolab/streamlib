// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One WASAPI client open on one endpoint, in the format its stream keeps.

use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::sync::Arc;

use streamlib_runtime_client_contract::windows_event::create_an_event_signaled_until_reset;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
    IAudioClient, IAudioRenderClient, IMMDevice, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    WAVEFORMATEXTENSIBLE_0,
};
use windows::Win32::Media::KernelStreaming::{
    KSDATAFORMAT_SUBTYPE_PCM, SPEAKER_FRONT_CENTER, SPEAKER_FRONT_LEFT, SPEAKER_FRONT_RIGHT,
    WAVE_FORMAT_EXTENSIBLE,
};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoTaskMemFree};

use crate::core::context::{AudioSampleFormat, AudioStreamFormat, RequestedAudioStreamFormat};

use super::audio_endpoints::{DeviceAStreamOpens, WindowsAudioEndpoint, WindowsAudioEndpoints};
use super::{WasapiRefusal, WasapiStreamDirection};

/// WASAPI counts durations in 100-nanosecond units.
const HUNDRED_NANOSECOND_UNITS_PER_SECOND: i64 = 10_000_000;

/// How much a capture client holds for a thread that wakes late. It adds no delay: Windows hands
/// over each period as it ends.
const CAPTURE_BUFFER_IN_HUNDRED_NANOSECOND_UNITS: i64 = HUNDRED_NANOSECOND_UNITS_PER_SECOND / 5;

/// Asks Windows for the smallest buffer an event-driven playback client may have.
const SMALLEST_BUFFER_WINDOWS_ALLOWS: i64 = 0;

/// How much silence is kept queued on an output whose monitor is captured.
const SILENCE_BUFFER_IN_HUNDRED_NANOSECOND_UNITS: i64 = HUNDRED_NANOSECOND_UNITS_PER_SECOND;

/// What a stream asks of the device it opens.
#[derive(Debug, Clone, Copy)]
pub(super) enum FormatToOpenIn {
    /// The device's own rate and channels wherever the request names none.
    Requested(RequestedAudioStreamFormat),
    /// The format the stream already told its owner.
    TheStreamsOwn(AudioStreamFormat),
}

/// What moves samples on a client.
pub(super) enum WasapiTransferClient {
    Capture(IAudioCaptureClient),
    Playback(IAudioRenderClient),
}

/// A client open on one endpoint, stopped until [`Self::start`].
pub(super) struct OpenedAudioClient {
    audio_client: IAudioClient,
    pub(super) transfer_client: WasapiTransferClient,
    /// Windows signals it each time a period passes.
    pub(super) a_period_passed: Arc<OwnedHandle>,
    pub(super) stream_format: AudioStreamFormat,
    pub(super) buffer_sample_count: u32,
    pub(super) period_sample_count: u32,
    pub(super) endpoint_id: String,
    pub(super) endpoint_name: String,
    /// Whether it captures what an output plays.
    pub(super) captures_an_output: bool,
    /// Plays silence on the output this captures, so its monitor delivers while nothing plays.
    silence_on_the_captured_output: Option<SilenceOnAnOutput>,
}

// SAFETY: WASAPI's clients are free-threaded, and one thread at a time holds this.
unsafe impl Send for OpenedAudioClient {}

impl OpenedAudioClient {
    pub(super) fn open(
        endpoints: &WindowsAudioEndpoints,
        device: &DeviceAStreamOpens,
        direction: WasapiStreamDirection,
        format: FormatToOpenIn,
    ) -> Result<Self, WasapiRefusal> {
        let endpoint = endpoints.find(device, direction)?;
        Self::open_on(&endpoint, direction, format).map_err(|error| {
            WasapiRefusal::of_a_call(
                &format!("opening the audio {} device", direction.as_word()),
                &endpoint.name,
                &error,
            )
        })
    }

    fn open_on(
        endpoint: &WindowsAudioEndpoint,
        direction: WasapiStreamDirection,
        format: FormatToOpenIn,
    ) -> windows::core::Result<Self> {
        let captures_an_output =
            direction == WasapiStreamDirection::Capture && endpoint.is_an_output;
        let audio_client = a_client_on(&endpoint.device)?;
        let device_format = MixFormatOfADevice::of(&audio_client)?;
        let stream_format = match format {
            FormatToOpenIn::TheStreamsOwn(format) => format,
            FormatToOpenIn::Requested(requested) => {
                the_format_a_stream_opens_in(direction, requested, &device_format)
            }
        };
        let wave_format =
            wave_format_of(stream_format, &device_format).ok_or(AUDCLNT_E_UNSUPPORTED_FORMAT)?;
        let mut flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        if captures_an_output {
            flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        }
        let buffer_duration = match direction {
            WasapiStreamDirection::Capture => CAPTURE_BUFFER_IN_HUNDRED_NANOSECOND_UNITS,
            WasapiStreamDirection::Playback => SMALLEST_BUFFER_WINDOWS_ALLOWS,
        };
        let a_period_passed = Arc::new(create_an_event_signaled_until_reset()?);
        let mut device_period = 0;
        // SAFETY: a fresh client, a format and out-parameters that outlive the calls, and an event
        // the returned value keeps open for as long as the client.
        let buffer_sample_count = unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                flags,
                buffer_duration,
                0,
                (&raw const wave_format).cast(),
                None,
            )?;
            audio_client.SetEventHandle(HANDLE(a_period_passed.as_raw_handle()))?;
            audio_client.GetDevicePeriod(Some(&raw mut device_period), None)?;
            audio_client.GetBufferSize()?
        };
        let transfer_client = match direction {
            // SAFETY: the client is initialized in the direction the service belongs to.
            WasapiStreamDirection::Capture => {
                WasapiTransferClient::Capture(unsafe { audio_client.GetService() }?)
            }
            // SAFETY: as above.
            WasapiStreamDirection::Playback => {
                WasapiTransferClient::Playback(unsafe { audio_client.GetService() }?)
            }
        };
        let silence_on_the_captured_output = if captures_an_output {
            SilenceOnAnOutput::open(&endpoint.device)
                .inspect_err(|error| {
                    tracing::warn!(
                        device = %endpoint.name,
                        %error,
                        "WASAPI audio arm: could not play silence beside a captured output, whose \
                         monitor delivers nothing while nothing plays"
                    );
                })
                .ok()
        } else {
            None
        };
        Ok(Self {
            audio_client,
            transfer_client,
            a_period_passed,
            stream_format,
            buffer_sample_count,
            period_sample_count: samples_in_a_period(device_period, stream_format.sample_rate),
            endpoint_id: endpoint.id.clone(),
            endpoint_name: endpoint.name.clone(),
            captures_an_output,
            silence_on_the_captured_output,
        })
    }

    pub(super) fn start(&self) -> windows::core::Result<()> {
        if let Some(silence) = &self.silence_on_the_captured_output {
            silence.keep_queued()?;
            // SAFETY: an initialized client.
            unsafe { silence.audio_client.Start() }?;
        }
        // SAFETY: an initialized client.
        unsafe { self.audio_client.Start() }
    }

    /// Stop, and drop whatever is still buffered. A client whose device went away has nothing to
    /// stop, so a refusal is not reported.
    pub(super) fn stop(&self) {
        let clients = std::iter::once(&self.audio_client).chain(
            self.silence_on_the_captured_output
                .as_ref()
                .map(|silence| &silence.audio_client),
        );
        for audio_client in clients {
            // SAFETY: an initialized client.
            unsafe {
                let _ = audio_client.Stop();
                let _ = audio_client.Reset();
            }
        }
    }

    /// Samples buffered and not yet taken, which Windows refuses to say once the device is gone.
    pub(super) fn buffered_sample_count(&self) -> windows::core::Result<u32> {
        // SAFETY: an initialized client.
        unsafe { self.audio_client.GetCurrentPadding() }
    }

    /// Queue more silence on the output this captures, where it captures one.
    pub(super) fn keep_the_captured_output_awake(&self) -> windows::core::Result<()> {
        self.silence_on_the_captured_output
            .as_ref()
            .map_or(Ok(()), SilenceOnAnOutput::keep_queued)
    }
}

/// A playback client that plays nothing but silence.
struct SilenceOnAnOutput {
    audio_client: IAudioClient,
    render_client: IAudioRenderClient,
    buffer_sample_count: u32,
}

impl SilenceOnAnOutput {
    fn open(device: &IMMDevice) -> windows::core::Result<Self> {
        let audio_client = a_client_on(device)?;
        let device_format = MixFormatOfADevice::of(&audio_client)?;
        // SAFETY: a fresh client, and the device's own format, which outlives the call.
        unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                0,
                SILENCE_BUFFER_IN_HUNDRED_NANOSECOND_UNITS,
                0,
                device_format.wave_format,
                None,
            )?;
            Ok(Self {
                render_client: audio_client.GetService()?,
                buffer_sample_count: audio_client.GetBufferSize()?,
                audio_client,
            })
        }
    }

    fn keep_queued(&self) -> windows::core::Result<()> {
        // SAFETY: an initialized client; the buffer is given back as silence, unwritten.
        unsafe {
            let room = self
                .buffer_sample_count
                .saturating_sub(self.audio_client.GetCurrentPadding()?);
            if room > 0 {
                self.render_client.GetBuffer(room)?;
                self.render_client
                    .ReleaseBuffer(room, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            }
        }
        Ok(())
    }
}

fn a_client_on(device: &IMMDevice) -> windows::core::Result<IAudioClient> {
    // SAFETY: the device is a live interface.
    unsafe { device.Activate(CLSCTX_ALL, None) }
}

/// The format Windows mixes a device in, freed when this drops.
struct MixFormatOfADevice {
    wave_format: *mut WAVEFORMATEX,
}

impl MixFormatOfADevice {
    fn of(audio_client: &IAudioClient) -> windows::core::Result<Self> {
        // SAFETY: a live client; the format it allocates is freed below.
        unsafe { audio_client.GetMixFormat() }.map(|wave_format| Self { wave_format })
    }

    fn header(&self) -> WAVEFORMATEX {
        // SAFETY: Windows returned a format this owns; the struct is packed, so it is copied out.
        unsafe { self.wave_format.read_unaligned() }
    }

    /// Which speaker each channel is for, or 0 where the device does not say.
    fn channel_mask(&self) -> u32 {
        if u32::from(self.header().wFormatTag) != WAVE_FORMAT_EXTENSIBLE {
            return 0;
        }
        // SAFETY: the tag says the longer struct is what Windows allocated.
        unsafe {
            self.wave_format
                .cast::<WAVEFORMATEXTENSIBLE>()
                .read_unaligned()
        }
        .dwChannelMask
    }
}

impl Drop for MixFormatOfADevice {
    fn drop(&mut self) {
        // SAFETY: allocated by COM for this and freed once.
        unsafe { CoTaskMemFree(Some(self.wave_format.cast())) };
    }
}

/// The format a stream opens in: a capture stream in the device's own rate and channels, a
/// playback stream in what its request names and the device's own for the rest.
fn the_format_a_stream_opens_in(
    direction: WasapiStreamDirection,
    requested: RequestedAudioStreamFormat,
    device_format: &MixFormatOfADevice,
) -> AudioStreamFormat {
    let header = device_format.header();
    let devices_own = AudioStreamFormat {
        sample_rate: header.nSamplesPerSec,
        channels: u32::from(header.nChannels),
        sample_format: AudioSampleFormat::F32,
    };
    match direction {
        WasapiStreamDirection::Capture => devices_own,
        WasapiStreamDirection::Playback => AudioStreamFormat {
            sample_rate: requested.sample_rate.unwrap_or(devices_own.sample_rate),
            channels: requested.channels.unwrap_or(devices_own.channels),
            sample_format: requested.sample_format.unwrap_or(devices_own.sample_format),
        },
    }
}

/// `stream_format` as Windows spells it, or `None` where its fields cannot hold it.
fn wave_format_of(
    stream_format: AudioStreamFormat,
    device_format: &MixFormatOfADevice,
) -> Option<WAVEFORMATEXTENSIBLE> {
    let devices_own_channels = u32::from(device_format.header().nChannels);
    wave_format_with_speakers(
        stream_format,
        match stream_format.channels {
            channels if channels == devices_own_channels => device_format.channel_mask(),
            1 => SPEAKER_FRONT_CENTER,
            2 => SPEAKER_FRONT_LEFT | SPEAKER_FRONT_RIGHT,
            _ => 0,
        },
    )
}

pub(super) fn wave_format_with_speakers(
    stream_format: AudioStreamFormat,
    channel_mask: u32,
) -> Option<WAVEFORMATEXTENSIBLE> {
    const BYTES_AFTER_THE_HEADER: u16 =
        (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>()) as u16;
    let bits_per_sample = (stream_format.sample_format.bytes_per_sample() * 8) as u16;
    let channels = u16::try_from(stream_format.channels).ok()?;
    let bytes_per_frame =
        channels.checked_mul(stream_format.sample_format.bytes_per_sample() as u16)?;
    let bytes_per_second = stream_format
        .sample_rate
        .checked_mul(u32::from(bytes_per_frame))?;
    Some(WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels,
            nSamplesPerSec: stream_format.sample_rate,
            nAvgBytesPerSec: bytes_per_second,
            nBlockAlign: bytes_per_frame,
            wBitsPerSample: bits_per_sample,
            cbSize: BYTES_AFTER_THE_HEADER,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 {
            wValidBitsPerSample: bits_per_sample,
        },
        dwChannelMask: channel_mask,
        SubFormat: match stream_format.sample_format {
            AudioSampleFormat::F32 => KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
            AudioSampleFormat::I16 => KSDATAFORMAT_SUBTYPE_PCM,
        },
    })
}

/// Per-channel samples in a period of `device_period` 100-nanosecond units, never zero.
pub(super) fn samples_in_a_period(device_period: i64, sample_rate: u32) -> u32 {
    let samples = (device_period * i64::from(sample_rate)
        + HUNDRED_NANOSECOND_UNITS_PER_SECOND / 2)
        / HUNDRED_NANOSECOND_UNITS_PER_SECOND;
    u32::try_from(samples).unwrap_or(0).max(1)
}
