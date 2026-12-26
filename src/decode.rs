//! Reads a picture upright, and a GIF frame by frame.
use crate::{
    LARGEST_GIF, MAX_GIF_FRAMES, MAX_GIF_PIXELS, MAX_PIXELS, RasterError,
    error::Reading,
    options::{Crop, Grid, Size},
    svg::{self, Drawing},
};
use gif::{ColorOutput, DecodeOptions, DisposalMethod, MemoryLimit};
use image::{
    DynamicImage, GrayImage, ImageDecoder, ImageFormat, RgbImage, Rgba, RgbaImage,
    codecs::{jpeg::JpegDecoder, png::PngDecoder, webp::WebPDecoder},
    metadata::Orientation,
};
use jpeg_decoder::{CodingProcess, ImageInfo, PixelFormat};
use std::{
    fmt,
    io::{BufRead, Cursor, Seek},
    num::{NonZeroU32, NonZeroU64},
};

/// What a file is, by what is in it.
#[derive(Debug)]
pub(crate) enum Stored {
    Coded(Codec),
    Gif,
    Svg(Box<Drawing>),
}

/// The formats that are read as pixels in one go.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Codec {
    Jpeg,
    Png,
    WebP,
}

/// Whether a picture moves. A GIF of one frame is a still like the others.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Motion {
    Still,
    Gif {
        frames: u64,
        centis: u64,
    },
    /// An animated PNG or WebP, whose first picture is the one read.
    FirstOnly,
}

/// Playing a GIF costs fuel for every pixel of every frame, so a longer one shows its beginning.
const MOST_PLAYED: u64 = 1_000_000_000;

/// What a file says about itself, before its pixels are read.
#[derive(Debug)]
pub(crate) struct Header {
    pub(crate) stored: Stored,
    /// As people see it, with the photo's turn applied. An SVG is drawn at this size.
    pub(crate) size: Size,
    pub(crate) reading: Reading,
    pub(crate) motion: Motion,
}

impl Header {
    pub(crate) fn frames(&self) -> u64 {
        match self.motion {
            Motion::Gif { frames, .. } => frames,
            Motion::Still | Motion::FirstOnly => 1,
        }
    }

    pub(crate) fn pixels(&self) -> u64 {
        self.size.pixels().saturating_mul(self.frames())
    }

    /// The grid that cuts it: none for a GIF, which has its frames already.
    pub(crate) fn grid(&self, asked: Option<Grid>) -> Option<Grid> {
        asked.filter(|_| !matches!(self.stored, Stored::Gif))
    }

    /// Whether `raster gif` takes it, with nothing else beside it.
    pub(crate) fn joins(&self) -> bool {
        self.frames() <= MAX_GIF_FRAMES && self.pixels() <= MAX_GIF_PIXELS
    }

    /// The frames worth playing to look at it: all of them, unless the GIF is very long.
    pub(crate) fn played(&self) -> u64 {
        let most = MOST_PLAYED / self.size.pixels().max(1);
        self.frames().min(most).max(1)
    }

    /// `width` is for an SVG, which has pixels only once it is drawn.
    pub(crate) fn read(
        source: &str,
        bytes: &[u8],
        width: Option<NonZeroU32>,
    ) -> Result<Self, RasterError> {
        let stored = stored(source, bytes)?;
        let whole = |(size, motion)| (size, motion, Reading::Whole);
        let (size, motion, reading) = match &stored {
            Stored::Svg(drawing) => whole((drawn_size(source, drawing, width)?, Motion::Still)),
            Stored::Gif => whole(film_size(source, bytes)?),
            Stored::Coded(codec) => coded_size(source, *codec, bytes)?,
        };
        if let Some(width) = width.filter(|_| !matches!(stored, Stored::Svg(_))) {
            return Err(RasterError::WidthOfPixels {
                source: source.to_owned(),
                bounds: size.scaled(width.get(), size.width),
            });
        }
        Ok(Self {
            stored,
            size,
            reading,
            motion,
        })
    }
}

fn drawn_size(
    source: &str,
    drawing: &Drawing,
    width: Option<NonZeroU32>,
) -> Result<Size, RasterError> {
    let size = drawing.size(width);
    if size.pixels() > MAX_PIXELS {
        return Err(drawn_too_large(source, drawing, size));
    }
    Ok(size)
}

fn drawn_too_large(source: &str, drawing: &Drawing, size: Size) -> RasterError {
    let width = NonZeroU32::new(size.within(LARGEST_GIF).width);
    RasterError::DrawnTooLarge {
        source: source.to_owned(),
        size,
        width: width.filter(|width| drawing.size(Some(*width)).pixels() <= MAX_PIXELS),
    }
}

