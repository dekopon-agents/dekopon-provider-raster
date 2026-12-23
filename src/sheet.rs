//! A GIF as one still, which is how an agent sees what a GIF shows.
use crate::{
    RasterError, STILL_FRAMES,
    decode::{Film, cut},
    encode::{flattened, resized},
    options::{Colour, Crop, Size},
};
use image::{DynamicImage, RgbImage, imageops};

/// A grid is at most this wide, and as high.
const SHEET_EDGE: u32 = 2000;
const GAP: u32 = 8;
/// Playing a GIF costs fuel for every pixel of every frame, so a longer one shows its beginning.
const MOST_PLAYED: u64 = 1_000_000_000;

pub(crate) struct Sheet {
    pub(crate) picture: DynamicImage,
    pub(crate) shown: u64,
    /// The frames it picks from: all of them, unless the GIF is very long.
    pub(crate) played: u64,
    pub(crate) columns: u32,
}

/// Up to nine frames, evenly picked from the first to the last, left to right and then down.
pub(crate) fn sheet(
    source: &str,
    bytes: Vec<u8>,
    (size, frames): (Size, u64),
    crop: Option<Crop>,
    behind: Colour,
) -> Result<Sheet, RasterError> {
    let played = frames.min(MOST_PLAYED / size.pixels().max(1)).max(1);
    let shown = played.min(STILL_FRAMES);
    let columns = match shown {
        1 => 1,
        2..=4 => 2,
        _ => 3,
    };
    let tile_edge = (SHEET_EDGE - GAP * (columns - 1)) / columns;
    let mut film = Film::open(source, bytes)?;
    let mut tiles = Vec::new();
    for index in 0..played {
        if film.advance()?.is_none() {
            break;
        }
        let next = tiles.len() as u64;
        if index == next * (played - 1) / (shown - 1).max(1) {
            let frame = cut(source, DynamicImage::ImageRgba8(film.canvas.clone()), crop)?;
            let own = Size::new(frame.width(), frame.height());
            let tile = resized(frame, own.within(Size::new(tile_edge, tile_edge)))?;
            tiles.push(flattened(tile, behind.pixel()));
        }
    }
    let (width, height) = tiles.first().map_or((1, 1), RgbImage::dimensions);
    let rows = u32::try_from(shown).unwrap_or(1).div_ceil(columns);
    let whole = |count: u32, side: u32| count * side + (count - 1) * GAP;
    let mut picture =
        RgbImage::from_pixel(whole(columns, width), whole(rows, height), behind.pixel());
    for (place, tile) in (0..).zip(&tiles) {
        let (column, row) = (place % columns, place / columns);
        let (left, top) = (column * (width + GAP), row * (height + GAP));
        imageops::replace(&mut picture, tile, left.into(), top.into());
    }
    Ok(Sheet {
        picture: picture.into(),
        shown,
        played,
        columns,
    })
}
