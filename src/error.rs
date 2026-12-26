//! Every way a command fails. Each says what to type next, where something can be typed.
use crate::{
    LARGEST_GIF, MAX_GIF_FRAMES, MAX_GIF_PIXELS, MAX_INPUT_BYTES, MAX_JPEG_PIXELS, MAX_PIXELS,
    SMALLEST_CELL, STILL_FRAMES,
    options::{Crop, Grid, Size, millions, round_weight, weight},
};
use dekopon_provider_sdk::{
    asset::AssetError,
    provider::{Code, Failure},
};
use std::{fmt, io, num::NonZeroU32};

/// Why there is nothing to make a video of.
#[derive(Clone, Copy, Debug)]
pub enum Motionless {
    Picture,
    /// `--grid` cuts pictures, not GIFs.
    GifOfOneFrame,
    /// An animated PNG or WebP.
    FirstOnly,
}

/// How a picture's pixels are read, which decides how many it may have.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reading {
    Whole,
    /// Whole, with 16 bits a colour: this many bytes a pixel.
    Deep(u8),
    /// A JPEG that wouldn't fit whole, at half its size.
    Halved,
    /// A JPEG that wouldn't fit and isn't halved. A progressive one takes as much memory either
    /// way, and a CMYK one has colours the smaller copy can't keep.
    WholeJpeg,
}

impl Reading {
    pub(crate) fn most(self) -> u64 {
        match self {
            Self::Whole | Self::WholeJpeg => MAX_PIXELS,
            // They take twice the memory, so fewer of those pixels fit.
            Self::Deep(bytes) => MAX_PIXELS * 4 / u64::from(bytes.max(4)),
            Self::Halved => MAX_JPEG_PIXELS,
        }
    }
}

#[derive(Debug)]
pub enum RasterError {
    /// The broker refused to open, read, write or attach a file.
    Broker(AssetError),
    TooHeavy {
        source: String,
        bytes: u64,
    },
    Heic {
        source: String,
    },
    NotAPicture {
        source: String,
    },
    Damaged {
        source: String,
        cause: String,
    },
    TooManyPixels {
        source: String,
        size: Size,
        reading: Reading,
    },
    /// A GIF is made of whole pictures, and this JPEG is read at half its size.
    TooLargeForGif {
        source: String,
        size: Size,
    },
    /// Not well-formed, or without a size. It is read to `line` and `column`.
    SvgMistake {
        source: String,
        cause: String,
        line: u32,
        column: u32,
    },
    /// An SVG, at its own size or at the `--width` asked for. `width` is one that fits, which an
    /// SVG of an extreme shape has none of.
    DrawnTooLarge {
        source: String,
        size: Size,
        width: Option<NonZeroU32>,
    },
    /// `--width` was given for a picture that has pixels already. `bounds` has that width.
    WidthOfPixels {
        source: String,
        bounds: Size,
    },
    CropOutside {
        source: String,
        crop: Crop,
        size: Size,
    },
    /// The grid leaves cells too small to show anything.
    GridTooFine {
        source: String,
        grid: Grid,
        size: Size,
    },
    SeeThrough {
        source: String,
    },
    /// A video was asked of a picture that doesn't move, or of an animation raster reads only the
    /// first picture of.
    NoVideo {
        source: String,
        why: Motionless,
    },
    /// One GIF is too long to join another, or to become a video.
    GifTooLong {
        source: String,
        frames: u64,
        pixels: u64,
    },
    /// The files have too many frames together; `longest` has the most.
    TooManyFramesTogether {
        longest: String,
        frames: u64,
    },
    /// The files are too much together. Shrinking `largest` to `bounds` makes room.
    TooManyPixelsTogether {
        largest: String,
        moving: bool,
        bounds: Size,
        pixels: u64,
    },
    FileCount,
    CannotFit {
        limit: usize,
        size: Size,
        bytes: usize,
    },
    Encode(String),
    OutputClosed(io::Error),
}

