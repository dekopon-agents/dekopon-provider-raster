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