fn film_size(source: &str, bytes: &[u8]) -> Result<(Size, Motion), RasterError> {
    let mut options = DecodeOptions::new();
    options.skip_frame_decoding(true);
    let mut decoder = options.read_info(bytes).map_err(damaged(source))?;
    let size = Size::new(decoder.width().into(), decoder.height().into());
    fits(source, size, Reading::Whole)?;
    let (mut frames, mut centis) = (0, 0);
    while let Some(frame) = decoder.next_frame_info().map_err(damaged(source))? {
        frames += 1;
        centis += u64::from(shown_for(frame.delay));
    }
    match frames {
        0 => Err(damaged(source)("it has no frames")),
        1 => Ok((size, Motion::Still)),
        _ => Ok((size, Motion::Gif { frames, centis })),
    }
}

fn coded_size(
    source: &str,
    codec: Codec,
    bytes: &[u8],
) -> Result<(Size, Motion, Reading), RasterError> {
    let (mut decoder, motion) = decoder(source, codec, Cursor::new(bytes))?;
    let turn = decoder.orientation().map_err(damaged(source))?;
    let (width, height) = decoder.dimensions();
    let sideways = matches!(
        turn,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let size = if sideways {
        Size::new(height, width)
    } else {
        Size::new(width, height)
    };
    let reading = match (codec, decoder.color_type().bytes_per_pixel()) {
        (Codec::Jpeg, _) if size.pixels() > MAX_PIXELS => {
            let (_, info) = large_jpeg(source, bytes)?;
            match (info.coding_process, info.pixel_format) {
                (CodingProcess::DctSequential, PixelFormat::RGB24 | PixelFormat::L8) => {
                    Reading::Halved
                }
                _ => Reading::WholeJpeg,
            }
        }
        (_, bytes @ 5..) => Reading::Deep(bytes),
        _ => Reading::Whole,
    };
    fits(source, size, reading)?;
    Ok((size, motion, reading))
}

/// A decoder that can halve a JPEG, which `image` has none of. It has read as far as the size.
fn large_jpeg<'a>(
    source: &str,
    bytes: &'a [u8],
) -> Result<(jpeg_decoder::Decoder<&'a [u8]>, ImageInfo), RasterError> {
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.read_info().map_err(damaged(source))?;
    let info = decoder.info();
    let info = info.ok_or_else(|| damaged(source)("it has no size"))?;
    Ok((decoder, info))
}

/// The JPEG as it is stored, at half its size. The format allows that without ever holding the
/// whole picture.
fn halved(source: &str, bytes: &[u8]) -> Result<DynamicImage, RasterError> {
    let (mut decoder, info) = large_jpeg(source, bytes)?;
    let (width, height) = decoder
        .scale(info.width.div_ceil(2), info.height.div_ceil(2))
        .map_err(damaged(source))?;
    let pixels = decoder.decode().map_err(damaged(source))?;
    let (width, height) = (width.into(), height.into());
    let picture = match info.pixel_format {
        PixelFormat::RGB24 => RgbImage::from_raw(width, height, pixels).map(DynamicImage::from),
        PixelFormat::L8 => GrayImage::from_raw(width, height, pixels).map(DynamicImage::from),
        // `RgbImage` would take their bytes for colours. `Header::read` refuses them.
        PixelFormat::L16 | PixelFormat::CMYK32 => None,
    };
    picture.ok_or_else(|| damaged(source)("its pixels are not all there"))
}

/// Browsers show a frame with next to no delay for a tenth of a second.
pub(crate) fn shown_for(centis: u16) -> u16 {
    if centis < 2 { 10 } else { centis }
}

fn damaged<E: fmt::Display>(source: &str) -> impl Fn(E) -> RasterError {
    move |cause| RasterError::Damaged {
        source: source.to_owned(),
        cause: cause.to_string(),
    }
}

fn stored(source: &str, bytes: &[u8]) -> Result<Stored, RasterError> {
    if svg::is_svg(bytes) {
        return Ok(Stored::Svg(Box::new(Drawing::read(source, bytes)?)));
    }
    let source = source.to_owned();
    match image::guess_format(bytes) {
        Ok(ImageFormat::Jpeg) => Ok(Stored::Coded(Codec::Jpeg)),
        Ok(ImageFormat::Png) => Ok(Stored::Coded(Codec::Png)),
        Ok(ImageFormat::WebP) => Ok(Stored::Coded(Codec::WebP)),
        Ok(ImageFormat::Gif) => Ok(Stored::Gif),
        // The guess names other formats raster has no reader for; the refusal is the same.
        Ok(_) | Err(_) if heic(bytes) => Err(RasterError::Heic { source }),
        Ok(_) | Err(_) => Err(RasterError::NotAPicture { source }),
    }
}

