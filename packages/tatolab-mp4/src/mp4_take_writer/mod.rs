// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One take: the encoded show, handed over as it comes and written by a thread of its own, so a
//! disk that is slow or full never holds the show up.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use streamlib_video_bitstream::VideoCodecElementaryStream;
use streamlib_video_bitstream::annex_b_access_unit::{
    LengthPrefixedSampleFromAnnexBAccessUnit, length_prefix_annex_b_access_unit,
};

use crate::mp4_take_file::{EndedTakeFile, Mp4TakeFile};
use crate::take_storage::TakeStorage;
use crate::video_track_description::VideoTrackDescription;

#[cfg(test)]
mod tests;

/// The encoded pictures that may wait for the disk: about half a minute of a 30 Mbit/s show.
pub const MOST_BYTES_AWAITING_THE_DISK: usize = 128 * 1024 * 1024;
/// Takes of one name a folder may hold before a new one is refused.
const HIGHEST_NUMBER_OF_A_TAKE: u32 = 10_000;

/// One encoded picture, with when it is shown.
#[derive(Debug, Clone)]
pub struct EncodedPicture {
    pub codec: VideoCodecElementaryStream,
    /// In Annex B form.
    pub access_unit: Vec<u8>,
    pub keyframe: bool,
    pub timestamp_ns: i64,
}

/// What becomes of a picture that comes while too much waits for the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhenTheDiskIsBehind {
    /// It is left out, with everything after it up to a keyframe the disk has caught up by.
    LeavePicturesOut,
    /// Whoever hands it over waits for the disk.
    Wait,
}

/// Something the writer did that is worth a line in the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeNotice {
    Info(String),
    Warn(String),
}

/// Makes the file a take goes in, and names it.
pub type OpensATakeFile<S> = Box<dyn FnMut() -> io::Result<(S, PathBuf)> + Send>;

/// One take being written, until it is closed.
pub struct Mp4TakeWriter {
    shared: Arc<SharedWithTheWriterThread>,
    writer_thread: Mutex<Option<JoinHandle<()>>>,
    most_bytes_awaiting_the_disk: usize,
}

#[derive(Default)]
struct SharedWithTheWriterThread {
    state: Mutex<TakeState>,
    changed: Condvar,
}

#[derive(Default)]
struct TakeState {
    awaiting_the_disk: VecDeque<EncodedPicture>,
    bytes_awaiting_the_disk: usize,
    closing: bool,
    /// How many pictures were left out since the disk fell behind, until it catches up.
    left_out_since_the_disk_fell_behind: Option<u64>,
    /// Why no more of this take will be written.
    stopped_because: Option<String>,
    /// Why the pictures that come cannot be written.
    refused_because: Option<String>,
    file_being_written: Option<PathBuf>,
    notices: Vec<TakeNotice>,
}

impl TakeState {
    /// Whether a picture may wait beside those that do. One larger than `most_bytes` waits alone.
    fn has_room_for(&self, picture_bytes: usize, most_bytes: usize) -> bool {
        self.awaiting_the_disk.is_empty()
            || self.bytes_awaiting_the_disk + picture_bytes <= most_bytes
    }
}

impl Mp4TakeWriter {
    /// A take in a new file of `folder`, named `file_stem` or, when that is taken, numbered after
    /// it. The file is made when the first keyframe comes.
    pub fn start(folder: PathBuf, file_stem: String) -> io::Result<Self> {
        Self::start_writing_to(
            Box::new(move || make_a_new_file(&folder, &file_stem)),
            MOST_BYTES_AWAITING_THE_DISK,
        )
    }

