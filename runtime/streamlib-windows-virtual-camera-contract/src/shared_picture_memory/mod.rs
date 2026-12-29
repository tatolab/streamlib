// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The shared memory pictures cross in, as 32-bit little-endian words.
//!
//! [`HEADER_WORDS`] words of header, then [`PICTURE_SLOTS`] slots, each [`SLOT_HEADER_WORDS`] words
//! of header and [`PICTURE_CAPACITY_WORDS`] words of picture: one YUY2 macropixel a word, rows
//! packed. The layout is fixed and its version is in the memory's name, so a runtime and a DLL of
//! different layouts never meet: the DLL finds no memory and shows the still card.
//!
//! The sender writes a slot no reader was last pointed at, holding its sequence odd meanwhile. A
//! reader copies a slot out and keeps the copy only when the sequence was even and unchanged, so a
//! picture is whole or not taken. The reader maps the memory read-only, so it writes nothing, takes
//! no lock and cannot hold a sender up. Every access is atomic: the two race by design.

use std::ops::Deref;
use std::sync::atomic::{AtomicU32, Ordering, fence};

/// The shared memory's name, in the person's own session. Its last part is the layout's version.
pub const SHARED_PICTURE_MEMORY_NAME: &str = r"Local\TatoStudioCamera.SharedPictures.v1";

/// Held by the one sender while it sends, so a second is refused. Readers never open it.
pub const THE_ONE_SENDER_NAME: &str = r"Local\TatoStudioCamera.TheOneSender";

/// Exists while the sender `sender_id` runs, its process killed included.
pub fn sender_presence_name(sender_id: u64) -> String {
    format!(r"Local\TatoStudioCamera.Sender.{sender_id:016x}")
}

/// `TSCP` in the memory's byte order.
pub const LAYOUT_MARK: u32 = u32::from_le_bytes(*b"TSCP");
pub const LAYOUT_VERSION: u32 = 1;

pub const HEADER_WORDS: usize = 32;
pub const SLOT_HEADER_WORDS: usize = 16;
pub const PICTURE_SLOTS: usize = 3;
/// The largest YUY2 picture a slot holds, given as a wide one.
const LARGEST_PICTURE_WIDTH: usize = 4096;
const LARGEST_PICTURE_HEIGHT: usize = 2304;
pub const PICTURE_CAPACITY_WORDS: usize = LARGEST_PICTURE_WIDTH * LARGEST_PICTURE_HEIGHT / 2;
pub const SLOT_WORDS: usize = SLOT_HEADER_WORDS + PICTURE_CAPACITY_WORDS;
pub const SHARED_PICTURE_MEMORY_WORDS: usize = HEADER_WORDS + PICTURE_SLOTS * SLOT_WORDS;
pub const SHARED_PICTURE_MEMORY_BYTES: usize = SHARED_PICTURE_MEMORY_WORDS * 4;

/// The whole of the shared memory.
pub type SharedPictureWords = [AtomicU32; SHARED_PICTURE_MEMORY_WORDS];

/// The longest side of a picture, whichever way round it is.
pub const LONGEST_PICTURE_SIDE: u32 = 4096;

/// The header's words. The rest are zero, for a later runtime to add to without a new layout.
pub mod header_word {
    pub const LAYOUT_MARK: usize = 0;
    pub const LAYOUT_VERSION: usize = 1;
    /// 1 while a project sends, 0 otherwise.
    pub const A_PROJECT_SENDS: usize = 2;
    pub const SENDER_ID_LOW: usize = 3;
    pub const SENDER_ID_HIGH: usize = 4;
    /// The slot of the newest whole picture, or [`super::NO_PICTURE_YET`].
    pub const NEWEST_SLOT: usize = 5;
}

/// A slot's header words. The rest are zero.
pub mod slot_word {
    /// Odd while the slot is written; each picture leaves it on the next even number.
    pub const SEQUENCE: usize = 0;
    pub const WIDTH: usize = 1;
    pub const HEIGHT: usize = 2;
}

