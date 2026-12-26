//! Pictures drawn for the tests, so that none has to be committed.
#![allow(
    dead_code,
    reason = "the unit and the component tests share this, and each uses a part"
)]
use image::{
    ExtendedColorType, ImageEncoder, Rgb, RgbImage, Rgba, RgbaImage,
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
};

/// Shapes, shading and grain, so that it weighs what a photo weighs.
pub fn photo(width: u32, height: u32, seed: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        let mut grain = (x ^ y.rotate_left(16) ^ seed.rotate_left(8)).wrapping_mul(0x9E37_79B1);
        grain ^= grain >> 15;
        grain = grain.wrapping_mul(0x85EB_CA77);
        let grain = |channel: u32| (grain >> (channel * 8 + 3)) & 31;
        let shape = ((x / 7 + seed * 13) ^ (y / 11)) & 63;
        let shade = |span: u32, along: u32| along * 160 / span.max(1);
        let level = |channel: u32, base: u32| {
            u8::try_from((base + shape / 2 + grain(channel)).min(255)).unwrap_or(255)
        };
        Rgb([
            level(0, shade(width, x)),
            level(1, shade(height, y)),
            level(2, 40 + (seed * 50) % 200),
        ])
    })
}

pub fn jpeg(picture: &RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(picture)
        .expect("a JPEG");
    out
}

/// A JPEG as far as its pixels, of any size and kind: `frame` is the last byte of the marker that
/// says how it is coded.
pub fn jpeg_start((width, height): (u16, u16), frame: u8, colours: u8) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8, 0xFF, frame, 0, 8 + 3 * colours, 8];
    out.extend(height.to_be_bytes());
    out.extend(width.to_be_bytes());
    out.push(colours);
    out.extend((1..=colours).flat_map(|colour| [colour, 0x11, 0]));
    out.extend([0xFF, 0xDA, 0, 6 + 2 * colours, colours]);
    out.extend((1..=colours).flat_map(|colour| [colour, 0]));
    out.extend([0, 63, 0]);
    out
}

/// A photo as a phone stores it: turned, with a note of where it was taken.
pub fn turned_jpeg(picture: &RgbImage, turn: u8) -> Vec<u8> {
    let mut exif = b"MM\0*\0\0\0\x08\0\x02".to_vec();
    exif.extend(*b"\x01\x12\0\x03\0\0\0\x01\0");
    exif.extend([turn, 0, 0]);
    exif.extend(*b"\x88\x25\0\x04\0\0\0\x01\0\0\0\x26\0\0\0\0");
    exif.extend(*b"\0\0GPS-LATITUDE");
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 90);
    encoder.set_exif_metadata(exif).expect("room for metadata");
    encoder.encode_image(picture).expect("a JPEG");
    out
}

pub fn png(picture: &RgbImage) -> Vec<u8> {
    png_of(picture, picture.dimensions(), ExtendedColorType::Rgb8)
}

pub fn see_through_png(picture: &RgbaImage) -> Vec<u8> {
    png_of(picture, picture.dimensions(), ExtendedColorType::Rgba8)
}

fn png_of(pixels: &[u8], (width, height): (u32, u32), colour: ExtendedColorType) -> Vec<u8> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(pixels, width, height, colour)
        .expect("a PNG");
    out
}

/// Red on the left half, nothing on the right.
pub fn half_red(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, _| {
        Rgba(if x < width / 2 {
            [200, 30, 30, 255]
        } else {
            [0; 4]
        })
    })
}

/// The colour of a cell of `sheet`.
pub fn cell_colour(index: u32) -> Rgb<u8> {
    let step = u8::try_from(index * 20).expect("up to nine cells");
    Rgb([20 + step, 190 - step, 90])
}

/// Up to nine frames in one picture, as an image model draws them: each cell has its own colour and
/// is numbered by its black squares, with white lines `line` pixels wide between the cells.
pub fn sheet((width, height): (u32, u32), (columns, rows): (u32, u32), line: u32) -> RgbImage {
    let edges = |count: u32, side: u32| (1..count).map(move |edge| edge * side / count);
    let on_line = |at: u32, count: u32, side: u32| {
        edges(count, side).any(|edge| (edge - line / 2..edge - line / 2 + line).contains(&at))
    };
    RgbImage::from_fn(width, height, |x, y| {
        if on_line(x, columns, width) || on_line(y, rows, height) {
            return Rgb([255; 3]);
        }
        let column = edges(columns, width).filter(|edge| *edge <= x).count() as u32;
        let row = edges(rows, height).filter(|edge| *edge <= y).count() as u32;
        let index = row * columns + column;
        let (left, top) = (x - column * width / columns, y - row * height / rows);
        let numbered = left / 20 % 2 == 1 && left / 40 <= index && (40..60).contains(&top);
        if numbered {
            Rgb([0; 3])
        } else {
            cell_colour(index)
        }
    })
}

