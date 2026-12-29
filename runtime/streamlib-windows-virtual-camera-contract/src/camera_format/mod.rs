// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The formats the camera offers, and the `VIDEOINFOHEADER` DirectShow names one with.

/// How a picture's bytes are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelLayout {
    /// Packed 4:2:2, `Y0 U Y1 V`.
    Yuy2,
    /// A luma plane, then a half-height plane of `U V` pairs.
    Nv12,
}

impl PixelLayout {
    /// The layout's FourCC, in `BITMAPINFOHEADER::biCompression` and in the media subtype alike.
    pub fn four_character_code(self) -> u32 {
        u32::from_le_bytes(match self {
            Self::Yuy2 => *b"YUY2",
            Self::Nv12 => *b"NV12",
        })
    }

    pub fn of_four_character_code(code: u32) -> Option<Self> {
        [Self::Yuy2, Self::Nv12]
            .into_iter()
            .find(|layout| layout.four_character_code() == code)
    }

    fn bits_per_pixel(self) -> u16 {
        match self {
            Self::Yuy2 => 16,
            Self::Nv12 => 12,
        }
    }
}

/// One format the camera delivers pictures in. Its width is a multiple of 4 and its height even, so
/// rows are packed in both layouts whatever stride rule a program goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraFormat {
    pub pixel_layout: PixelLayout,
    pub width: u32,
    pub height: u32,
}

impl CameraFormat {
    pub fn picture_bytes(self) -> usize {
        self.bytes_with_rows_of(self.width)
    }

    /// How long a picture is where each row takes the room of `pixels_a_row`.
    pub fn bytes_with_rows_of(self, pixels_a_row: u32) -> usize {
        pixels_a_row as usize * self.height as usize * self.pixel_layout.bits_per_pixel() as usize
            / 8
    }

    /// The bytes of a row `pixels` wide, NV12's rows of chroma included.
    fn row_bytes(self, pixels: u32) -> usize {
        pixels as usize
            * match self.pixel_layout {
                PixelLayout::Yuy2 => 2,
                PixelLayout::Nv12 => 1,
            }
    }

    /// The pixels each row takes the room of where `header` names this format with room to spare
    /// after its rows, or `None` where it names another. A display puts its own memory's row length
    /// in the header's width, and may leave the picture's own width to the rectangles.
    pub fn pixels_a_row_named_by(self, header: &[u8]) -> Option<u32> {
        let named = PictureNamedByAHeader::read(header)?;
        let pixels_a_row = named.format.width;
        let is_this_format = named.format.pixel_layout == self.pixel_layout
            && named.format.height == self.height
            && named.rectangles_leave_whole(self.width, self.height);
        (is_this_format
            && pixels_a_row.is_multiple_of(4)
            && (self.width..=LONGEST_ROW_PIXELS).contains(&pixels_a_row))
        .then_some(pixels_a_row)
    }

    /// Move the packed rows at the start of `picture` to where rows of `pixels_a_row` begin;
    /// `false` where `picture` has no room for them.
    pub fn move_packed_rows_apart(self, picture: &mut [u8], pixels_a_row: u32) -> bool {
        if pixels_a_row < self.width || picture.len() < self.bytes_with_rows_of(pixels_a_row) {
            return false;
        }
        let (packed, apart) = (self.row_bytes(self.width), self.row_bytes(pixels_a_row));
        if packed == 0 || packed == apart {
            return true;
        }
        // The last first, as each moves toward the end.
        for row in (0..self.picture_bytes() / packed).rev() {
            picture.copy_within(row * packed..(row + 1) * packed, row * apart);
        }
        true
    }
}

/// The longest row a display's memory is taken to have.
const LONGEST_ROW_PIXELS: u32 = 16_384;

/// A picture's length at 30 a second, in DirectShow's units of 100 nanoseconds.
pub const DEFAULT_PICTURE_INTERVAL: i64 = 333_333;
/// At 60 a second.
pub const SHORTEST_PICTURE_INTERVAL: i64 = 166_666;
/// At 5 a second.
pub const LONGEST_PICTURE_INTERVAL: i64 = 2_000_000;

/// A format and how long each of its pictures lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CameraFormatAtARate {
    pub format: CameraFormat,
    /// In units of 100 nanoseconds.
    pub picture_interval: i64,
}

/// The sizes offered whatever a project sends: what calling programs ask cameras for.
const SIZES_ALWAYS_OFFERED: [(u32, u32); 5] = [
    (1280, 720),
    (1920, 1080),
    (640, 480),
    (640, 360),
    (320, 240),
];

/// Every format the camera offers, the one a program gets by default first: the size a project
/// sends now, where the layouts take it, then the sizes always offered.
pub fn formats_offered(size_a_project_sends: Option<(u32, u32)>) -> Vec<CameraFormat> {
    let size_a_project_sends = size_a_project_sends
        .filter(|(width, height)| width.is_multiple_of(4) && height.is_multiple_of(2))
        .filter(|&(width, height)| {
            crate::shared_picture_memory::picture_words(width, height).is_some()
        });
    let other_sizes = SIZES_ALWAYS_OFFERED
        .into_iter()
        .filter(|size| Some(*size) != size_a_project_sends);
    size_a_project_sends
        .into_iter()
        .chain(other_sizes)
        .flat_map(|(width, height)| {
            [PixelLayout::Yuy2, PixelLayout::Nv12].map(|pixel_layout| CameraFormat {
                pixel_layout,
                width,
                height,
            })
        })
        .collect()
}