impl fmt::Display for RasterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Broker(error) => write!(f, "the file could not be passed on: {error}"),
            Self::TooHeavy { source, bytes } => write!(
                f,
                "{source} is {} MB and raster reads files up to {} MB. Ask for a smaller copy of it.",
                bytes / 1_000_000,
                MAX_INPUT_BYTES / 1_000_000
            ),
            Self::Heic { source } => write!(
                f,
                "{source} is a HEIC photo, which raster can't read. first: heic --format auto {source}"
            ),
            Self::NotAPicture { source } => write!(
                f,
                "{source} is not a JPEG, PNG, WebP, GIF or SVG, and raster reads only those. Ask for it as a JPEG or PNG."
            ),
            Self::Damaged { source, cause } => write!(
                f,
                "{source} is damaged and can't be read: {cause}. Ask for the picture again."
            ),
            Self::TooManyPixels {
                source,
                size,
                reading,
            } => write!(
                f,
                "{source} is {size}, {} pixels, and raster reads up to {}{}. Ask for a smaller copy of it.",
                millions(size.pixels()),
                millions(reading.most()),
                match reading {
                    Reading::Whole | Reading::Halved => "",
                    Reading::Deep(_) => " with 16 bits a colour",
                    Reading::WholeJpeg => " of a progressive or CMYK JPEG",
                }
            ),
            Self::TooLargeForGif { source, size } => write!(
                f,
                "{source} is {size}, {} pixels, and raster gif takes pictures of up to {}. Shrink it first: raster convert {source} --resize {LARGEST_GIF}",
                millions(size.pixels()),
                millions(MAX_PIXELS)
            ),
            Self::SvgMistake {
                source,
                cause,
                line,
                column,
            } => write!(
                f,
                "{source} is an SVG with a mistake at line {line}, column {column}: {cause}. Fix it there and attach it again."
            ),
            Self::DrawnTooLarge {
                source,
                size,
                width,
            } => {
                write!(
                    f,
                    "{source} is an SVG that would be {size}, {} pixels, and raster draws up to {}. ",
                    millions(size.pixels()),
                    millions(MAX_PIXELS)
                )?;
                match width {
                    Some(width) => write!(
                        f,
                        "Draw it smaller: raster convert {source} --width {width}"
                    ),
                    None => f.write_str(
                        "No --width makes it fit: give the SVG a smaller width or height and attach it again.",
                    ),
                }
            }
            Self::WidthOfPixels { source, bounds } => write!(
                f,
                "--width is for an SVG, and {source} is none. Make it smaller instead: raster convert {source} --resize {bounds}"
            ),
            Self::CropOutside { source, crop, size } => write!(
                f,
                "--crop {crop} is outside {source}, which is {size}. Its left edge goes up to {} and its top edge up to {}.",
                size.width.saturating_sub(1),
                size.height.saturating_sub(1)
            ),
            Self::GridTooFine { source, grid, size } => write!(
                f,
                "--grid {grid} cuts {source}, which is {size}, into cells of {}, and a cell is at least {SMALLEST_CELL} pixels on each side. This picture has room for up to {} columns and {} rows.",
                grid.cell(*size),
                size.width / SMALLEST_CELL,
                size.height / SMALLEST_CELL
            ),
            Self::SeeThrough { source } => write!(
                f,
                "{source} has see-through parts and a JPEG has none. Say what goes behind it: --background white, or keep --format png"
            ),
            Self::NoVideo { source, why } => match why {
                Motionless::Picture => write!(
                    f,
                    "{source} doesn't move, so there is no video to make. Make a GIF of two or more pictures first: raster gif {source} chat-asset:<another>, or of one picture that holds nine frames: raster gif {source} --grid 3x3. Then: raster convert chat-asset:<that GIF> --format mp4"
                ),
                Motionless::GifOfOneFrame => write!(
                    f,
                    "{source} is a GIF of one frame, so there is no video to make. Add another picture to it first: raster gif {source} chat-asset:<another>. Then: raster convert chat-asset:<that GIF> --format mp4"
                ),
                Motionless::FirstOnly => write!(
                    f,
                    "{source} is an animation, and raster reads only its first picture, so there is no video to make. Ask for it as a GIF."
                ),
            },
            Self::GifTooLong {
                source,
                frames,
                pixels,
            } => write!(
                f,
                "{source} has {frames} frames, {} pixels; raster makes a GIF or a video of up to {MAX_GIF_FRAMES} frames and {} pixels. raster convert {source} shows {STILL_FRAMES} of its frames",
                millions(*pixels),
                millions(MAX_GIF_PIXELS)
            ),
            Self::TooManyFramesTogether { longest, frames } => write!(
                f,
                "together these have {frames} frames, and raster gif reads up to {MAX_GIF_FRAMES}. Join a still of {STILL_FRAMES} frames in place of {longest}: raster convert {longest}"
            ),
            Self::TooManyPixelsTogether {
                largest,
                moving,
                bounds,
                pixels,
            } => write!(
                f,
                "together these are {} pixels, and raster gif reads up to {}. Shrink each first: raster {} {largest} --resize {bounds}",
                millions(*pixels),
                millions(MAX_GIF_PIXELS),
                if *moving { "gif" } else { "convert" }
            ),
            Self::FileCount => f.write_str("raster gif takes one to five files at a time"),
            Self::CannotFit { limit, size, bytes } => write!(
                f,
                "a limit of {} is too small: at {size} this still takes {}. Try --max-bytes {}kB",
                round_weight(*limit),
                weight(*bytes),
                bytes / 1_000 + 1
            ),
            Self::Encode(cause) => write!(
                f,
                "the new picture could not be written: {cause}. Try it smaller: --resize 2000x2000"
            ),
            Self::OutputClosed(error) => write!(f, "nothing reads the answer: {error}"),
        }
    }
}

impl Failure for RasterError {
    fn code(&self) -> Code {
        Code::new(match self {
            Self::Broker(error) => error.code.as_str(),
            Self::TooHeavy { .. } => "input-limit",
            Self::Heic { .. } | Self::NotAPicture { .. } => "unsupported-format",
            Self::Damaged { .. } | Self::SvgMistake { .. } => "damaged-picture",
            Self::WidthOfPixels { .. } => "width-of-pixels",
            Self::TooManyPixels { .. }
            | Self::TooLargeForGif { .. }
            | Self::DrawnTooLarge { .. }
            | Self::GifTooLong { .. }
            | Self::TooManyFramesTogether { .. }
            | Self::TooManyPixelsTogether { .. } => "pixel-limit",
            Self::CropOutside { .. } => "crop-outside",
            Self::GridTooFine { .. } => "grid-too-fine",
            Self::SeeThrough { .. } => "see-through",
            Self::NoVideo { .. } => "no-motion",
            Self::FileCount => "file-count",
            Self::CannotFit { .. } => "cannot-fit",
            Self::Encode(_) => "encode-failed",
            Self::OutputClosed(_) => "output-closed",
        })
    }
}