/// A GIF of flat colours, one frame each, with its delays in hundredths of a second.
pub fn gif(size: (u16, u16), frames: &[([u8; 3], u16)]) -> Vec<u8> {
    let mut encoder = gif::Encoder::new(Vec::new(), size.0, size.1, &[]).expect("a GIF");
    for (colour, delay) in frames {
        let pixels = vec![0; usize::from(size.0) * usize::from(size.1)];
        let mut frame =
            gif::Frame::from_palette_pixels(size.0, size.1, pixels, colour.to_vec(), None);
        frame.delay = *delay;
        encoder.write_frame(&frame).expect("a frame");
    }
    encoder.into_inner().expect("a GIF")
}

/// A GIF whose frames `draw` a red-green-blue 3-3-2 byte at each place and frame, all shown for
/// `centis`.
pub fn film(
    (width, height): (u16, u16),
    frames: u32,
    centis: u16,
    draw: impl Fn(u32, u32, u32) -> u8,
) -> Vec<u8> {
    let palette: Vec<u8> = (0..=255_u8)
        .flat_map(|index| {
            let level = |bits: u8, most: u8| (u16::from(bits) * 255 / u16::from(most)) as u8;
            [
                level(index >> 5, 7),
                level(index >> 2 & 7, 7),
                level(index & 3, 3),
            ]
        })
        .collect();
    let mut encoder = gif::Encoder::new(Vec::new(), width, height, &palette).expect("a GIF");
    for index in 0..frames {
        let pixels: Vec<u8> = (0..u32::from(height))
            .flat_map(|y| (0..u32::from(width)).map(move |x| (x, y)))
            .map(|(x, y)| draw(x, y, index))
            .collect();
        let mut frame = gif::Frame::from_indexed_pixels(width, height, pixels, None);
        frame.delay = centis;
        encoder.write_frame(&frame).expect("a frame");
    }
    encoder.into_inner().expect("a GIF")
}

/// A GIF of a red square that grows on nothing, each frame drawn afresh.
pub fn see_through_film((width, height): (u16, u16), frames: u16) -> Vec<u8> {
    let mut encoder =
        gif::Encoder::new(Vec::new(), width, height, &[0, 0, 0, 220, 20, 20]).expect("a GIF");
    for index in 0..frames {
        let edge = height / 2 + index;
        let within = |side: u16, at: u16| (side / 4..side / 4 + edge).contains(&at);
        let pixels: Vec<u8> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| u8::from(within(width, x) && within(height, y)))
            .collect();
        let mut frame = gif::Frame::from_indexed_pixels(width, height, pixels, Some(0));
        frame.dispose = gif::DisposalMethod::Background;
        frame.delay = 10;
        encoder.write_frame(&frame).expect("a frame");
    }
    encoder.into_inner().expect("a GIF")
}

/// Every pixel different in every frame, which is the most work there is.
pub fn noise(x: u32, y: u32, frame: u32) -> u8 {
    let mut grain = (x ^ y.rotate_left(16) ^ frame.rotate_left(8)).wrapping_mul(0x9E37_79B1);
    grain ^= grain >> 15;
    (grain.wrapping_mul(0x85EB_CA77) >> 21) as u8
}

/// A ball that crosses a still, grainy room.
pub fn ball(x: u32, y: u32, frame: u32) -> u8 {
    let (left, top) = (60 + frame * 9 % 400, 120 + frame * 5 % 200);
    if x.abs_diff(left).pow(2) + y.abs_diff(top).pow(2) < 50 * 50 {
        return 0xe4;
    }
    (((x / 40 + y / 60) % 8) << 2) as u8 | (noise(x, y, 0) & 1)
}

/// What `sign` says, a letter or digit to each cell.
const SIGN: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

/// A square sign of six rows of six letters. Drawn 240 pixels wide, each is 20 pixels high.
pub fn sign() -> String {
    let mut svg = "<svg xmlns='http://www.w3.org/2000/svg' width='240' height='240' font-size='28' text-anchor='middle'><rect width='240' height='240' fill='white'/>".to_owned();
    for (index, letter) in SIGN.chars().enumerate() {
        let (x, y) = (index % 6 * 40 + 20, index / 6 * 40 + 30);
        svg += &format!("<text x='{x}' y='{y}'>{letter}</text>");
    }
    svg + "</svg>"
}