    /// A take in the files `opens_a_take_file` makes.
    pub fn start_writing_to<S: TakeStorage + Send + 'static>(
        opens_a_take_file: OpensATakeFile<S>,
        most_bytes_awaiting_the_disk: usize,
    ) -> io::Result<Self> {
        let shared = Arc::new(SharedWithTheWriterThread::default());
        let writing = WritingATake {
            shared: Arc::clone(&shared),
            opens_a_take_file,
            file: None,
            awaits_a_keyframe: true,
        };
        let writer_thread = std::thread::Builder::new()
            .name("mp4-take-writer".to_string())
            .spawn(move || {
                let shared = Arc::clone(&writing.shared);
                if catch_unwind(AssertUnwindSafe(|| writing.write_until_closed())).is_err() {
                    shared.stop_after_a_panic();
                }
            })?;
        Ok(Self {
            shared,
            writer_thread: Mutex::new(Some(writer_thread)),
            most_bytes_awaiting_the_disk,
        })
    }

    /// Hand `picture` over to be written.
    pub fn write(&self, picture: EncodedPicture, when_the_disk_is_behind: WhenTheDiskIsBehind) {
        let picture_bytes = picture.access_unit.len();
        let mut state = self.shared.lock();
        if when_the_disk_is_behind == WhenTheDiskIsBehind::Wait {
            while state.stopped_because.is_none()
                && !state.closing
                && !state.has_room_for(picture_bytes, self.most_bytes_awaiting_the_disk)
            {
                state = self.shared.wait(state);
            }
        }
        if state.stopped_because.is_some() || state.closing {
            return;
        }
        if let Some(left_out) = state.left_out_since_the_disk_fell_behind {
            let caught_up = picture.keyframe
                && state.has_room_for(picture_bytes, self.most_bytes_awaiting_the_disk / 2);
            if !caught_up {
                state.left_out_since_the_disk_fell_behind = Some(left_out + 1);
                return;
            }
            state.left_out_since_the_disk_fell_behind = None;
            state.notices.push(TakeNotice::Warn(format!(
                "the disk caught up; {left_out} pictures are missing from the take"
            )));
        } else if !state.has_room_for(picture_bytes, self.most_bytes_awaiting_the_disk) {
            state.left_out_since_the_disk_fell_behind = Some(1);
            return;
        }
        state.bytes_awaiting_the_disk += picture_bytes;
        state.awaiting_the_disk.push_back(picture);
        self.shared.changed.notify_all();
    }

    /// Why some or all of the show is not reaching the file now, if it is not.
    pub fn trouble(&self) -> Option<String> {
        let state = self.shared.lock();
        if let Some(stopped_because) = &state.stopped_because {
            return Some(stopped_because.clone());
        }
        if let Some(left_out) = state.left_out_since_the_disk_fell_behind {
            return Some(format!(
                "the disk is too slow for this show; {left_out} pictures are missing from the take \
                 so far"
            ));
        }
        state.refused_because.clone()
    }

    /// The file being written now, once the first keyframe came.
    pub fn file_being_written(&self) -> Option<PathBuf> {
        self.shared.lock().file_being_written.clone()
    }

    /// What the writer did since the last call.
    pub fn take_notices(&self) -> Vec<TakeNotice> {
        std::mem::take(&mut self.shared.lock().notices)
    }

    /// End the take, once everything handed over is written and its file is an ordinary MP4.
    pub fn close(&self) {
        {
            let mut state = self.shared.lock();
            state.closing = true;
            if let Some(left_out) = state.left_out_since_the_disk_fell_behind.take() {
                state.notices.push(TakeNotice::Warn(format!(
                    "the disk never caught up; the take's last {left_out} pictures are missing"
                )));
            }
        }
        self.shared.changed.notify_all();
        let writer_thread = self
            .writer_thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer_thread) = writer_thread {
            let _ = writer_thread.join();
        }
    }
}

impl Drop for Mp4TakeWriter {
    fn drop(&mut self) {
        self.close();
    }
}