pub const NO_PICTURE_YET: u32 = u32::MAX;

/// How often a reader starts over when the picture it copies is written meanwhile.
const READS_OF_ONE_PICTURE: usize = 3;

/// A picture the shared memory cannot carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PictureRefused(pub String);

impl std::fmt::Display for PictureRefused {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for PictureRefused {}

/// How many words a packed `width` by `height` YUY2 picture takes, or `None` where the shared
/// memory carries no such picture.
pub fn picture_words(width: u32, height: u32) -> Option<usize> {
    let sides = 1..=LONGEST_PICTURE_SIDE;
    if !sides.contains(&width) || !sides.contains(&height) || !width.is_multiple_of(2) {
        return None;
    }
    let words = width as usize / 2 * height as usize;
    (words <= PICTURE_CAPACITY_WORDS).then_some(words)
}

/// Why a `width` by `height` picture is not carried, or `Ok` where it is.
pub fn refuse_a_picture_the_memory_cannot_carry(
    width: u32,
    height: u32,
) -> Result<(), PictureRefused> {
    match picture_words(width, height) {
        Some(_) => Ok(()),
        None => Err(PictureRefused(format!(
            "a {width}x{height} picture does not fit the camera: the width must be even, neither \
             side longer than {LONGEST_PICTURE_SIDE}, and the whole no larger than \
             {LARGEST_PICTURE_WIDTH}x{LARGEST_PICTURE_HEIGHT}"
        ))),
    }
}

/// The sender's side of the shared memory. The caller sees to there being one at a time.
#[derive(Debug)]
pub struct SharedPictureSender<SharedMemory> {
    words: SharedMemory,
}

impl<SharedMemory: Deref<Target = SharedPictureWords>> SharedPictureSender<SharedMemory> {
    /// Start sending into `words`, fresh zeros or what an earlier sender left.
    pub fn start(words: SharedMemory, sender_id: u64) -> Self {
        words[header_word::A_PROJECT_SENDS].store(0, Ordering::Release);
        words[header_word::NEWEST_SLOT].store(NO_PICTURE_YET, Ordering::Release);
        words[header_word::SENDER_ID_LOW].store(sender_id as u32, Ordering::Release);
        words[header_word::SENDER_ID_HIGH].store((sender_id >> 32) as u32, Ordering::Release);
        words[header_word::LAYOUT_VERSION].store(LAYOUT_VERSION, Ordering::Release);
        words[header_word::LAYOUT_MARK].store(LAYOUT_MARK, Ordering::Release);
        words[header_word::A_PROJECT_SENDS].store(1, Ordering::Release);
        Self { words }
    }

