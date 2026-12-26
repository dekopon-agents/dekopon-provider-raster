//! A GIF as one still, which is how an agent sees what a GIF shows.
use crate::{
    RasterError, STILL_FRAMES,
    decode::{CLEAR, Film, Header, cut, see_through, without_idle_alpha},
    encode::{flattened, resized},
    options::{Colour, Crop, Size},
};
use image::{DynamicImage, RgbImage, RgbaImage, imageops};

/// A grid is at most this wide, and as high.
const SHEET_EDGE: u32 = 2000;
const GAP: u32 = 8;

pub(crate) struct Sheet {
    pub(crate) picture: DynamicImage,
    pub(crate) shown: u64,
    pub(crate) columns: u32,
    /// A frame, after the crop, and its place in the grid.
    pub(crate) frame: Size,
    pub(crate) tile: Size,
}

/// Up to nine frames, evenly picked from the first to the last, left to right and then down. It
/// stays see-through where they are, unless something goes `behind`.
pub(crate) fn sheet(
    source: &str,
    header: &Header,
    bytes: Vec<u8>,
    crop: Option<Crop>,
    behind: Option<Colour>,
) -> Result<Sheet, RasterError> {
    let played = header.played();
    let shown = played.min(STILL_FRAMES);
    let columns = match shown {
        1 => 1,
        2..=4 => 2,
        _ => 3,
    };
    let tile_edge = (SHEET_EDGE - GAP * (columns - 1)) / columns;
    let mut film = Film::open(source, bytes)?;
    let mut tiles = Vec::new();
    let mut whole_frame = Size::new(1, 1);
    for index in 0..played {
        if film.advance()?.is_none() {
            break;
        }
        let next = tiles.len() as u64;
        if index == next * (played - 1) / (shown - 1).max(1) {
            let frame = without_idle_alpha(film.canvas.clone().into());
            let frame = cut(source, header, frame, crop)?;
            whole_frame = Size::new(frame.width(), frame.height());
            let place = whole_frame.within(Size::new(tile_edge, tile_edge));
            let tile = resized(frame, place)?;
            tiles.push(match behind {
                Some(behind) if see_through(&tile) => flattened(tile, behind.pixel()).into(),
                _ => tile,
            });
        }
    }
    let (width, height) = tiles
        .first()
        .map_or((1, 1), |tile| (tile.width(), tile.height()));
    let rows = u32::try_from(shown).unwrap_or(1).div_ceil(columns);
    let whole = |count: u32, side: u32| count * side + (count - 1) * GAP;
    let (across, down) = (whole(columns, width), whole(rows, height));
    let mut picture = if tiles.iter().any(see_through) {
        DynamicImage::from(RgbaImage::from_pixel(across, down, CLEAR))
    } else {
        let behind = behind.unwrap_or(Colour::WHITE);
        RgbImage::from_pixel(across, down, behind.pixel()).into()
    };
    for (place, tile) in (0..).zip(&tiles) {
        let (column, row) = (place % columns, place / columns);
        let (left, top) = (column * (width + GAP), row * (height + GAP));
        imageops::replace(&mut picture, tile, left.into(), top.into());
    }
    Ok(Sheet {
        picture,
        shown,
        columns,
        frame: whole_frame,
        tile: Size::new(width, height),
    })
}
