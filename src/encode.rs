//! Writes a picture or a GIF that keeps its limit, giving up quality first and then size.
use crate::{
    RasterError,
    decode::see_through,
    options::{Size, round_weight},
};
use fast_image_resize::{FilterType, MulDiv, ResizeAlg, ResizeOptions, Resizer};
use image::{
    DynamicImage, ExtendedColorType, ImageEncoder, Rgb, RgbImage,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType as PngFilter, PngEncoder},
    },
    imageops,
};

/// How a picture that doesn't move is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Format {
    Jpeg,
    Png,
}

impl Format {
    pub(crate) const fn content_type(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
        }
    }
}

/// Below this a JPEG shows its blocks, so the size goes down instead.
const LEAST_QUALITY: u8 = 70;
/// Nothing is worth looking at under this many pixels on its longer side.
pub(crate) const SMALLEST_EDGE: u32 = 64;
/// Above this many pixels, a sample of the rows tells whether a full try is worth its cost.
const SAMPLED_PIXELS: u64 = 4_000_000;
const SAMPLED_BANDS: usize = 8;
/// A PNG above this many pixels leaves fuel for few tries, so its size goes down in large steps.
const COSTLY_PNG_PIXELS: u64 = 16_000_000;

/// An encoded file, and the size that kept it within the limit.
#[derive(Debug)]
pub(crate) struct Fitted {
    pub(crate) bytes: Vec<u8>,
    pub(crate) size: Size,
}

/// Takes the picture, so that a large one and its copies never share the memory: each step drops
/// what it read.
pub(crate) fn resized(mut picture: DynamicImage, size: Size) -> Result<DynamicImage, RasterError> {
    let failed = |error: &dyn std::error::Error| RasterError::Encode(error.to_string());
    // A see-through pixel still has a colour, which must not bleed into its neighbours.
    let alpha = see_through(&picture).then(MulDiv::new);
    if let Some(alpha) = &alpha {
        alpha
            .multiply_alpha_inplace(&mut picture)
            .map_err(|error| failed(&error))?;
    }
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .use_alpha(false);
    for step in [Size::new(picture.width(), size.height), size] {
        let mut smaller = DynamicImage::new(step.width, step.height, picture.color());
        Resizer::new()
            .resize(&picture, &mut smaller, &options)
            .map_err(|error| failed(&error))?;
        picture = smaller;
    }
    if let Some(alpha) = &alpha {
        alpha
            .divide_alpha_inplace(&mut picture)
            .map_err(|error| failed(&error))?;
    }
    Ok(picture)
}

/// Puts one colour behind the see-through parts.
pub(crate) fn flattened(picture: DynamicImage, behind: Rgb<u8>) -> RgbImage {
    let DynamicImage::ImageRgba8(pixels) = picture else {
        return picture.into_rgb8();
    };
    let mut flat = RgbImage::new(pixels.width(), pixels.height());
    for (pixel, flat) in pixels.pixels().zip(flat.pixels_mut()) {
        let [red, green, blue, alpha] = pixel.0;
        let over = |front: u8, back: u8| {
            let mixed =
                u16::from(front) * u16::from(alpha) + u16::from(back) * u16::from(255 - alpha);
            // A weighted mean of two bytes is a byte.
            ((mixed + 127) / 255) as u8
        };
        let [r, g, b] = behind.0;
        *flat = Rgb([over(red, r), over(green, g), over(blue, b)]);
    }
    flat
}

fn encode(
    pixels: &[u8],
    size: Size,
    colour: ExtendedColorType,
    format: Format,
    quality: u8,
) -> Result<Vec<u8>, RasterError> {
    let mut out = Vec::new();
    match format {
        Format::Jpeg => JpegEncoder::new_with_quality(&mut out, quality).write_image(
            pixels,
            size.width,
            size.height,
            colour,
        ),
        Format::Png => {
            PngEncoder::new_with_quality(&mut out, CompressionType::Default, PngFilter::Adaptive)
                .write_image(pixels, size.width, size.height, colour)
        }
    }
    .map_err(|error| RasterError::Encode(error.to_string()))?;
    Ok(out)
}

