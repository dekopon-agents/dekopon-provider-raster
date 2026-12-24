//! Turns the frames of a GIF into H.264 that keeps its limit, giving up quality first and then
//! size.
use crate::{
    RasterError,
    encode::{Held, MARGIN, SMALLEST_EDGE, resized, scale, smaller_edge},
    mp4::{self, Loop, Sample},
    options::Size,
};
use image::{DynamicImage, GrayImage, RgbImage, imageops};
use rusty_h264_common::YuvFrame;
use rusty_h264_encoder::{Encoder, EncoderConfig};

/// A GIF loops and a video in a chat plays once, so the loop is repeated for at least this long.
const LEAST_CENTIS: u64 = 600;
/// The quantiser: six steps more halve the bytes. Past the coarsest, blocks show, so the size goes
/// down instead.
const USUAL_QUANTISER: u8 = 26;
const COARSEST_QUANTISER: u8 = 36;
const HALVING_STEPS: f64 = 6.0;
/// What a pixel costs, measured on the component over drawings, photos, zooms and noise, and rounded
/// up: in the key frame; in a block that is as it was in the frame before; in one that is not; in
/// one that is a single new colour, which is searched for in vain; and when it is resized.
const KEY_FUEL: u64 = 3_400;
const SAME_FUEL: u64 = 160;
const CHANGED_FUEL: u64 = 550;
const FLAT_FUEL: u64 = 1_200;
const RESIZE_FUEL: u64 = 50;
/// What each byte adds that comes out, and the most that a pixel ever takes.
const BYTE_FUEL: u64 = 20_000;
const MOST_FUEL: u64 = 3_800;
/// H.264 codes a frame in blocks of this many pixels a side.
const BLOCK: usize = 16;

/// One frame of a video, in the colours H.264 stores: brightness for each pixel, and colour for
/// each two by two.
pub(crate) struct Shot {
    planes: YuvFrame,
    centis: u16,
}

impl Shot {
    pub(crate) fn new(picture: &RgbImage, centis: u16) -> Self {
        let size = even(Size::new(picture.width(), picture.height()));
        let widened;
        let picture = if picture.width().min(picture.height()) < 2 {
            // Two of the one row or column.
            let nearest = imageops::FilterType::Nearest;
            widened = imageops::resize(picture, size.width, size.height, nearest);
            &widened
        } else {
            picture
        };
        let (width, height) = (size.width as usize, size.height as usize);
        let row = |y: usize| &picture.as_raw()[y * picture.width() as usize * 3..][..width * 3];
        let mut planes = YuvFrame {
            width,
            height,
            y: Vec::with_capacity(width * height),
            u: Vec::with_capacity(width * height / 4),
            v: Vec::with_capacity(width * height / 4),
        };
        // BT.601, whose weights keep each of these within a byte.
        for y in 0..height {
            let pixels = row(y).as_chunks::<3>().0.iter();
            planes.y.extend(pixels.map(|pixel| {
                let [red, green, blue] = pixel.map(i32::from);
                (((66 * red + 129 * green + 25 * blue + 128) >> 8) + 16) as u8
            }));
        }
        for y in (0..height).step_by(2) {
            let pairs = |y| row(y).as_chunks::<6>().0.iter();
            let fours = pairs(y).zip(pairs(y + 1)).map(|(above, below)| {
                [0, 1, 2].map(|colour| {
                    let two =
                        |pair: &[u8; 6]| i32::from(pair[colour]) + i32::from(pair[colour + 3]);
                    two(above) + two(below)
                })
            });
            for [red, green, blue] in fours {
                let u = ((-38 * red - 74 * green + 112 * blue + 512) >> 10) + 128;
                let v = ((112 * red - 94 * green - 18 * blue + 512) >> 10) + 128;
                planes.u.push(u as u8);
                planes.v.push(v as u8);
            }
        }
        Self { planes, centis }
    }

