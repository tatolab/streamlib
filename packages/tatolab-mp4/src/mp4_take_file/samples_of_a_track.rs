// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The samples of one track: those already in the file, as its index lists them, and those that
//! wait for the next fragment.

use mp4_atom::{Co64, Stbl, Stsc, StscEntry, Stsd, Stss, Stsz, StszSamples, Stts, SttsEntry};

pub struct SampleAwaitingItsFragment {
    pub bytes: Vec<u8>,
    pub duration: u32,
    /// Whether a player can start at it.
    pub opens_a_group: bool,
}

#[derive(Default)]
pub struct SamplesOfATrack {
    awaiting_a_fragment: Vec<SampleAwaitingItsFragment>,
    duration_written: u64,
    sizes: Vec<u32>,
    durations: Vec<SttsEntry>,
    numbers_that_open_a_group: Vec<u32>,
    chunk_offsets: Vec<u64>,
    samples_of_each_chunk: Vec<StscEntry>,
}

impl SamplesOfATrack {
    pub fn add(&mut self, sample: SampleAwaitingItsFragment) {
        self.awaiting_a_fragment.push(sample);
    }

    pub fn awaiting_a_fragment(&self) -> &[SampleAwaitingItsFragment] {
        &self.awaiting_a_fragment
    }

    pub fn any_awaits_a_fragment(&self) -> bool {
        !self.awaiting_a_fragment.is_empty()
    }

    pub fn duration_awaiting_a_fragment(&self) -> u64 {
        self.awaiting_a_fragment
            .iter()
            .map(|sample| u64::from(sample.duration))
            .sum()
    }

    pub fn bytes_awaiting_a_fragment(&self) -> u64 {
        self.awaiting_a_fragment
            .iter()
            .map(|sample| sample.bytes.len() as u64)
            .sum()
    }

    pub fn append_bytes_awaiting_a_fragment(&self, bytes: &mut Vec<u8>) {
        for sample in &self.awaiting_a_fragment {
            bytes.extend_from_slice(&sample.bytes);
        }
    }

    pub fn written(&self) -> u64 {
        self.sizes.len() as u64
    }

    pub fn duration_written(&self) -> u64 {
        self.duration_written
    }

    /// Count every sample that waited as written, back to back from `offset`, and return how many
    /// bytes they take.
    pub fn took_a_fragment_at(&mut self, offset: u64) -> u64 {
        if self.awaiting_a_fragment.is_empty() {
            return 0;
        }
        let samples_per_chunk = self.awaiting_a_fragment.len() as u32;
        self.chunk_offsets.push(offset);
        if self
            .samples_of_each_chunk
            .last()
            .is_none_or(|run| run.samples_per_chunk != samples_per_chunk)
        {
            self.samples_of_each_chunk.push(StscEntry {
                first_chunk: self.chunk_offsets.len() as u32,
                samples_per_chunk,
                sample_description_index: 1,
            });
        }
        let mut bytes = 0;
        for sample in self.awaiting_a_fragment.drain(..) {
            bytes += sample.bytes.len() as u64;
            self.sizes.push(sample.bytes.len() as u32);
            self.duration_written += u64::from(sample.duration);
            match self.durations.last_mut() {
                Some(run) if run.sample_delta == sample.duration => run.sample_count += 1,
                _ => self.durations.push(SttsEntry {
                    sample_count: 1,
                    sample_delta: sample.duration,
                }),
            }
            if sample.opens_a_group {
                self.numbers_that_open_a_group.push(self.sizes.len() as u32);
            }
        }
        bytes
    }

    /// The table that lists every sample written. A track a player can start at anywhere states no
    /// `stss`.
    pub fn index(&self, description: Stsd) -> Stbl {
        let starts_anywhere = self.numbers_that_open_a_group.len() == self.sizes.len();
        Stbl {
            stsd: description,
            stts: Stts {
                entries: self.durations.clone(),
            },
            stss: (!starts_anywhere).then(|| Stss {
                entries: self.numbers_that_open_a_group.clone(),
            }),
            stsc: Stsc {
                entries: self.samples_of_each_chunk.clone(),
            },
            stsz: Stsz {
                samples: StszSamples::Different {
                    sizes: self.sizes.clone(),
                },
            },
            co64: Some(Co64 {
                entries: self.chunk_offsets.clone(),
            }),
            ..Stbl::default()
        }
    }
}