/// What a large picture's file would weigh, from eight bands of its rows. A PNG of 48 million
/// pixels costs more than a whole call may use, and most of them could never fit.
fn sampled_weight(
    picture: &DynamicImage,
    format: Format,
    quality: u8,
) -> Result<Option<usize>, RasterError> {
    let size = Size::new(picture.width(), picture.height());
    let rows = size.height as usize;
    let band = (rows / 64).next_multiple_of(16);
    if size.pixels() < SAMPLED_PIXELS || rows < band * SAMPLED_BANDS * 2 {
        return Ok(None);
    }
    let pixels = picture.as_bytes();
    let stride = pixels.len() / rows;
    let mut sample = Vec::with_capacity(stride * band * SAMPLED_BANDS);
    for index in 0..SAMPLED_BANDS {
        let top = (rows - band) * index / (SAMPLED_BANDS - 1);
        sample.extend_from_slice(&pixels[top * stride..(top + band) * stride]);
    }
    let taken = band * SAMPLED_BANDS;
    let sampled = Size::new(size.width, u32::try_from(taken).unwrap_or(u32::MAX));
    let bytes = encode(&sample, sampled, picture.color().into(), format, quality)?.len();
    Ok(Some(scale(bytes, rows as f64 / taken as f64)))
}

pub(crate) fn scale(bytes: usize, by: f64) -> usize {
    (bytes as f64 * by) as usize
}

/// Lowers a JPEG's quality to 70, then the size, until the file is within `limit`. Gives the
/// quality that did it.
pub(crate) fn still(
    mut picture: DynamicImage,
    format: Format,
    mut quality: u8,
    limit: usize,
) -> Result<(Fitted, u8), RasterError> {
    let asked = Size::new(picture.width(), picture.height());
    let mut size = asked;
    // A large PNG costs too much to try twice, so one likely to be over is not tried at all.
    let doubt = match format {
        Format::Jpeg => 1.25,
        Format::Png => 0.95,
    };
    loop {
        let sampled = sampled_weight(&picture, format, quality)?;
        let bytes = if let Some(bytes) = sampled.filter(|bytes| *bytes > scale(limit, doubt)) {
            bytes
        } else {
            let colour = picture.color().into();
            let bytes = encode(picture.as_bytes(), size, colour, format, quality)?;
            if bytes.len() <= limit {
                return Ok((Fitted { bytes, size }, quality));
            }
            bytes.len()
        };
        if format == Format::Jpeg && quality > LEAST_QUALITY {
            quality = LEAST_QUALITY;
        } else {
            let mut edge = smaller_edge(size, bytes, limit)?;
            if format == Format::Png && size.pixels() > COSTLY_PNG_PIXELS {
                edge = edge.min(size.edge() / 4 * 3);
            }
            size = asked.scaled(edge, asked.edge());
            picture = resized(picture, size)?;
        }
    }
}

/// The longer side likely to fit: always under the last one, and never under the smallest.
pub(crate) fn smaller_edge(size: Size, bytes: usize, limit: usize) -> Result<u32, RasterError> {
    let edge = size.edge();
    if edge <= SMALLEST_EDGE {
        return Err(RasterError::CannotFit { limit, size, bytes });
    }
    // A file's bytes follow its pixels, so its sides follow the square root.
    let likely = f64::from(edge) * (limit as f64 / bytes.max(1) as f64).sqrt() * MARGIN;
    Ok((likely as u32).clamp(SMALLEST_EDGE, edge - 1))
}

/// Leaves room, on each side, for a small picture taking more bytes for each pixel.
pub(crate) const MARGIN: f64 = 0.93;

/// One picture of a GIF, no larger than the GIF will be.
pub(crate) struct Frame {
    pub(crate) picture: DynamicImage,
    pub(crate) centis: u16,
}

impl Frame {
    /// Fits within a square of `edge`, like any other resize: a small picture stays as it is
    /// until the GIF is smaller still.
    fn size(&self, edge: u32) -> Size {
        Size::new(self.picture.width(), self.picture.height()).within(Size::new(edge, edge))
    }
}