    fn size(&self) -> Size {
        // Made from two `u32`, or from a smaller one.
        Size::new(self.planes.width as u32, self.planes.height as u32)
    }

    fn resized(&self, size: Size) -> Result<Self, RasterError> {
        let from = self.size();
        let half = |size: Size| Size::new(size.width / 2, size.height / 2);
        let plane = |bytes: &[u8], from: Size, to: Size| {
            let plane = GrayImage::from_raw(from.width, from.height, bytes.to_vec())
                .ok_or_else(|| RasterError::Encode("a frame is cut short".to_owned()))?;
            resized(DynamicImage::from(plane), to).map(DynamicImage::into_bytes)
        };
        let planes = YuvFrame {
            width: size.width as usize,
            height: size.height as usize,
            y: plane(&self.planes.y, from, size)?,
            u: plane(&self.planes.u, half(from), half(size))?,
            v: plane(&self.planes.v, half(from), half(size))?,
        };
        Ok(Self {
            planes,
            centis: self.centis,
        })
    }

    /// What it cost to code this frame in `bytes`, after the one `before`.
    fn fuel(&self, before: Option<&Self>, bytes: usize) -> u64 {
        let pixels = self.size().pixels();
        let Some(before) = before else {
            return pixels * KEY_FUEL;
        };
        let (new, old) = (&self.planes, &before.planes);
        let (wide, high) = (new.width, new.height);
        let mut blocks = 0;
        for top in (0..high).step_by(BLOCK) {
            for left in (0..wide).step_by(BLOCK) {
                let rows = |shrunk: usize| {
                    let (wide, high, side) = (wide / shrunk, high / shrunk, BLOCK / shrunk);
                    let (left, top) = (left / shrunk, top / shrunk);
                    let right = (left + side).min(wide);
                    (top..(top + side).min(high))
                        .map(move |row| row * wide + left..row * wide + right)
                };
                let same = rows(1).all(|row| new.y[row.clone()] == old.y[row])
                    && rows(2).all(|row| {
                        new.u[row.clone()] == old.u[row.clone()] && new.v[row.clone()] == old.v[row]
                    });
                let colour = new.y[top * wide + left];
                blocks += if same {
                    SAME_FUEL
                } else if rows(1).all(|row| new.y[row].iter().all(|light| *light == colour)) {
                    FLAT_FUEL
                } else {
                    CHANGED_FUEL
                };
            }
        }
        let blocks = blocks * (BLOCK * BLOCK) as u64;
        (blocks + bytes as u64 * BYTE_FUEL).min(pixels * MOST_FUEL)
    }
}

/// H.264 has even sides only, so an odd one loses its last row or column.
pub(crate) fn even(size: Size) -> Size {
    let side = |side: u32| (side & !1).max(2);
    Size::new(side(size.width), side(size.height))
}

/// A finished file, and what it took to keep it within the limit.
pub(crate) struct Video {
    pub(crate) bytes: Vec<u8>,
    pub(crate) size: Size,
    pub(crate) plays: usize,
    pub(crate) centis: u64,
    /// Whether it had to be coarser than usual.
    pub(crate) coarser: bool,
    pub(crate) held: Held,
}

