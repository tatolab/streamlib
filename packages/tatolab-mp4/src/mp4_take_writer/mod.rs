// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! One take: the encoded show, handed over as it comes and written by a thread of its own, so a
//! disk that is slow or full never holds the show up.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use crate::mp4_take_file::{AacConfiguration, EndedTakeFile, Mp4TakeFile};
use crate::take_storage::TakeStorage;
use crate::video_track_description::{VideoCodec, VideoTrackDescription, picture_sample};

/// The encoded media that may wait for the disk: about half a minute of a 30 Mbit/s show.
pub const MOST_BYTES_AWAITING_THE_DISK: usize = 128 * 1024 * 1024;
/// Access units kept until the first picture comes: about five seconds of sound.
const MOST_SOUNDS_AWAITING_THE_FIRST_PICTURE: usize = 256;
/// Takes of one name a folder may hold before a new one is refused.
const HIGHEST_NUMBER_OF_A_TAKE: u32 = 10_000;

/// Something encoded, with when it is shown or heard.
#[derive(Debug, Clone)]
pub enum TakeMedia {
    /// An Annex B access unit.
    Picture {
        codec: VideoCodec,
        access_unit: Vec<u8>,
        keyframe: bool,
        timestamp_ns: i64,
    },
    /// An AAC access unit with no ADTS header.
    Sound {
        access_unit: Vec<u8>,
        configuration: Arc<AacConfiguration>,
        timestamp_ns: i64,
    },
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
    awaiting_the_disk: VecDeque<TakeMedia>,
    bytes_awaiting_the_disk: usize,
    closing: bool,
    /// How many pictures were left out since the disk fell behind, until it catches up.
    left_out_since_the_disk_fell_behind: Option<u64>,
    /// Why no more of this take will be written.
    stopped_because: Option<String>,
    /// Why the encoded media that comes cannot be written.
    refused_because: Option<String>,
    file_being_written: Option<PathBuf>,
    notices: Vec<TakeNotice>,
}

impl Mp4TakeWriter {
    /// A take in a new file of `folder`, named `file_stem` or, when that is taken, numbered after
    /// it. The file is made when the first keyframe comes.
    pub fn start(folder: PathBuf, file_stem: String, expects_sound: bool) -> io::Result<Self> {
        Self::start_writing_to(
            Box::new(move || make_a_new_file(&folder, &file_stem)),
            expects_sound,
            MOST_BYTES_AWAITING_THE_DISK,
        )
    }