/// Reads a sign: each cell is the letter it is least apart from, of those `drawn` at that size.
pub fn read_sign(sign: &RgbImage, drawn: &RgbImage) -> String {
    let edge = drawn.width() / 6;
    let cell = |of: &RgbImage, index: usize| {
        let (column, row) = (index as u32 % 6, index as u32 / 6);
        image::imageops::crop_imm(of, column * edge, row * edge, edge, edge).to_image()
    };
    let apart = |one: &RgbImage, other: &RgbImage| -> u64 {
        let levels = one.iter().zip(other.iter());
        levels.map(|(a, b)| u64::from(a.abs_diff(*b))).sum()
    };
    let letters: Vec<(char, RgbImage)> = SIGN
        .chars()
        .enumerate()
        .map(|(index, letter)| (letter, cell(drawn, index)))
        .collect();
    (0..SIGN.len())
        .filter_map(|index| {
            let shown = cell(sign, index);
            let nearest = letters.iter().min_by_key(|(_, drawn)| apart(&shown, drawn));
            nearest.map(|(letter, _)| *letter)
        })
        .collect()
}

pub fn assert_sign_is_read(sign: &RgbImage, drawn: &RgbImage) {
    assert_eq!(sign.dimensions(), drawn.dimensions());
    assert_eq!(read_sign(sign, drawn), SIGN);
}

/// The bars of `chart`: a name under each, and its value above.
pub const BARS: [(&str, u32); 10] = [
    ("North", 41),
    ("South", 87),
    ("East", 63),
    ("West", 12),
    ("Online", 95),
    ("Retail", 38),
    ("Export", 74),
    ("Köln", 56),
    ("R&amp;D", 29),
    ("Other", 100),
];

/// A bar chart as an agent writes one, 800x450. `font` is what its labels ask for.
pub fn chart(font: &str) -> String {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"800\" height=\"450\" viewBox=\"0 0 800 450\" font-family=\"{font}\" font-size=\"14\" text-anchor=\"middle\">\n<rect width=\"800\" height=\"450\" fill=\"white\"/>\n"
    );
    for (index, (name, value)) in (0..).zip(BARS) {
        let (middle, top) = (76 + index * 72, 410 - value * 3);
        svg += &format!(
            "<rect x=\"{}\" y=\"{top}\" width=\"48\" height=\"{}\" fill=\"#3366cc\"/>\n<text x=\"{middle}\" y=\"430\">{name}</text>\n<text x=\"{middle}\" y=\"{}\">{value}</text>\n",
            middle - 24,
            value * 3,
            top - 6
        );
    }
    svg + "</svg>\n"
}

/// Where `chart` draws the name and the value of a bar: a column of its own for each.
pub fn labels(chart: &RgbImage, index: u32) -> [RgbImage; 2] {
    let (left, top) = (40 + index * 72, 410 - BARS[index as usize].1 * 3);
    [(415, 20), (top - 22, 20)]
        .map(|(top, height)| image::imageops::crop_imm(chart, left, top, 72, height).to_image())
}

/// The columns of a label that have dark ink in them.
pub fn inked(label: &RgbImage) -> Vec<u32> {
    let dark = |x: &u32| (0..label.height()).any(|y| label.get_pixel(*x, y).0 < [100, 100, 100]);
    (0..label.width()).filter(dark).collect()
}

/// Fails unless each bar has its height, and a name and a value nothing else has or covers.
pub fn assert_every_label(chart: &RgbImage) {
    let mut names = Vec::new();
    for (index, (name, value)) in (0..).zip(BARS) {
        let bar = |y: u32| *chart.get_pixel(76 + index * 72, y) == Rgb([0x33, 0x66, 0xCC]);
        let height = (100..410).filter(|y| bar(*y)).count();
        assert_eq!(height, value as usize * 3, "the bar of {name}");
        let [under, above] = labels(chart, index);
        for (label, letters) in [
            (&under, name.replace("amp;", "")),
            (&above, value.to_string()),
        ] {
            let ink = inked(label);
            // Seven pixels a letter, in the middle of its column and clear of both sides.
            let letters = letters.chars().count();
            assert!(ink.len() >= letters * 2, "{name}: {ink:?}");
            assert!(ink[0] > 5 && ink[ink.len() - 1] < 67, "{name}: {ink:?}");
            let wide = ink[ink.len() - 1] - ink[0];
            assert!(
                (letters as u32 * 4..letters as u32 * 12).contains(&wide),
                "{name}: {wide}"
            );
        }
        names.extend([under, above]);
    }
    for (at, label) in names.iter().enumerate() {
        assert!(
            !names[..at].contains(label),
            "label {at} looks like another"
        );
    }
}