/// Makes the best video of `shots` within `limit` and `fuel`, and says what held it.
pub(crate) fn video(shots: &[Shot], limit: usize, mut fuel: u64) -> Result<Video, RasterError> {
    let asked = shots.first().map_or(Size::new(2, 2), Shot::size);
    let once: u64 = shots.iter().map(|shot| u64::from(shot.centis)).sum();
    let plays = LEAST_CENTIS.div_ceil(once.max(1)).max(1);
    // At most `LEAST_CENTIS`.
    let plays = plays as usize;
    let resizing = asked.pixels() * shots.len() as u64 * RESIZE_FUEL;
    let mut size = asked;
    let mut smaller: Vec<Shot> = Vec::new();
    let mut quantiser = USUAL_QUANTISER;
    let mut held = Held::Weight;
    // The last quantiser that was over the limit at this size, and its bytes.
    let mut finer = None;
    let mut kept: Option<Video> = None;
    loop {
        if size != smaller.first().map_or(asked, Shot::size) {
            // From the whole frames each time, so that a small video is no softer for the sizes
            // tried before it.
            smaller.clear();
            for shot in shots {
                smaller.push(shot.resized(size)?);
            }
            fuel = fuel.saturating_sub(resizing);
        }
        let film = if smaller.is_empty() { shots } else { &smaller };
        // Past the last resort nothing is left to give up, so it is written whole whatever comes.
        let least = size.edge() <= SMALLEST_EDGE;
        let bounds = Bounds {
            bytes: (!least || quantiser < COARSEST_QUANTISER).then_some(limit),
            fuel: (!least).then(|| share(fuel)),
        };
        let over = match write(film, size, quantiser, plays, bounds)? {
            Written::Whole { bytes, fuel: spent } if bytes.len() <= limit => {
                fuel = fuel.saturating_sub(spent);
                let between = finer.take().map_or(quantiser, |(finer, over)| {
                    between((finer, over), (quantiser, bytes.len()), limit)
                });
                let video = Video {
                    bytes,
                    size,
                    plays,
                    centis: once * plays as u64,
                    coarser: quantiser != USUAL_QUANTISER,
                    held,
                };
                if between == quantiser || kept.is_some() {
                    return Ok(video);
                }
                quantiser = between;
                kept = Some(video);
                continue;
            }
            Written::Whole { bytes, fuel } => Over {
                bytes: bytes.len(),
                fuel,
                spent: fuel,
            },
            Written::Over(over) => over,
        };
        if let Some(kept) = kept {
            return Ok(kept);
        }
        fuel = fuel.saturating_sub(over.spent);
        let mut edge = size.edge();
        if !least && over.fuel > share(fuel) {
            // Fuel follows the pixels, as bytes do.
            let millions = |fuel: u64| (fuel / 1_000_000) as usize;
            let room = share(fuel.saturating_sub(resizing));
            edge = smaller_edge(size, millions(over.fuel), millions(room))?;
            held = Held::Fuel;
        }
        let pixels = (f64::from(edge) / f64::from(size.edge())).powi(2);
        let bytes = scale(over.bytes, pixels);
        if bytes > limit && quantiser == COARSEST_QUANTISER {
            edge = smaller_edge(size, over.bytes, limit)?;
            held = Held::Weight;
        } else if bytes > limit {
            finer = Some((quantiser, over.bytes));
            let times = bytes as f64 / (limit as f64 * MARGIN);
            // A cast from a float stops at the largest byte.
            let steps = (times.log2() * HALVING_STEPS).ceil().max(1.0) as u8;
            quantiser = quantiser.saturating_add(steps).min(COARSEST_QUANTISER);
        }
        if edge < size.edge() {
            size = even(asked.scaled(edge, asked.edge()));
            finer = None;
        }
    }
}

/// The quantiser likely to fill the limit, when one was over it and a coarser one well under: how
/// fast the bytes fall with each step differs from drawing to photo.
fn between((finer, over): (u8, usize), (coarser, under): (u8, usize), limit: usize) -> u8 {
    let halvings = |more: f64, less: usize| (more / less.max(1) as f64).log2();
    let steps = f64::from(coarser - finer) / halvings(over as f64, under);
    let back = steps * halvings(limit as f64 * MARGIN, under);
    // A cast from a float stops at zero.
    coarser.saturating_sub(back as u8).max(finer + 1)
}

/// What one try may use, so that another can follow it.
fn share(fuel: u64) -> u64 {
    fuel / 8 * 7
}

/// Where a try stops.
struct Bounds {
    bytes: Option<usize>,
    fuel: Option<u64>,
}

enum Written {
    Whole { bytes: Vec<u8>, fuel: u64 },
    Over(Over),
}