/// `sizeof(VIDEOINFOHEADER)`, the same in a 32-bit and a 64-bit program.
pub const VIDEO_INFO_HEADER_BYTES: usize = 88;

/// Where each field of a `VIDEOINFOHEADER` sits.
mod video_info_header_offset {
    pub(super) const SOURCE_RECTANGLE: usize = 0;
    pub(super) const TARGET_RECTANGLE: usize = 16;
    pub(super) const BIT_RATE: usize = 32;
    pub(super) const AVERAGE_TIME_PER_FRAME: usize = 40;
    pub(super) const BITMAP_HEADER_BYTES: usize = 48;
    pub(super) const BITMAP_WIDTH: usize = 52;
    pub(super) const BITMAP_HEIGHT: usize = 56;
    pub(super) const BITMAP_PLANES: usize = 60;
    pub(super) const BITMAP_BITS_PER_PIXEL: usize = 62;
    pub(super) const BITMAP_COMPRESSION: usize = 64;
    pub(super) const BITMAP_PICTURE_BYTES: usize = 68;
}
use video_info_header_offset as offset;

const BITMAP_INFO_HEADER_BYTES: u32 = 40;

/// A `VIDEOINFOHEADER` as a program wrote it, checked for nothing but its length and its layout.
struct PictureNamedByAHeader {
    format: CameraFormat,
    picture_interval: i64,
    /// The source rectangle, then the target one: left, top, right and bottom.
    rectangles: [[u32; 4]; 2],
}

impl PictureNamedByAHeader {
    fn read(header: &[u8]) -> Option<Self> {
        let header = header.get(..VIDEO_INFO_HEADER_BYTES)?;
        let word = |at: usize| {
            u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        Some(Self {
            format: CameraFormat {
                pixel_layout: PixelLayout::of_four_character_code(word(
                    offset::BITMAP_COMPRESSION,
                ))?,
                width: word(offset::BITMAP_WIDTH),
                // A YUV picture is stored top row first whichever sign its height has.
                height: (word(offset::BITMAP_HEIGHT) as i32).unsigned_abs(),
            },
            picture_interval: i64::from(word(offset::AVERAGE_TIME_PER_FRAME + 4)) << 32
                | i64::from(word(offset::AVERAGE_TIME_PER_FRAME)),
            rectangles: [offset::SOURCE_RECTANGLE, offset::TARGET_RECTANGLE]
                .map(|rectangle| [0, 4, 8, 12].map(|side| word(rectangle + side))),
        })
    }

    /// Whether both rectangles are the whole of a `width` by `height` picture, as an empty one is.
    fn rectangles_leave_whole(&self, width: u32, height: u32) -> bool {
        self.rectangles
            .iter()
            .all(|sides| [[0; 4], [0, 0, width, height]].contains(sides))
    }
}

impl CameraFormatAtARate {
    pub fn bits_per_second(self) -> u32 {
        let bits_per_picture = self.format.picture_bytes() as u64 * 8;
        let interval = self.picture_interval.max(1) as u64;
        u32::try_from(bits_per_picture * 10_000_000 / interval).unwrap_or(u32::MAX)
    }

    /// The `VIDEOINFOHEADER` naming this format.
    pub fn video_info_header(self) -> [u8; VIDEO_INFO_HEADER_BYTES] {
        let CameraFormat {
            pixel_layout,
            width,
            height,
        } = self.format;
        let mut header = [0; VIDEO_INFO_HEADER_BYTES];
        let mut write =
            |at: usize, bytes: &[u8]| header[at..at + bytes.len()].copy_from_slice(bytes);
        write(offset::BIT_RATE, &self.bits_per_second().to_le_bytes());
        write(
            offset::AVERAGE_TIME_PER_FRAME,
            &self.picture_interval.to_le_bytes(),
        );
        write(
            offset::BITMAP_HEADER_BYTES,
            &BITMAP_INFO_HEADER_BYTES.to_le_bytes(),
        );
        write(offset::BITMAP_WIDTH, &width.to_le_bytes());
        write(offset::BITMAP_HEIGHT, &height.to_le_bytes());
        write(offset::BITMAP_PLANES, &1_u16.to_le_bytes());
        write(
            offset::BITMAP_BITS_PER_PIXEL,
            &pixel_layout.bits_per_pixel().to_le_bytes(),
        );
        write(
            offset::BITMAP_COMPRESSION,
            &pixel_layout.four_character_code().to_le_bytes(),
        );
        write(
            offset::BITMAP_PICTURE_BYTES,
            &(self.format.picture_bytes() as u32).to_le_bytes(),
        );
        header
    }

    /// The format a program names with `header`, or `None` where it names none of `offered`. A
    /// rate the camera does not deliver at becomes the nearest one it does.
    pub fn of_video_info_header(header: &[u8], offered: &[CameraFormat]) -> Option<Self> {
        let named = PictureNamedByAHeader::read(header)?;
        let format = named.format;
        // The camera draws into no part of a picture.
        if !offered.contains(&format) || !named.rectangles_leave_whole(format.width, format.height)
        {
            return None;
        }
        Some(Self {
            format,
            picture_interval: if named.picture_interval <= 0 {
                DEFAULT_PICTURE_INTERVAL
            } else {
                named
                    .picture_interval
                    .clamp(SHORTEST_PICTURE_INTERVAL, LONGEST_PICTURE_INTERVAL)
            },
        })
    }
}

#[cfg(test)]
mod tests;