/// The brands of an ISO media file: the main one, a version, then the compatible ones. An AVIF
/// may call itself `mif1` too, and the HEIC command can't read it.
fn heic(bytes: &[u8]) -> bool {
    let Some((length, rest)) = bytes.split_first_chunk::<4>() else {
        return false;
    };
    let Some(brands) = rest.strip_prefix(b"ftyp") else {
        return false;
    };
    let length = usize::try_from(u32::from_be_bytes(*length)).unwrap_or(usize::MAX);
    let brands = &brands[..length.saturating_sub(8).min(brands.len())];
    let brands = brands.as_chunks::<4>().0;
    let hevc = |brand: &[u8; 4]| brand.starts_with(b"he") || matches!(brand, b"mif1" | b"msf1");
    brands.iter().any(hevc) && !brands.iter().any(|brand| brand.starts_with(b"avi"))
}

fn fits(source: &str, size: Size, reading: Reading) -> Result<(), RasterError> {
    if size.pixels() == 0 {
        return Err(damaged(source)("it has no pixels"));
    }
    if size.pixels() > reading.most() {
        return Err(RasterError::TooManyPixels {
            source: source.to_owned(),
            size,
            reading,
        });
    }
    Ok(())
}

fn decoder<'a>(
    source: &str,
    codec: Codec,
    bytes: impl BufRead + Seek + 'a,
) -> Result<(Box<dyn ImageDecoder + 'a>, Motion), RasterError> {
    let motion = |moves| {
        if moves {
            Motion::FirstOnly
        } else {
            Motion::Still
        }
    };
    Ok(match codec {
        Codec::Png => {
            let decoder = PngDecoder::new(bytes).map_err(damaged(source))?;
            let moves = decoder.is_apng().map_err(damaged(source))?;
            (Box::new(decoder), motion(moves))
        }
        Codec::WebP => {
            let decoder = WebPDecoder::new(bytes).map_err(damaged(source))?;
            let moves = decoder.has_animation();
            (Box::new(decoder), motion(moves))
        }
        Codec::Jpeg => {
            let decoder = JpegDecoder::new(bytes).map_err(damaged(source))?;
            (Box::new(decoder), Motion::Still)
        }
    })
}

/// The whole picture, upright, in 8-bit RGB, or RGBA where some of it is see-through. A GIF gives
/// its first frame, and a JPEG too large to hold comes at half its size.
pub(crate) fn picture(
    source: &str,
    header: &Header,
    bytes: Vec<u8>,
) -> Result<DynamicImage, RasterError> {
    let mut picture = match &header.stored {
        Stored::Gif => {
            let mut film = Film::open(source, bytes)?;
            film.advance()?
                .ok_or_else(|| damaged(source)("it has no frames"))?;
            film.canvas.into()
        }
        Stored::Svg(drawing) => drawing
            .draw(header.size)
            .ok_or_else(|| drawn_too_large(source, drawing, header.size))?
            .into(),
        Stored::Coded(codec) if header.reading == Reading::Halved => {
            // `image` copies the file, so its decoder goes before the pixels come.
            let turn = decoder(source, *codec, Cursor::new(bytes.as_slice()))?
                .0
                .orientation()
                .map_err(damaged(source))?;
            let mut picture = halved(source, &bytes)?;
            drop(bytes);
            picture.apply_orientation(turn);
            picture
        }
        Stored::Coded(codec) => {
            let (mut decoder, _) = decoder(source, *codec, Cursor::new(bytes))?;
            let turn = decoder.orientation().map_err(damaged(source))?;
            let mut picture = DynamicImage::from_decoder(decoder).map_err(damaged(source))?;
            picture.apply_orientation(turn);
            picture
        }
    };
    if !matches!(
        picture,
        DynamicImage::ImageRgb8(_) | DynamicImage::ImageRgba8(_)
    ) {
        picture = if picture.color().has_alpha() {
            picture.into_rgba8().into()
        } else {
            picture.into_rgb8().into()
        };
    }
    Ok(without_idle_alpha(picture))
}

pub(crate) fn see_through(picture: &DynamicImage) -> bool {
    picture.color().has_alpha()
}

