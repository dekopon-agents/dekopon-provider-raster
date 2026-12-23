//! What a command line can say, and how the answers print it back.
use crate::{MAX_OUTPUT_BYTES, encode::Format};
use image::Rgb;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

/// `WxH` in pixels: the size of a picture, or the box one has to fit within.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    #[schemars(range(min = 1))]
    pub(crate) width: u32,
    #[schemars(range(min = 1))]
    pub(crate) height: u32,
}

impl Size {
    pub(crate) const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub(crate) fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub(crate) fn edge(self) -> u32 {
        self.width.max(self.height)
    }

    /// The smallest canvas that holds both.
    pub(crate) fn and(self, other: Self) -> Self {
        Self::new(self.width.max(other.width), self.height.max(other.height))
    }

    /// The largest box within both.
    pub(crate) fn within_each(self, other: Self) -> Self {
        Self::new(self.width.min(other.width), self.height.min(other.height))
    }

    /// Fits within `bounds`, keeps the shape and never grows.
    pub(crate) fn within(self, bounds: Self) -> Self {
        if self.width <= bounds.width && self.height <= bounds.height {
            return self;
        }
        let wider = u64::from(self.width) * u64::from(bounds.height)
            >= u64::from(self.height) * u64::from(bounds.width);
        if wider {
            self.scaled(bounds.width, self.width)
        } else {
            self.scaled(bounds.height, self.height)
        }
    }

    /// Both sides times `to / from`, to the nearest pixel and never under one.
    pub(crate) fn scaled(self, to: u32, from: u32) -> Self {
        let (to, from) = (u64::from(to), u64::from(from.max(1)));
        let side = |side: u32| {
            let scaled = (u64::from(side) * to + from / 2) / from;
            u32::try_from(scaled.max(1)).unwrap_or(u32::MAX)
        };
        Self::new(side(self.width), side(self.height))
    }
}

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.width, self.height)
    }
}

impl FromStr for Size {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        sides(text).ok_or_else(|| "write a width and a height in pixels, like 1600x1600".to_owned())
    }
}

fn sides(text: &str) -> Option<Size> {
    let (width, height) = text.split_once('x')?;
    let size = Size::new(number(width)?, number(height)?);
    (size.pixels() > 0).then_some(size)
}

/// Digits alone: `parse` would also take a sign.
fn number(text: &str) -> Option<u32> {
    if text.starts_with('+') {
        return None;
    }
    text.parse().ok()
}

/// `WxH+X+Y`: a part of a picture, its corner counted from the top left.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Crop {
    #[schemars(range(min = 1))]
    pub(crate) width: u32,
    #[schemars(range(min = 1))]
    pub(crate) height: u32,
    pub(crate) x: u32,
    pub(crate) y: u32,
}

impl fmt::Display for Crop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}+{}+{}", self.width, self.height, self.x, self.y)
    }
}

impl FromStr for Crop {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let crop = || {
            let mut parts = text.splitn(3, '+');
            let size = sides(parts.next()?)?;
            Some(Self {
                width: size.width,
                height: size.height,
                x: number(parts.next()?)?,
                y: number(parts.next()?)?,
            })
        };
        crop().ok_or_else(|| {
            "write the size of the part, then its left and top edge, like 1500x900+8300+100"
                .to_owned()
        })
    }
}

/// Red, green and blue.
#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
pub struct Colour([u8; 3]);

impl Colour {
    pub(crate) const WHITE: Self = Self([255; 3]);

    pub(crate) const fn pixel(self) -> Rgb<u8> {
        Rgb(self.0)
    }
}

impl FromStr for Colour {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let hex = |text: &str| {
            if text.len() != 6 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            let [_, red, green, blue] = u32::from_str_radix(text, 16).ok()?.to_be_bytes();
            Some(Self([red, green, blue]))
        };
        match text {
            "white" => Ok(Self::WHITE),
            "black" => Ok(Self([0; 3])),
            // A shell reads an unquoted `#` as a comment, so the bare digits work too.
            _ => hex(text.strip_prefix('#').unwrap_or(text))
                .ok_or_else(|| "write white, black or '#RRGGBB'".to_owned()),
        }
    }
}

pub(crate) fn format(text: &str) -> Result<Format, String> {
    match text {
        "jpeg" | "jpg" => Ok(Format::Jpeg),
        "png" => Ok(Format::Png),
        "gif" => Err("convert makes jpeg or png; for a GIF: raster gif chat-asset:N".to_owned()),
        _ => Err("write jpeg or png".to_owned()),
    }
}

/// `5MB` is 5,000,000 bytes, as people mean it, and `5MiB` is 5,242,880.
pub(crate) fn byte_count(text: &str) -> Result<u32, String> {
    let digits = text.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
    let unit = match text[digits.len()..].to_ascii_lowercase().as_str() {
        "" | "b" => Some(1.0),
        "k" | "kb" => Some(1e3),
        "m" | "mb" => Some(1e6),
        "kib" => Some(1024.0),
        "mib" => Some(1024.0 * 1024.0),
        _ => None,
    };
    // A cast from a float stops at the largest u32, and nothing here is made above 8 MiB.
    match (digits.parse::<f64>(), unit) {
        (Ok(count), Some(unit)) if count * unit >= 1.0 => Ok((count * unit) as u32),
        _ => Err("write a size like 5MB or 500kB".to_owned()),
    }
}

/// `chat-asset:N`, spelled one way so that the same picture is always the same text.
pub(crate) fn reference(text: &str) -> Result<String, String> {
    text.strip_prefix("chat-asset:")
        .and_then(number)
        .filter(|number| *number > 0)
        .map(|number| format!("chat-asset:{number}"))
        .ok_or_else(|| "name a picture of this chat, like chat-asset:3".to_owned())
}

/// The limit a file has to keep: the one asked for, or the most raster writes.
pub(crate) fn limit(asked: Option<u32>) -> usize {
    asked.map_or(MAX_OUTPUT_BYTES, |bytes| {
        usize::try_from(bytes).map_or(MAX_OUTPUT_BYTES, |bytes| bytes.min(MAX_OUTPUT_BYTES))
    })
}

/// A file's length as people say it: 4.75 MB, 48.0 kB, 812 bytes.
pub(crate) fn weight(bytes: usize) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{:.1} kB", bytes as f64 / 1e3),
        _ => format!("{:.2} MB", bytes as f64 / 1e6),
    }
}

/// The same for a limit, which is a rounder number.
pub(crate) fn round_weight(bytes: usize) -> String {
    if bytes < 1_000_000 {
        return weight(bytes);
    }
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// 184 million, or 0.9 million when there are fewer than ten.
pub(crate) fn millions(pixels: u64) -> String {
    let millions = pixels as f64 / 1e6;
    if millions < 10.0 {
        format!("{millions:.1} million")
    } else {
        format!("{millions:.0} million")
    }
}