    /// A take in the files `opens_a_take_file` makes.
    pub fn start_writing_to<S: TakeStorage + Send + 'static>(
        opens_a_take_file: OpensATakeFile<S>,
        expects_sound: bool,
        most_bytes_awaiting_the_disk: usize,
    ) -> io::Result<Self> {
        let shared = Arc::new(SharedWithTheWriterThread::default());
        let writing = WritingATake {
            shared: Arc::clone(&shared),
            opens_a_take_file,
            expects_sound,
            file: None,
            awaits_a_keyframe: true,
            sounds_awaiting_the_first_picture: VecDeque::new(),
        };
        let writer_thread = std::thread::Builder::new()
            .name("mp4-take-writer".to_string())
            .spawn(move || writing.write_until_closed())?;
        Ok(Self {
            shared,
            writer_thread: Mutex::new(Some(writer_thread)),
            most_bytes_awaiting_the_disk,
        })
    }

    /// Hand `media` over to be written. When too much waits for the disk already, it is left out
    /// with everything after it up to a keyframe the disk has caught up by; with `wait_for_room`
    /// this call waits for the disk instead.
    pub fn write(&self, media: TakeMedia, wait_for_room: bool) {
        let media_bytes = media.bytes();
        let mut state = self.shared.lock();
        if wait_for_room {
            while state.stopped_because.is_none()
                && !state.closing
                && !state.awaiting_the_disk.is_empty()
                && state.bytes_awaiting_the_disk + media_bytes > self.most_bytes_awaiting_the_disk
            {
                state = self.shared.wait(state);
            }
        }
        if state.stopped_because.is_some() || state.closing {
            return;
        }
        if let Some(left_out) = state.left_out_since_the_disk_fell_behind {
            let caught_up = media.is_a_keyframe()
                && state.bytes_awaiting_the_disk + media_bytes
                    <= self.most_bytes_awaiting_the_disk / 2;
            if !caught_up {
                state.left_out_since_the_disk_fell_behind =
                    Some(left_out + u64::from(media.is_a_picture()));
                return;
            }
            state.left_out_since_the_disk_fell_behind = None;
            state.notices.push(TakeNotice::Warn(format!(
                "the disk caught up; {left_out} pictures are missing from the take"
            )));
        } else if !state.awaiting_the_disk.is_empty()
            && state.bytes_awaiting_the_disk + media_bytes > self.most_bytes_awaiting_the_disk
        {
            state.left_out_since_the_disk_fell_behind = Some(u64::from(media.is_a_picture()));
            return;
        }
        state.bytes_awaiting_the_disk += media_bytes;
        state.awaiting_the_disk.push_back(media);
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
        self.shared.lock().closing = true;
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

impl TakeMedia {
    fn bytes(&self) -> usize {
        match self {
            Self::Picture { access_unit, .. } | Self::Sound { access_unit, .. } => {
                access_unit.len()
            }
        }
    }

    fn is_a_picture(&self) -> bool {
        matches!(self, Self::Picture { .. })
    }

    fn is_a_keyframe(&self) -> bool {
        matches!(self, Self::Picture { keyframe: true, .. })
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

    /// The next media handed over, or `None` once the take is closed and nothing waits.
    fn next(&self) -> Option<TakeMedia> {
        let mut state = self.lock();
        loop {
            if let Some(media) = state.awaiting_the_disk.pop_front() {
                state.bytes_awaiting_the_disk -= media.bytes();
                self.changed.notify_all();
                return Some(media);
            }
            if state.closing {
                return None;
            }
            state = self.wait(state);
        }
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
    expects_sound: bool,
    file: Option<Mp4TakeFile<S>>,
    awaits_a_keyframe: bool,
    sounds_awaiting_the_first_picture: VecDeque<HeardSound>,
}

struct HeardSound {
    access_unit: Vec<u8>,
    configuration: Arc<AacConfiguration>,
    timestamp_ns: i64,
}

impl<S: TakeStorage> WritingATake<S> {
    fn write_until_closed(mut self) {
        while let Some(media) = self.shared.next() {
            let written = match media {
                TakeMedia::Picture {
                    codec,
                    access_unit,
                    keyframe,
                    timestamp_ns,
                } => self.write_picture(codec, &access_unit, keyframe, timestamp_ns),
                TakeMedia::Sound {
                    access_unit,
                    configuration,
                    timestamp_ns,
                } => {
                    self.write_sound(HeardSound {
                        access_unit,
                        configuration,
                        timestamp_ns,
                    });
                    Ok(())
                }
            };
            if let Err(refusal) = written {
                let kept_at = self.shared.lock().file_being_written.clone();
                self.end_the_file();
                self.shared.stop_because(match kept_at {
                    Some(path) => format!(
                        "writing stopped: {refusal}. What was written is kept in {}",
                        path.display()
                    ),
                    None => format!("no file could be made: {refusal}"),
                });
            }
        }
        self.end_the_file();
    }

    fn write_picture(
        &mut self,
        codec: VideoCodec,
        access_unit: &[u8],
        keyframe: bool,
        timestamp_ns: i64,
    ) -> io::Result<()> {
        if self.awaits_a_keyframe && !keyframe {
            return Ok(());
        }
        let sample = match picture_sample(codec, access_unit) {
            Ok(sample) => sample,
            Err(refusal) => return self.refuse_until_a_keyframe(refusal.to_string()),
        };
        if keyframe {
            let video = match VideoTrackDescription::read_from_keyframe(codec, access_unit) {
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
            self.warn(
                "a picture is stamped no later than the one before it; the take goes on in a new \
                 file from the next keyframe",
            );
            return Ok(());
        }
        file.add_picture(sample, timestamp_ns, keyframe)
    }

    fn write_sound(&mut self, sound: HeardSound) {
        let Some(file) = &mut self.file else {
            if self.sounds_awaiting_the_first_picture.len()
                == MOST_SOUNDS_AWAITING_THE_FIRST_PICTURE
            {
                self.sounds_awaiting_the_first_picture.pop_front();
            }
            self.sounds_awaiting_the_first_picture.push_back(sound);
            return;
        };
        if file.takes_sound_of(&sound.configuration) {
            file.add_sound(sound.access_unit, sound.timestamp_ns, &sound.configuration);
        } else if !self.awaits_a_keyframe {
            self.awaits_a_keyframe = true;
            self.warn(
                "sound of another form came; the take goes on in a new file from the next keyframe",
            );
        }
    }

    fn begin_a_file(&mut self, video: VideoTrackDescription, timestamp_ns: i64) -> io::Result<()> {
        let (storage, path) = (self.opens_a_take_file)()?;
        let mut file = Mp4TakeFile::begin(storage, video, timestamp_ns, self.expects_sound);
        for sound in self.sounds_awaiting_the_first_picture.drain(..) {
            if file.takes_sound_of(&sound.configuration) {
                file.add_sound(sound.access_unit, sound.timestamp_ns, &sound.configuration);
            }
        }
        self.file = Some(file);
        let mut state = self.shared.lock();
        state
            .notices
            .push(TakeNotice::Info(format!("writing {}", path.display())));
        state.file_being_written = Some(path);
        Ok(())
    }

    fn end_the_file(&mut self) {
        let Some(file) = self.file.take() else {
            return;
        };
        let EndedTakeFile {
            pictures,
            seconds,
            bytes,
            cut_short_by,
        } = file.end();
        let mut state = self.shared.lock();
        let path = state.file_being_written.take().unwrap_or_default();
        let wrote = format!(
            "wrote {}: {seconds:.1} s, {pictures} pictures, {:.1} MB",
            path.display(),
            bytes as f64 / 1e6
        );
        state.notices.push(match cut_short_by {
            None => TakeNotice::Info(wrote),
            Some(refusal) => TakeNotice::Warn(format!("{wrote}, cut short: {refusal}")),
        });
    }

    fn refuse_until_a_keyframe(&mut self, reason: String) -> io::Result<()> {
        self.awaits_a_keyframe = true;
        self.shared.lock().refused_because = Some(reason);
        Ok(())
    }

    fn warn(&self, message: &str) {
        self.shared
            .lock()
            .notices
            .push(TakeNotice::Warn(message.to_string()));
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
