//! Writes a picture or a GIF that keeps its limit, giving up quality first and then size.
use crate::{RasterError, decode::see_through, options::Size};
use fast_image_resize::{FilterType, MulDiv, ResizeAlg, ResizeOptions, Resizer};
use image::{
    DynamicImage, ExtendedColorType, ImageEncoder, Rgb, RgbImage,
    codecs::{
        jpeg::JpegEncoder,
        png::{CompressionType, FilterType as PngFilter, PngEncoder},
    },
    imageops,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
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
const SMALLEST_EDGE: u32 = 64;
/// Above this many pixels, a sample of the rows tells whether a full try is worth its cost.
const SAMPLED_PIXELS: u64 = 4_000_000;
const SAMPLED_BANDS: usize = 8;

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

fn scale(bytes: usize, by: f64) -> usize {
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
    loop {
        let sampled = sampled_weight(&picture, format, quality)?;
        let bytes = if let Some(bytes) = sampled.filter(|bytes| *bytes > scale(limit, 1.25)) {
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
            size = asked.scaled(smaller_edge(size, bytes, limit)?, asked.edge());
            picture = resized(picture, size)?;
        }
    }
}

/// The longer side likely to fit: always under the last one, and never under the smallest.
fn smaller_edge(size: Size, bytes: usize, limit: usize) -> Result<u32, RasterError> {
    let edge = size.edge();
    if edge <= SMALLEST_EDGE {
        return Err(RasterError::CannotFit { limit, size, bytes });
    }
    Ok(likely_edge(edge, bytes, limit).clamp(SMALLEST_EDGE, edge - 1))
}

/// A file's bytes follow its pixels, so its sides follow the square root. 0.93 leaves room for
/// a small picture taking more bytes for each pixel.
fn likely_edge(edge: u32, bytes: usize, limit: usize) -> u32 {
    (f64::from(edge) * (limit as f64 / bytes.max(1) as f64).sqrt() * 0.93) as u32
}

/// One picture of a GIF, no larger than the GIF will be.
pub(crate) struct Frame {
    pub(crate) picture: DynamicImage,
    pub(crate) centis: u16,
}

/// A GIF is tried at this size first, to learn what its frames cost.
const PROBE_EDGE: u32 = 640;

/// Makes the largest looping GIF of `frames` within `limit`, up to `canvas`.
pub(crate) fn moving(frames: &[Frame], canvas: Size, limit: usize) -> Result<Fitted, RasterError> {
    let mut size = canvas.within(Size::new(PROBE_EDGE, PROBE_EDGE));
    let mut probing = size != canvas;
    loop {
        let edge = match write_gif(frames, canvas, size, limit)? {
            Written::Fits(bytes) => {
                let edge = likely_edge(size.edge(), bytes.len(), limit).min(canvas.edge());
                if !probing || edge <= size.edge() {
                    return Ok(Fitted { bytes, size });
                }
                edge
            }
            Written::Over(bytes) => smaller_edge(size, bytes, limit)?,
        };
        probing = false;
        size = canvas.scaled(edge, canvas.edge());
    }
}

enum Written {
    Fits(Vec<u8>),
    /// Stopped at the limit, with what the whole would have weighed.
    Over(usize),
}

/// The colours of all frames are learned from this many pixels, at most `FRAME_SAMPLE` each.
const FILM_SAMPLE: usize = 1_000_000;
const FRAME_SAMPLE: usize = 90_000;

fn write_gif(
    frames: &[Frame],
    canvas: Size,
    size: Size,
    limit: usize,
) -> Result<Written, RasterError> {
    let failed = |error: gif::EncodingError| RasterError::Encode(error.to_string());
    let side =
        |side: u32| u16::try_from(side).map_err(|error| RasterError::Encode(error.to_string()));
    let (width, height) = (side(size.width)?, side(size.height)?);
    let sample = (FILM_SAMPLE / frames.len().max(1)).clamp(1_000, FRAME_SAMPLE);
    let mut encoder = gif::Encoder::new(Vec::new(), width, height, &[]).map_err(failed)?;
    encoder.set_repeat(gif::Repeat::Infinite).map_err(failed)?;
    for (index, frame) in frames.iter().enumerate() {
        let own = Size::new(frame.picture.width(), frame.picture.height())
            .scaled(size.edge(), canvas.edge())
            .within(size);
        let picture = if own.edge() == frame.picture.width().max(frame.picture.height()) {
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
        let (indices, colours) = palettise(&picture, sample);
        let mut one = gif::Frame::from_palette_pixels(width, height, indices, colours, None);
        one.delay = frame.centis;
        encoder.write_frame(&one).map_err(failed)?;
        let bytes = encoder.get_ref().len();
        if bytes > limit {
            let whole = frames.len() as f64 / (index + 1) as f64;
            return Ok(Written::Over(scale(bytes, whole)));
        }
    }
    let bytes = encoder
        .into_inner()
        .map_err(|error| RasterError::Encode(error.to_string()))?;
    Ok(if bytes.len() > limit {
        Written::Over(bytes.len())
    } else {
        Written::Fits(bytes)
    })
}

/// 256 colours for one frame. Learning them from every pixel, and searching them for every pixel,
/// would cost more than everything else together. So learn from a sample spread over the picture,
/// and remember each search.
fn palettise(picture: &RgbImage, sample: usize) -> (Vec<u8>, Vec<u8>) {
    let step = (picture.pixels().len() / sample).max(1) | 1;
    let learned: Vec<u8> = picture
        .pixels()
        .step_by(step)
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