/// What the whole would likely have weighed and cost, and what was spent to learn that.
struct Over {
    bytes: usize,
    fuel: u64,
    spent: u64,
}

/// Encodes one loop and writes it `plays` times. It stops as soon as the frames so far say that the
/// whole will be over its bounds.
fn write(
    film: &[Shot],
    size: Size,
    quantiser: u8,
    plays: usize,
    bounds: Bounds,
) -> Result<Written, RasterError> {
    let mut config = EncoderConfig::baseline(size.width as usize, size.height as usize);
    config.qp = quantiser;
    // One key frame, however long the loop is. Two in a row would need numbers that differ, and
    // the encoder gives them all the same.
    config.gop_size = u32::MAX;
    // A dearer way to choose how a block is coded. It takes twice the fuel and saves no bytes.
    config.tune_satd_q = 0.0;
    let failed = |error: rusty_h264_encoder::EncodeError| RasterError::Encode(error.to_string());
    let mut encoder = Encoder::new(config).map_err(failed)?;
    let mut out = Loop::default();
    // Of the key frame, and of all the others.
    let (mut bytes, mut fuel) = ([0, 0], [0, 0]);
    let mut before = None;
    for (index, shot) in film.iter().enumerate() {
        let stream = encoder.try_encode(&shot.planes).map_err(failed)?;
        let mut sample = Vec::with_capacity(stream.len());
        for unit in units(&stream) {
            match unit[0] & 31 {
                7 => out.sequence = unit.to_vec(),
                8 => out.picture = unit.to_vec(),
                _ => {
                    let length = u32::try_from(unit.len())
                        .map_err(|error| RasterError::Encode(error.to_string()))?;
                    sample.extend(length.to_be_bytes());
                    sample.extend(unit);
                }
            }
        }
        let which = index.min(1);
        bytes[which] += sample.len();
        fuel[which] += shot.fuel(before.replace(shot), sample.len());
        out.samples.push(Sample {
            bytes: sample,
            centis: shot.centis,
        });
        if index == 0 {
            // A key frame says nothing about the others.
            continue;
        }
        let whole = |[key, others]: [f64; 2]| key + others / index as f64 * (film.len() - 1) as f64;
        // A cast from a float stops at the largest number, where a product would start again.
        let likely = (whole(bytes.map(|bytes| bytes as f64)) * plays as f64) as usize;
        let dear = whole(fuel.map(|fuel| fuel as f64)) as u64;
        let spent = fuel[0] + fuel[1];
        // The first frames can be unlike the rest, so an eighth of them has to agree, unless
        // waiting for that would cost too much.
        let tells = (index + 1) * 8 >= film.len();
        let heavy = bounds
            .bytes
            .is_some_and(|most| (bytes[0] + bytes[1]) * plays > most || tells && likely > most);
        let costly = bounds
            .fuel
            .is_some_and(|most| dear > most && (tells || spent > most / 2));
        if heavy || costly {
            return Ok(Written::Over(Over {
                bytes: likely,
                fuel: dear,
                spent,
            }));
        }
    }
    Ok(Written::Whole {
        bytes: mp4::file(size, &out, plays)?,
        fuel: fuel[0] + fuel[1],
    })
}

/// The units of a stream, which start codes keep apart.
fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts: Vec<usize> = stream
        .windows(3)
        .enumerate()
        .filter(|(_, code)| *code == [0, 0, 1])
        .map(|(at, _)| at + 3)
        .collect();
    // A unit never ends in a zero, so those before a start code belong to that.
    starts.push(stream.len() + 3);
    let ends: Vec<usize> = starts.iter().skip(1).map(|next| next - 3).collect();
    starts.into_iter().zip(ends).filter_map(|(start, end)| {
        let unit = &stream[start..end];
        let last = unit.iter().rposition(|byte| *byte != 0)?;
        Some(&unit[..=last])
    })
}