impl SharedWithTheWriterThread {
    fn lock(&self) -> MutexGuard<'_, TakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'state>(&self, state: MutexGuard<'state, TakeState>) -> MutexGuard<'state, TakeState> {
        self.changed
            .wait(state)
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The next picture handed over, or `None` once the take is closed and nothing waits.
    fn next(&self) -> Option<EncodedPicture> {
        let mut state = self.lock();
        loop {
            if let Some(picture) = state.awaiting_the_disk.pop_front() {
                state.bytes_awaiting_the_disk -= picture.access_unit.len();
                self.changed.notify_all();
                return Some(picture);
            }
            if state.closing {
                return None;
            }
            state = self.wait(state);
        }
    }

    fn stop_after_a_panic(&self) {
        let reason = match self.lock().file_being_written.take() {
            Some(path) => format!(
                "the writer failed. What was written is kept in {}",
                path.display()
            ),
            None => "the writer failed before it made a file".to_string(),
        };
        self.warn(reason.clone());
        self.stop_because(reason);
    }

    fn warn(&self, message: String) {
        self.lock().notices.push(TakeNotice::Warn(message));
    }

    fn stop_because(&self, reason: String) {
        let mut state = self.lock();
        state.awaiting_the_disk.clear();
        state.bytes_awaiting_the_disk = 0;
        state.stopped_because = Some(reason);
        self.changed.notify_all();
    }
}

/// The writer thread's side of one take.
struct WritingATake<S: TakeStorage> {
    shared: Arc<SharedWithTheWriterThread>,
    opens_a_take_file: OpensATakeFile<S>,
    file: Option<Mp4TakeFile<S>>,
    awaits_a_keyframe: bool,
}

impl<S: TakeStorage> WritingATake<S> {
    fn write_until_closed(mut self) {
        while let Some(picture) = self.shared.next() {
            let written = self.write_picture(picture);
            if let Err(refusal) = written {
                let made_a_file = self.file.is_some();
                let reason = match self.end_the_file() {
                    Some(path) => format!(
                        "writing stopped: {refusal}. What was written is kept in {}",
                        path.display()
                    ),
                    None if made_a_file => format!("nothing could be written: {refusal}"),
                    None => format!("no file could be made: {refusal}"),
                };
                self.shared.warn(reason.clone());
                self.shared.stop_because(reason);
            }
        }
        self.end_the_file();
    }

    fn write_picture(
        &mut self,
        EncodedPicture {
            codec,
            access_unit,
            keyframe,
            timestamp_ns,
        }: EncodedPicture,
    ) -> io::Result<()> {
        if self.awaits_a_keyframe && !keyframe {
            return Ok(());
        }
        let LengthPrefixedSampleFromAnnexBAccessUnit {
            length_prefixed_sample_bytes: sample,
            parameter_sets,
        } = length_prefix_annex_b_access_unit(&access_unit, codec);
        if sample.is_empty() {
            return self.refuse_until_a_keyframe(
                "a message holds no picture in the Annex B form the encoders write".to_string(),
            );
        }
        if keyframe {
            let video = match VideoTrackDescription::of_a_keyframe(codec, parameter_sets) {
                Ok(video) => video,
                Err(refusal) => return self.refuse_until_a_keyframe(refusal.to_string()),
            };
            let goes_on = !self.awaits_a_keyframe
                && self
                    .file
                    .as_ref()
                    .is_some_and(|file| file.goes_on_with(&video, timestamp_ns));
            if !goes_on {
                self.end_the_file();
                self.begin_a_file(video, timestamp_ns)?;
            }
            self.awaits_a_keyframe = false;
            self.shared.lock().refused_because = None;
        }
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        if !keyframe && !file.comes_after_the_last_picture(timestamp_ns) {
            self.awaits_a_keyframe = true;
            self.shared.lock().notices.push(TakeNotice::Warn(
                "a picture is stamped no later than the one before it; the take goes on in a new \
                 file from the next keyframe"
                    .to_string(),
            ));
            return Ok(());
        }
        file.add_picture(sample, timestamp_ns, keyframe)
    }

    fn begin_a_file(&mut self, video: VideoTrackDescription, timestamp_ns: i64) -> io::Result<()> {
        let (storage, path) = (self.opens_a_take_file)()?;
        self.file = Some(Mp4TakeFile::begin(storage, video, timestamp_ns));
        let mut state = self.shared.lock();
        state
            .notices
            .push(TakeNotice::Info(format!("writing {}", path.display())));
        state.file_being_written = Some(path);
        Ok(())
    }

    /// End the file being written and say where it is, unless the disk took none of it: an empty
    /// file is removed.
    fn end_the_file(&mut self) -> Option<PathBuf> {
        let EndedTakeFile {
            storage,
            pictures,
            seconds,
            bytes,
            cut_short_by,
        } = self.file.take()?.end();
        let path = self
            .shared
            .lock()
            .file_being_written
            .take()
            .unwrap_or_default();
        let why_cut_short = cut_short_by.map(|refusal| refusal.to_string());
        if pictures == 0 {
            let removed = match storage.remove(&path) {
                Ok(()) => "was removed",
                Err(_) => "is empty",
            };
            self.shared.warn(format!(
                "{} {removed}: {}",
                path.display(),
                why_cut_short.as_deref().unwrap_or("it held no picture")
            ));
            return None;
        }
        let wrote = format!(
            "wrote {}: {seconds:.1} s, {pictures} pictures, {:.1} MB",
            path.display(),
            bytes as f64 / 1e6
        );
        self.shared.lock().notices.push(match why_cut_short {
            None => TakeNotice::Info(wrote),
            Some(refusal) => TakeNotice::Warn(format!("{wrote}, cut short: {refusal}")),
        });
        Some(path)
    }

    fn refuse_until_a_keyframe(&mut self, reason: String) -> io::Result<()> {
        self.awaits_a_keyframe = true;
        let mut state = self.shared.lock();
        if state.refused_because.as_ref() != Some(&reason) {
            state.notices.push(TakeNotice::Warn(reason.clone()));
            state.refused_because = Some(reason);
        }
        Ok(())
    }
}

/// Make a file of `folder` that no take has, `file_stem` or numbered after it, and the folder
/// itself when it is missing.
fn make_a_new_file(folder: &Path, file_stem: &str) -> io::Result<(File, PathBuf)> {
    let in_the_folder = |refusal: io::Error| {
        io::Error::new(refusal.kind(), format!("{}: {refusal}", folder.display()))
    };
    std::fs::create_dir_all(folder).map_err(in_the_folder)?;
    for number in 1..=HIGHEST_NUMBER_OF_A_TAKE {
        let path = folder.join(match number {
            1 => format!("{file_stem}.mp4"),
            _ => format!("{file_stem} {number}.mp4"),
        });
        match File::create_new(&path) {
            Ok(file) => {
                keep_a_new_name_through_a_power_cut(folder);
                return Ok((file, path));
            }
            Err(refusal) if refusal.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(refusal) => return Err(in_the_folder(refusal)),
        }
    }
    Err(io::Error::other(format!(
        "{} holds {HIGHEST_NUMBER_OF_A_TAKE} takes named {file_stem:?}",
        folder.display()
    )))
}

/// A new file's name is its folder's to keep, apart from the file's own bytes. Windows keeps it
/// with the file, and opens no folder to sync.
fn keep_a_new_name_through_a_power_cut(folder: &Path) {
    #[cfg(unix)]
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = folder;
}