    /// Make `yuyv_rows`, `height` rows `stride_bytes` apart, the newest picture.
    pub fn send(
        &self,
        width: u32,
        height: u32,
        yuyv_rows: &[u8],
        stride_bytes: usize,
    ) -> Result<(), PictureRefused> {
        refuse_a_picture_the_memory_cannot_carry(width, height)?;
        let row_bytes = width as usize * 2;
        let bytes_needed = (height as usize - 1)
            .checked_mul(stride_bytes)
            .and_then(|bytes| bytes.checked_add(row_bytes));
        if stride_bytes < row_bytes || bytes_needed.is_none_or(|needed| yuyv_rows.len() < needed) {
            return Err(PictureRefused(format!(
                "a {width}x{height} YUY2 picture has rows of {row_bytes} bytes; {} bytes at a \
                 stride of {stride_bytes} came",
                yuyv_rows.len()
            )));
        }

        let newest = self.words[header_word::NEWEST_SLOT].load(Ordering::Relaxed) as usize;
        let slot_index = if newest < PICTURE_SLOTS {
            (newest + 1) % PICTURE_SLOTS
        } else {
            0
        };
        let slot = slot_words(&self.words, slot_index);
        let (slot_header, picture) = slot.split_at(SLOT_HEADER_WORDS);

        // An earlier sender killed as it wrote leaves the sequence odd.
        let sequence_while_written = slot_header[slot_word::SEQUENCE]
            .load(Ordering::Relaxed)
            .wrapping_add(1)
            | 1;
        slot_header[slot_word::SEQUENCE].store(sequence_while_written, Ordering::Relaxed);
        fence(Ordering::Release);
        slot_header[slot_word::WIDTH].store(width, Ordering::Relaxed);
        slot_header[slot_word::HEIGHT].store(height, Ordering::Relaxed);
        for (row, packed_row) in yuyv_rows
            .chunks(stride_bytes)
            .zip(picture.chunks_exact(width as usize / 2))
            .take(height as usize)
        {
            for (macropixel, word) in row[..row_bytes].as_chunks::<4>().0.iter().zip(packed_row) {
                word.store(u32::from_le_bytes(*macropixel), Ordering::Relaxed);
            }
        }
        slot_header[slot_word::SEQUENCE]
            .store(sequence_while_written.wrapping_add(1), Ordering::Release);
        self.words[header_word::NEWEST_SLOT].store(slot_index as u32, Ordering::Release);
        Ok(())
    }

    /// Stop sending: readers go back to the still card.
    pub fn stop(&self) {
        self.words[header_word::A_PROJECT_SENDS].store(0, Ordering::Release);
        self.words[header_word::NEWEST_SLOT].store(NO_PICTURE_YET, Ordering::Release);
    }
}

fn slot_words(words: &SharedPictureWords, slot_index: usize) -> &[AtomicU32] {
    let start = HEADER_WORDS + slot_index * SLOT_WORDS;
    &words[start..start + SLOT_WORDS]
}

/// A packed YUY2 picture, one macropixel a word.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct YuyvPicture {
    pub width: u32,
    pub height: u32,
    /// `Y0 U Y1 V` in a word's bytes, lowest first.
    pub macropixels: Vec<u32>,
}

/// What a reader found in the shared memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharedPictureFound {
    /// No project sends, none has sent a picture yet, or the memory holds nothing this reader knows.
    Nothing,
    /// The picture the reader already holds is still the newest.
    TheSameOne,
    /// A newer picture, which the reader now holds.
    ANewOne,
}

/// Which picture of which sender a reader holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PictureIdentity {
    sender_id: u64,
    slot_index: usize,
    sequence: u32,
}

/// The reader's own copy of the newest picture, kept across reads.
#[derive(Debug, Default)]
pub struct SharedPictureReader {
    newest_picture: YuyvPicture,
    newest_picture_identity: Option<PictureIdentity>,
    /// What a picture is copied into before it is known to be whole.
    picture_being_copied: YuyvPicture,
}

impl SharedPictureReader {
    /// The picture held, once a read found one and no later read found nothing.
    pub fn picture(&self) -> Option<&YuyvPicture> {
        self.newest_picture_identity.map(|_| &self.newest_picture)
    }

    /// Let go of the picture held.
    pub fn forget_the_picture(&mut self) {
        self.newest_picture_identity = None;
    }

    /// Take the newest picture out of `words`. A picture overwritten each time it is copied leaves
    /// the reader with the one it held.
    pub fn read(&mut self, words: &SharedPictureWords) -> SharedPictureFound {
        let found = self.try_to_read(words);
        if found == SharedPictureFound::Nothing {
            self.forget_the_picture();
        }
        found
    }