/// Whether any frame of a GIF lets something through, of those worth playing: one that starts
/// opaque can still clear a part later.
pub(crate) fn see_through_film(
    source: &str,
    header: &Header,
    bytes: Vec<u8>,
) -> Result<bool, RasterError> {
    let mut film = Film::open(source, bytes)?;
    for _ in 0..header.played() {
        if film.advance()?.is_none() {
            break;
        }
        if !opaque(&film.canvas) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn opaque(pixels: &RgbaImage) -> bool {
    pixels.pixels().all(|pixel| pixel.0[3] == 255)
}

/// Many opaque pictures are stored with an alpha channel that says nothing.
pub(crate) fn without_idle_alpha(picture: DynamicImage) -> DynamicImage {
    match picture {
        DynamicImage::ImageRgba8(pixels) if opaque(&pixels) => {
            DynamicImage::ImageRgba8(pixels).into_rgb8().into()
        }
        other => other,
    }
}

/// The part of `picture` that `crop` covers, cut at the picture's edge as ImageMagick does. The
/// crop counts the pixels of the file, also where `picture` has half of them.
pub(crate) fn cut(
    source: &str,
    header: &Header,
    picture: DynamicImage,
    crop: Option<Crop>,
) -> Result<DynamicImage, RasterError> {
    let Some(crop) = crop else {
        return Ok(picture);
    };
    let size = header.size;
    if Size::new(crop.width, crop.height).pixels() == 0
        || crop.x >= size.width
        || crop.y >= size.height
    {
        return Err(RasterError::CropOutside {
            source: source.to_owned(),
            crop,
            size,
        });
    }
    let crop = if header.reading == Reading::Halved {
        crop.halved(size)
    } else {
        crop
    };
    let part = picture.crop_imm(crop.x, crop.y, crop.width, crop.height);
    Ok(without_idle_alpha(part))
}

/// Plays a GIF: each `advance` draws the next frame on the canvas, over what stays of the last.
/// Only the canvas is in memory, however long the GIF is.
pub(crate) struct Film {
    source: String,
    decoder: gif::Decoder<Cursor<Vec<u8>>>,
    pub(crate) canvas: RgbaImage,
    after: Afterwards,
}

/// What happens to a frame before the next is drawn.
enum Afterwards {
    Stay,
    Clear { left: u32, top: u32, size: Size },
    Undo(RgbaImage),
}

pub(crate) const CLEAR: Rgba<u8> = Rgba([0; 4]);

impl Film {
    pub(crate) fn open(source: &str, bytes: Vec<u8>) -> Result<Self, RasterError> {
        let mut options = DecodeOptions::new();
        // Palette indices, a byte a pixel; the default limit is under what raster reads.
        options.set_color_output(ColorOutput::Indexed);
        options.set_memory_limit(MemoryLimit::Bytes(
            NonZeroU64::MIN.saturating_add(MAX_PIXELS),
        ));
        let decoder = options
            .read_info(Cursor::new(bytes))
            .map_err(damaged(source))?;
        let canvas = RgbaImage::new(decoder.width().into(), decoder.height().into());
        Ok(Self {
            source: source.to_owned(),
            decoder,
            canvas,
            after: Afterwards::Stay,
        })
    }

    /// Draws the next frame and gives the delay stored with it, or `None` after the last.
    pub(crate) fn advance(&mut self) -> Result<Option<u16>, RasterError> {
        match std::mem::replace(&mut self.after, Afterwards::Stay) {
            Afterwards::Stay => {}
            Afterwards::Clear { left, top, size } => {
                for y in top..top.saturating_add(size.height).min(self.canvas.height()) {
                    for x in left..left.saturating_add(size.width).min(self.canvas.width()) {
                        self.canvas.put_pixel(x, y, CLEAR);
                    }
                }
            }
            Afterwards::Undo(before) => self.canvas = before,
        }
        let shared = self.decoder.global_palette().map(palette);
        let Some(frame) = self
            .decoder
            .read_next_frame()
            .map_err(damaged(&self.source))?
        else {
            return Ok(None);
        };
        let (left, top) = (u32::from(frame.left), u32::from(frame.top));
        let size = Size::new(frame.width.into(), frame.height.into());
        self.after = match frame.dispose {
            DisposalMethod::Any | DisposalMethod::Keep => Afterwards::Stay,
            DisposalMethod::Background => Afterwards::Clear { left, top, size },
            DisposalMethod::Previous => Afterwards::Undo(self.canvas.clone()),
        };
        let mut colours = frame
            .palette
            .as_deref()
            .map(palette)
            .or(shared)
            .unwrap_or_else(|| palette(&[]));
        if let Some(clear) = frame.transparent {
            colours[usize::from(clear)] = CLEAR;
        }
        let rows = frame.buffer.chunks_exact(size.width.max(1) as usize);
        let shown = self.canvas.rows_mut().skip(top as usize);
        for (row, line) in rows.zip(shown) {
            for (index, pixel) in row.iter().zip(line.skip(left as usize)) {
                let colour = colours[usize::from(*index)];
                if colour != CLEAR {
                    *pixel = colour;
                }
            }
        }
        Ok(Some(frame.delay))
    }
}

/// An index past the palette's end draws nothing.
fn palette(colours: &[u8]) -> [Rgba<u8>; 256] {
    let mut table = [CLEAR; 256];
    for (entry, [red, green, blue]) in table.iter_mut().zip(colours.as_chunks::<3>().0) {
        *entry = Rgba([*red, *green, *blue, 255]);
    }
    table
}