/// The smallest canvas that holds every frame.
fn canvas(frames: &[Frame], edge: u32) -> Size {
    let sizes = frames.iter().map(|frame| frame.size(edge));
    sizes.fold(Size::new(1, 1), Size::and)
}

/// What kept a GIF or a video smaller than it was asked to be.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Held {
    Weight,
    /// Drawing so many frames any larger would use up the fuel of the call.
    Fuel,
}

impl Held {
    /// How the answer goes on after the size it was shrunk from.
    pub(crate) fn why(self, limit: usize, frames: &str) -> String {
        match self {
            Self::Weight => format!(" to fit {}", round_weight(limit)),
            Self::Fuel => format!(": {frames} are too much work any larger"),
        }
    }
}

/// A GIF is tried at this size first, to learn what its frames cost.
const PROBE_EDGE: u32 = 640;
/// Measured on the component, and rounded up: drawing a pixel, and learning colours from one.
const DRAW_FUEL: u64 = 600;
const LEARN_FUEL: u64 = 12_000;

/// Makes the largest looping GIF of `frames` within `limit` and `fuel`, and says what held it.
pub(crate) fn moving(
    frames: &[Frame],
    limit: usize,
    mut fuel: u64,
) -> Result<(Fitted, Held), RasterError> {
    let asked = canvas(frames, u32::MAX).edge();
    let mut wanted = asked.min(PROBE_EDGE);
    let mut probing = true;
    let mut kept: Option<Fitted> = None;
    loop {
        // Until something fits, each try leaves fuel for another.
        let share = match (&kept, probing) {
            (Some(_), _) => fuel,
            (None, true) => fuel / 3,
            (None, false) => fuel / 2,
        };
        let most = largest(asked, |edge| {
            draw_fuel(frames, canvas(frames, edge)) <= share
        });
        let held = if most < wanted {
            Held::Fuel
        } else {
            Held::Weight
        };
        let edge = wanted.min(most);
        if let Some(kept) = kept.take_if(|kept| kept.size.edge() >= edge) {
            return Ok((kept, held));
        }
        let size = canvas(frames, edge);
        let cost = draw_fuel(frames, size);
        match write_gif(frames, size, limit)? {
            Written::Fits(bytes) => {
                wanted = likely_box(frames, edge, bytes.len(), limit);
                let fitted = Fitted { bytes, size };
                if !probing {
                    return Ok((fitted, held));
                }
                if wanted <= edge {
                    return Ok((fitted, Held::Weight));
                }
                kept = Some(fitted);
                fuel = fuel.saturating_sub(cost);
            }
            Written::Over { bytes, drawn } => {
                if edge <= asked.min(SMALLEST_EDGE) {
                    return Err(RasterError::CannotFit { limit, size, bytes });
                }
                wanted = likely_box(frames, edge, bytes, limit);
                fuel = fuel.saturating_sub(cost * drawn / frames.len().max(1) as u64);
            }
        }
        probing = false;
    }
}

/// The longest side up to `asked` that passes, or the smallest worth looking at.
fn largest(asked: u32, passes: impl Fn(u32) -> bool) -> u32 {
    let least = asked.min(SMALLEST_EDGE);
    let mut edges = (least..=asked).rev();
    edges.find(|edge| passes(*edge)).unwrap_or(least)
}

/// The box likely to fit, after one of `edge` gave `bytes`. The bytes follow the pixels of the
/// pictures; the white around a small one weighs next to nothing.
fn likely_box(frames: &[Frame], edge: u32, bytes: usize, limit: usize) -> u32 {
    let pixels = |edge| -> u64 { frames.iter().map(|frame| frame.size(edge).pixels()).sum() };
    let shrink = limit as f64 / bytes.max(1) as f64 * MARGIN * MARGIN;
    let room = (pixels(edge) as f64 * shrink) as u64;
    largest(canvas(frames, u32::MAX).edge(), |edge| pixels(edge) <= room)
}

fn draw_fuel(frames: &[Frame], size: Size) -> u64 {
    let learned = size.pixels().min(sample(frames.len()) as u64);
    frames.len() as u64 * (size.pixels() * DRAW_FUEL + learned * LEARN_FUEL)
}