    fn try_to_read(&mut self, words: &SharedPictureWords) -> SharedPictureFound {
        let Some(sender_id) = sender_id_in(words) else {
            return SharedPictureFound::Nothing;
        };
        for _ in 0..READS_OF_ONE_PICTURE {
            let slot_index = words[header_word::NEWEST_SLOT].load(Ordering::Acquire) as usize;
            if slot_index >= PICTURE_SLOTS {
                return SharedPictureFound::Nothing;
            }
            let (slot_header, picture) = slot_words(words, slot_index).split_at(SLOT_HEADER_WORDS);
            let sequence = slot_header[slot_word::SEQUENCE].load(Ordering::Acquire);
            if !sequence.is_multiple_of(2) {
                continue;
            }
            let identity = PictureIdentity {
                sender_id,
                slot_index,
                sequence,
            };
            if self.newest_picture_identity == Some(identity) {
                return SharedPictureFound::TheSameOne;
            }
            let width = slot_header[slot_word::WIDTH].load(Ordering::Relaxed);
            let height = slot_header[slot_word::HEIGHT].load(Ordering::Relaxed);
            let copied = picture_words(width, height).and_then(|picture_words| {
                copy_words_into(
                    &mut self.picture_being_copied.macropixels,
                    &picture[..picture_words],
                )
            });
            fence(Ordering::Acquire);
            if slot_header[slot_word::SEQUENCE].load(Ordering::Relaxed) != sequence {
                continue;
            }
            if copied.is_none() {
                return SharedPictureFound::Nothing;
            }
            self.picture_being_copied.width = width;
            self.picture_being_copied.height = height;
            std::mem::swap(&mut self.newest_picture, &mut self.picture_being_copied);
            self.newest_picture_identity = Some(identity);
            return SharedPictureFound::ANewOne;
        }
        if self
            .newest_picture_identity
            .is_some_and(|held| held.sender_id == sender_id)
        {
            SharedPictureFound::TheSameOne
        } else {
            SharedPictureFound::Nothing
        }
    }
}

/// Copy `words` into `copy`, or `None` where the memory for it cannot be had: running out of memory
/// must not end the program this is loaded into.
fn copy_words_into(copy: &mut Vec<u32>, words: &[AtomicU32]) -> Option<()> {
    copy.clear();
    copy.try_reserve_exact(words.len()).ok()?;
    copy.extend(words.iter().map(|word| word.load(Ordering::Relaxed)));
    Some(())
}

/// The sender `words` says is sending, or `None` where none is or the layout is another.
pub fn sender_id_in(words: &SharedPictureWords) -> Option<u64> {
    let word = |index: usize| words[index].load(Ordering::Acquire);
    if word(header_word::LAYOUT_MARK) != LAYOUT_MARK
        || word(header_word::LAYOUT_VERSION) != LAYOUT_VERSION
        || word(header_word::A_PROJECT_SENDS) != 1
    {
        return None;
    }
    Some(
        u64::from(word(header_word::SENDER_ID_HIGH)) << 32
            | u64::from(word(header_word::SENDER_ID_LOW)),
    )
}

/// The size of the newest picture in `words`, or `None` where no project sends one: what a program
/// is offered before it opens the camera.
pub fn size_of_the_newest_picture_in(words: &SharedPictureWords) -> Option<(u32, u32)> {
    sender_id_in(words)?;
    for _ in 0..READS_OF_ONE_PICTURE {
        let slot_index = words[header_word::NEWEST_SLOT].load(Ordering::Acquire) as usize;
        if slot_index >= PICTURE_SLOTS {
            return None;
        }
        let slot = slot_words(words, slot_index);
        let sequence = slot[slot_word::SEQUENCE].load(Ordering::Acquire);
        let (width, height) = (
            slot[slot_word::WIDTH].load(Ordering::Relaxed),
            slot[slot_word::HEIGHT].load(Ordering::Relaxed),
        );
        fence(Ordering::Acquire);
        if sequence.is_multiple_of(2)
            && slot[slot_word::SEQUENCE].load(Ordering::Relaxed) == sequence
        {
            return picture_words(width, height).map(|_| (width, height));
        }
    }
    None
}

#[cfg(test)]
mod tests;
