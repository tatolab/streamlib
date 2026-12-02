// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! Telling a page that plays none of its wired audio apart from a broken one.
//!
//! A page hears a wired element of `audio_in` only once it plays the track
//! `window.tatolab.inputTrack` gives it. A page that never does, or whose
//! AudioContext never starts, leaves `audio` silent with nothing in the log, and
//! that silence looks the same as a broken input. So does an input that
//! carries only digital silence: CEF opens no audio stream for a page whose
//! output is all zeros, so the page publishes nothing however it plays it.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tatolab_browser_tab_protocol::{PageInputTrack, PageInputTrackKind};

use crate::browser_host_tab_client::BrowserPageCounters;

/// How long after the first input block reaches the page it may stay silent
/// before the watch warns.
pub const PAGE_AUDIO_SILENCE_GRACE: Duration = Duration::from_secs(5);

/// Watches one tab for audio inputs that reach the page while the page
/// publishes no audio, and says so once.
#[derive(Debug)]
pub struct PageAudioSilenceWatch {
    wired_audio_input_tracks: Vec<PageInputTrack>,
    state: PageAudioSilenceWatchState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageAudioSilenceWatchState {
    /// No input block has been seen to reach the page yet.
    WaitingForAnInputBlock,
    /// An input block was first seen to reach the page at this instant.
    Timing { first_seen_at_ns: i64 },
    /// The watch has warned, the page has published audio, or it has no
    /// audio input: it never warns again.
    Settled,
}

impl PageAudioSilenceWatch {
    /// A watch over a page taking `page_input_tracks`; one with no audio track
    /// never warns.
    pub fn of_the_page_input_tracks<'track>(
        page_input_tracks: impl IntoIterator<Item = &'track PageInputTrack>,
    ) -> Self {
        let wired_audio_input_tracks: Vec<PageInputTrack> = page_input_tracks
            .into_iter()
            .filter(|track| track.kind == PageInputTrackKind::Audio)
            .cloned()
            .collect();
        let state = if wired_audio_input_tracks.is_empty() {
            PageAudioSilenceWatchState::Settled
        } else {
            PageAudioSilenceWatchState::WaitingForAnInputBlock
        };
        Self {
            wired_audio_input_tracks,
            state,
        }
    }

    /// The warning to log at `now_ns`, read from what the page's `counters`
    /// say it was handed and has published: once, when the grace has passed
    /// since an input block was first seen to reach the page and the page has
    /// published no audio. The warning says the inputs are silent when no block
    /// that reached the page held sound, and how to play them otherwise. After
    /// a warning, or once the page publishes audio, it is `None` for good.
    #[must_use]
    pub fn warning_due(&mut self, now_ns: i64, counters: &BrowserPageCounters) -> Option<String> {
        if self.state == PageAudioSilenceWatchState::Settled {
            return None;
        }
        if counters.audio_blocks_published.load(Ordering::Relaxed) > 0 {
            self.state = PageAudioSilenceWatchState::Settled;
            return None;
        }
        let first_seen_at_ns = match self.state {
            PageAudioSilenceWatchState::Timing { first_seen_at_ns } => first_seen_at_ns,
            _ if counters
                .page_input_audio_blocks_delivered
                .load(Ordering::Relaxed)
                == 0 =>
            {
                return None;
            }
            _ => {
                self.state = PageAudioSilenceWatchState::Timing {
                    first_seen_at_ns: now_ns,
                };
                now_ns
            }
        };
        let silent_for = Duration::from_nanos(
            u64::try_from(now_ns.saturating_sub(first_seen_at_ns)).unwrap_or(0),
        );
        if silent_for < PAGE_AUDIO_SILENCE_GRACE {
            return None;
        }
        self.state = PageAudioSilenceWatchState::Settled;
        let first_wired = self.wired_audio_input_tracks.first()?;
        let first_wired_call = match first_wired.array_element() {
            Some((group, index)) => format!("`window.tatolab.inputTrack(\"{group}\", {index})`"),
            None => format!(
                "the track `window.tatolab.inputTrack` gives for {}",
                first_wired.input_port_name
            ),
        };
        let wired = self
            .wired_audio_input_tracks
            .iter()
            .map(|track| track.input_port_name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let silent_for_s = silent_for.as_secs();
        if counters
            .page_input_audio_blocks_with_sound_delivered
            .load(Ordering::Relaxed)
            == 0
        {
            return Some(format!(
                "every audio block reaching the page from its wired audio inputs ({wired}) \
                 in the {silent_for_s} s since they began has been digital silence, so the \
                 page has nothing to play and `audio` stays silent; check the source \
                 feeding them"
            ));
        }
        Some(format!(
            "the page has published no audio in the {silent_for_s} s since input audio began \
             reaching it, so `audio` stays silent; its wired audio inputs are ({wired}), \
             and a page plays one by playing, for example, \
             {first_wired_call} through an audio element or a \
             started AudioContext"
        ))
    }
}