enum Written {
    Fits(Vec<u8>),
    /// Stopped at the limit after `drawn` frames, with what the whole would have weighed.
    Over {
        bytes: usize,
        drawn: u64,
    },
}

/// The colours of all frames are learned from this many pixels, at most `FRAME_SAMPLE` each.
const FILM_SAMPLE: usize = 1_000_000;
const FRAME_SAMPLE: usize = 90_000;
const LEAST_SAMPLE: usize = 1_000;

/// How many pixels of each frame its colours are learned from.
fn sample(frames: usize) -> usize {
    (FILM_SAMPLE / frames.max(1)).clamp(LEAST_SAMPLE, FRAME_SAMPLE)
}

fn write_gif(frames: &[Frame], size: Size, limit: usize) -> Result<Written, RasterError> {
    let failed = |error: gif::EncodingError| RasterError::Encode(error.to_string());
    let side =
        |side: u32| u16::try_from(side).map_err(|error| RasterError::Encode(error.to_string()));
    let (width, height) = (side(size.width)?, side(size.height)?);
    let mut encoder = gif::Encoder::new(Vec::new(), width, height, &[]).map_err(failed)?;
    encoder.set_repeat(gif::Repeat::Infinite).map_err(failed)?;
    for (drawn, frame) in (1..).zip(frames) {
        let own = frame.size(size.edge());
        let picture = if own == frame.size(u32::MAX) {
            frame.picture.clone()
        } else {
            resized(frame.picture.clone(), own)?
        };
        let picture = picture.into_rgb8();
        let picture = if own == size {
            picture
        } else {
            let mut whole = RgbImage::from_pixel(size.width, size.height, Rgb([255; 3]));
            let left = (size.width - own.width) / 2;
            let top = (size.height - own.height) / 2;
            imageops::replace(&mut whole, &picture, left.into(), top.into());
            whole
        };
        let (indices, colours) = palettise(&picture, sample(frames.len()));
        let mut one = gif::Frame::from_palette_pixels(width, height, indices, colours, None);
        one.delay = frame.centis;
        encoder.write_frame(&one).map_err(failed)?;
        let bytes = encoder.get_ref().len();
        if bytes > limit {
            let bytes = scale(bytes, frames.len() as f64 / drawn as f64);
            return Ok(Written::Over { bytes, drawn });
        }
    }
    let bytes = encoder
        .into_inner()
        .map_err(|error| RasterError::Encode(error.to_string()))?;
    Ok(if bytes.len() > limit {
        Written::Over {
            bytes: bytes.len(),
            drawn: frames.len() as u64,
        }
    } else {
        Written::Fits(bytes)
    })
}

/// 256 colours for one frame. Learning them from every pixel, and searching them for every pixel,
/// would cost more than everything else together. So learn from a sample spread over the picture,
/// and remember each search.
fn palettise(picture: &RgbImage, sample: usize) -> (Vec<u8>, Vec<u8>) {
    let step = (picture.pixels().len() / sample).max(1) | 1;
    let learned = picture.pixels().step_by(step);
    // Few pixels teach nothing in one pass, so a tiny picture is gone over again.
    let enough = learned.len().max(LEAST_SAMPLE);
    let learned: Vec<u8> = learned
        .cycle()
        .take(enough)
        .flat_map(|Rgb([red, green, blue])| [*red, *green, *blue, 255])
        .collect();
    let colours = color_quant::NeuQuant::new(3, 256, &learned);
    let mut known: Vec<Option<u8>> = vec![None; 1 << 16];
    let indices = picture
        .pixels()
        .map(|Rgb([red, green, blue])| {
            let key =
                usize::from(red >> 3) << 11 | usize::from(green >> 2) << 5 | usize::from(blue >> 3);
            *known[key].get_or_insert_with(|| {
                // 256 colours, so an index is a byte.
                colours.index_of(&[*red, *green, *blue, 255]) as u8
            })
        })
        .collect();
    (indices, colours.color_map_rgb())
}
