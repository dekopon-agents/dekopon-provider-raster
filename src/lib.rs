//! Shrinks, crops and converts pictures and makes GIFs, through broker-owned files. Host
//! isolation is mandatory: the pictures come from anyone.
mod assets;
mod decode;
mod encode;
mod error;
mod mp4;
mod options;
mod sheet;
mod svg;
mod video;

pub use error::{Motionless, RasterError, Reading};

use clap::{Args, Parser, Subcommand};
use decode::{
    Codec, Film, Header, Motion, Stored, see_through, see_through_film, shown_for,
    without_idle_alpha,
};
use dekopon_provider_sdk::provider::{Assets, Capability, Proposal, Provider, Stdout, Usage};
use dekopon_provider_sdk::{EffectKind, Reuse, RiskLevel};
use encode::{Fitted, Format, Frame, Held, flattened, resized};
use image::DynamicImage;
use options::{Colour, Crop, Grid, Size, Target, limit, round_weight, weight};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{io::Write, num::NonZeroU32};
use video::{Shot, Video, even};

/// The gateway's limit for documents, which pictures share.
const MAX_INPUT_BYTES: u64 = 100 * 1024 * 1024;
/// A phone's 48-megapixel photo. More would not fit in the memory a call gets.
const MAX_PIXELS: u64 = 48 * 1024 * 1024;
/// A phone's 200-megapixel photo, 16384x12288. At half its size it is as large as the others.
const MAX_JPEG_PIXELS: u64 = 4 * MAX_PIXELS;
/// Every frame of every file of one GIF, together.
const MAX_GIF_PIXELS: u64 = 100_000_000;
/// Each frame costs fuel however small it is, because it has colours of its own to learn.
const MAX_GIF_FRAMES: u64 = 1_000;
/// What a GIF or a video may use of the 100 billion fuel of a call.
const GIF_FUEL: u64 = 90_000_000_000;
/// Reading a pixel, measured on the component and rounded up. A photo is packed tighter.
const FILM_READ_FUEL: u64 = 150;
const PHOTO_READ_FUEL: u64 = 400;
/// The same for a frame of a video, with a change of its colours.
const SHOT_FUEL: u64 = 300;
/// The broker attaches nothing larger.
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
/// The broker passes at most five files to one call.
const MAX_FILES: usize = 5;
/// Of a GIF, and of a video: more than a phone's decoder takes would not play.
const LARGEST_GIF: Size = Size::new(2000, 2000);
/// The most frames of a GIF that a still of it shows.
const STILL_FRAMES: u64 = 9;
/// A cell of a grid with a shorter side shows nothing worth a frame.
const SMALLEST_CELL: u32 = 16;
/// The answer says it too: a repeated command is answered with the earlier line, without its stderr.
const WITHOUT_LINKS: &str = "without what the SVG links to outside itself";
const NO_QUALITY: &str = "--quality did nothing: it is for --format jpeg";
const DEFAULT_QUALITY: u8 = 88;
const DEFAULT_DELAY_MS: u32 = 700;

const EXAMPLES: &str = "\
Make a copy small enough to look at:
  raster convert chat-asset:3 --resize 1600x1600
Cut out a part too small to read:
  raster convert chat-asset:3 --crop 1500x900+8300+100
Make one small enough to send:
  raster convert chat-asset:3 --format jpeg --max-bytes 1MB
Draw a chart you wrote as an SVG:
  fs cat chart.svg | asset attach --type image/svg+xml
  raster convert chat-asset:3 --format png
Make a looping GIF:
  raster gif chat-asset:3 chat-asset:4 --delay 900
Make one of nine frames in one picture:
  raster gif chat-asset:3 --grid 3x3 --delay 120
Make a video of a GIF, if the chat takes none:
  raster convert chat-asset:3 --format mp4";

#[derive(Parser)]
#[command(
    name = "raster",
    version,
    before_help = EXAMPLES,
    about = "Shrink, crop and convert pictures, and join them into GIFs, exactly: every word and colour stays, and you set the order and timing. Draws only your SVG. Reads JPEG, PNG, WebP, GIF and SVG, up to 100 MiB, 50 megapixels (JPEG: 200). No HEIC: heic converts the photo. No video: ask for screenshots. Attaches the result, at most 8 MiB; asset send sends it. Free and quick. Don't open a GIF, a model can't: raster convert chat-asset:N gives a still of its frames.",
    arg_required_else_help = true
)]
pub struct RasterArgs {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Say its format, size, bytes, frames and if it is see-through
    #[command(before_help = "raster identify chat-asset:3")]
    Identify(IdentifyInput),
    /// Shrink, crop or convert it; draw an SVG; a still or MP4 of a GIF
    #[command(
        before_help = "raster convert chat-asset:3 --resize 1600x1600",
        after_help = "Crops first, then resizes. A JPEG of over 50 million pixels is read at half its size; --crop still counts all its pixels. The result always fits 8 MiB and --max-bytes: a JPEG's quality goes down to 70, then the size, and the answer says so. An SVG is drawn at its own size or at --width, which --resize can only shrink. Every label comes out in one built-in font, as wide as Arial, without bold, emoji or Chinese; what the SVG links to outside itself is left out, and stderr says so. Write each colour out, because var() comes out black, and labels as <text>, because <foreignObject> is left out. A GIF gives up to nine of its frames in one picture, left to right; --crop then cuts each frame. --format mp4 makes a silent video of a GIF instead, all its frames at their own speed, again and again for at least six seconds, for a chat that takes no GIF: raster convert chat-asset:<the GIF> --format mp4. It has even sides of at most 2000 pixels, and white where the GIF is see-through, unless --background says otherwise. To fit, its quality goes down first, then its size."
    )]
    Convert(ConvertInput),
    /// Make a GIF of one to five pictures or GIFs, in order
    #[command(
        before_help = "raster gif chat-asset:3 chat-asset:4 chat-asset:5 --delay 900 --max-bytes 5MB",
        after_help = "At most 2000 pixels on the longer side, and smaller when hundreds of frames are too much work; white where a picture doesn't fill it. A GIF adds its own frames at its own speed, so add a sixth picture with a second command: raster gif chat-asset:<the GIF> chat-asset:8. Give that GIF's size as --resize to make the new picture as large as the others. Together they may have 1000 frames and 100 million pixels. To give each picture its own time, start with one and add the next to that GIF: raster gif chat-asset:3 --delay 500, then raster gif chat-asset:<that GIF> chat-asset:4 --delay 3000. --grid 3x3 cuts one picture of nine frames into them, and 1% off each side of a cell, where a line may be. To see what a GIF shows: raster convert chat-asset:<the GIF>"
    )]
    Gif(GifInput),
}

#[derive(Args, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IdentifyInput {
    /// A picture of this chat, chat-asset:N
    #[arg(value_name = "chat-asset:N", value_parser = options::reference)]
    source: String,
}

#[derive(Args, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConvertInput {
    /// A picture of this chat, chat-asset:N
    #[arg(value_name = "chat-asset:N", value_parser = options::reference)]
    source: String,
    /// Keep only this part: its size, then its left and top edge
    #[arg(long, value_name = "WxH+X+Y")]
    #[serde(skip_serializing_if = "Option::is_none")]
    crop: Option<Crop>,
    /// Fit within this many pixels; keeps the shape and never enlarges
    #[arg(long, value_name = "WxH")]
    #[serde(skip_serializing_if = "Option::is_none")]
    resize: Option<Size>,
    /// Draw an SVG this many pixels wide [default: its own size]
    #[arg(long, value_name = "PIXELS", value_parser = options::width)]
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<NonZeroU32>,
    /// jpeg or png, or mp4 for a GIF [default: jpeg for a JPEG or a GIF's opaque frames, else png]
    #[arg(long, value_name = "jpeg|png|mp4", value_parser = options::target)]
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<Target>,
    /// How well a JPEG is kept, 1 to 100 [default: 88]
    #[arg(long, value_name = "Q", value_parser = clap::value_parser!(u8).range(1..=100))]
    #[schemars(range(min = 1, max = 100))]
    #[serde(skip_serializing_if = "Option::is_none")]
    quality: Option<u8>,
    /// What goes behind see-through parts: white, black or '#RRGGBB'
    #[arg(long, value_name = "COLOUR")]
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<Colour>,
    /// The most the file may take, like 1MB or 500kB
    #[arg(long, value_name = "SIZE", value_parser = options::byte_count)]
    #[serde(skip_serializing_if = "Option::is_none")]
    max_bytes: Option<u32>,
}

#[derive(Args, Debug, Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GifInput {
    /// One to five pictures or GIFs of this chat, in the order they show
    #[arg(value_name = "chat-asset:N", value_parser = options::reference, required = true)]
    #[schemars(length(min = 1, max = 5))]
    sources: Vec<String>,
    /// How long each picture shows, in milliseconds [default: 700]
    #[arg(long, value_name = "MS", value_parser = clap::value_parser!(u32).range(20..=600_000))]
    #[schemars(range(min = 20, max = 600_000))]
    #[serde(skip_serializing_if = "Option::is_none")]
    delay: Option<u32>,
    /// Cut each picture into equal cells, columns by rows, 2 to 25 together: each is a frame, left to right, then down. A GIF is not cut
    #[arg(long, value_name = "CxR")]
    #[serde(skip_serializing_if = "Option::is_none")]
    grid: Option<Grid>,
    /// Fit within this many pixels; keeps the shape and never enlarges
    #[arg(long, value_name = "WxH")]
    #[serde(skip_serializing_if = "Option::is_none")]
    resize: Option<Size>,
    /// The most the file may take, like 5MB
    #[arg(long, value_name = "SIZE", value_parser = options::byte_count)]
    #[serde(skip_serializing_if = "Option::is_none")]
    max_bytes: Option<u32>,
}

impl GifInput {
    /// The options that were given, as a command line has them after its files.
    fn options(&self) -> String {
        // Every field by name, so that a new option can't be forgotten here.
        let Self {
            sources: _,
            delay,
            grid,
            resize,
            max_bytes,
        } = self;
        [
            delay.map(|delay| format!(" --delay {delay}")),
            grid.map(|grid| format!(" --grid {grid}")),
            resize.map(|resize| format!(" --resize {resize}")),
            max_bytes.map(|bytes| format!(" --max-bytes {bytes}")),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

/// Provider entry point. Native decoding is for trusted test pictures only.
pub struct RasterProvider;

impl Provider for RasterProvider {
    const ID: &'static str = "raster";
    const COMMAND_WORDS: &'static [&'static str] = &["raster"];
    const DESCRIPTION: &'static str = "Shrinks, crops and converts pictures, and makes GIFs";
    type Args = RasterArgs;
    type Capabilities = (Identify, Convert, Gif);

    fn propose(args: Self::Args, stdin_piped: bool) -> Result<Proposal<Self>, Usage> {
        if stdin_piped {
            return Err(Usage::new(
                "raster reads nothing from a pipe; name the picture: raster convert chat-asset:3 --resize 1600x1600",
            ));
        }
        match args.command {
            Command::Identify(input) => Ok(Proposal::to::<Identify>(input)),
            Command::Convert(input) => Ok(Proposal::to::<Convert>(input)),
            Command::Gif(input) => match input.sources.split_at_checked(MAX_FILES) {
                Some((first, rest)) if !rest.is_empty() => Err(Usage::new(format!(
                    "raster gif takes five files at a time. First: raster gif {}{options}. Then add the rest to that GIF: raster gif chat-asset:<the GIF> {}{options}. If the first GIF was shrunk, its size is the --resize for the second, or it shows smaller than the new pictures",
                    first.join(" "),
                    rest.join(" "),
                    options = input.options()
                ))),
                _ => Ok(Proposal::to::<Gif>(input)),
            },
        }
    }
}

/// Reads a picture and attaches nothing.
pub struct Identify;

impl Capability for Identify {
    type Provider = RasterProvider;
    const NAME: &'static str = "identify";
    const DESCRIPTION: &'static str =
        "Say a picture's format, size, bytes and frames, and whether it is see-through";
    const EFFECT: EffectKind = EffectKind::ReadOnly;
    const RISK: RiskLevel = RiskLevel::Low;
    type Input = IdentifyInput;
    type Needs = Assets;
    type Error = RasterError;

    fn run(input: IdentifyInput, assets: Assets, out: &mut Stdout) -> Result<(), RasterError> {
        let bytes = assets::read(&assets, &input.source)?;
        let (line, skipped) = identify(&input.source, bytes)?;
        answer(out, &line)?;
        tell(&skipped);
        Ok(())
    }
}

/// One new picture, never a send.
pub struct Convert;

impl Capability for Convert {
    type Provider = RasterProvider;
    const NAME: &'static str = "convert";
    const DESCRIPTION: &'static str = "Attach a smaller, cropped or converted copy of a picture, a PNG of an SVG, or a still or an MP4 video of a GIF, at most 8 MiB";
    const EFFECT: EffectKind = EffectKind::LocalWrite;
    const RISK: RiskLevel = RiskLevel::Low;
    const REUSE: Reuse = Reuse::Derived;
    type Input = ConvertInput;
    type Needs = Assets;
    type Error = RasterError;

    fn run(input: ConvertInput, assets: Assets, out: &mut Stdout) -> Result<(), RasterError> {
        let bytes = assets::read(&assets, &input.source)?;
        convert(&input, bytes)?.hand_over(&assets, out)
    }
}

/// One new GIF, never a send.
pub struct Gif;

impl Capability for Gif {
    type Provider = RasterProvider;
    const NAME: &'static str = "gif";
    const DESCRIPTION: &'static str =
        "Attach a looping GIF of one to five pictures or GIFs, at most 8 MiB";
    const EFFECT: EffectKind = EffectKind::LocalWrite;
    const RISK: RiskLevel = RiskLevel::Low;
    const REUSE: Reuse = Reuse::Derived;
    type Input = GifInput;
    type Needs = Assets;
    type Error = RasterError;

    fn run(input: GifInput, assets: Assets, out: &mut Stdout) -> Result<(), RasterError> {
        gif(&input, |source| assets::read(&assets, source))?.hand_over(&assets, out)
    }
}

fn answer(out: &mut impl Write, line: &str) -> Result<(), RasterError> {
    writeln!(out, "{line}").map_err(RasterError::OutputClosed)
}

/// Says on stderr what a picture had to do without.
fn tell(skipped: &[String]) {
    for line in skipped {
        write_stderr(&format!("{line}\n"));
    }
}

/// The SDK writes there only for a command that fails, and `std` has no stderr in a component.
#[cfg(target_arch = "wasm32")]
fn write_stderr(text: &str) {
    dekopon_provider_sdk::export_bindings::dekopon::stdio::streams::write_stderr(text);
}

#[cfg(not(target_arch = "wasm32"))]
fn write_stderr(text: &str) {
    eprint!("{text}");
}

/// A new file, and the line that says what was done to make it.
#[derive(Debug)]
struct Made {
    bytes: Vec<u8>,
    content_type: &'static str,
    line: String,
    /// A line for each SVG that links to something outside it.
    skipped: Vec<String>,
}

impl Made {
    fn hand_over(self, assets: &Assets, out: &mut Stdout) -> Result<(), RasterError> {
        assets::attach(assets, self.content_type, &self.bytes)?;
        answer(out, &self.line)?;
        tell(&self.skipped);
        Ok(())
    }
}

fn drawing(header: &Header) -> Option<&svg::Drawing> {
    match &header.stored {
        Stored::Svg(drawing) => Some(drawing),
        Stored::Coded(_) | Stored::Gif => None,
    }
}

/// One note per omission in the answer, and the details of outside links for stderr.
fn svg_notes<'a>(
    line: &mut String,
    files: impl IntoIterator<Item = (&'a String, &'a Header)>,
) -> Vec<String> {
    let mut skipped = Vec::new();
    let mut missing_letters = false;
    let mut foreign_object = false;
    for (source, header) in files {
        if let Some(svg) = drawing(header) {
            skipped.extend(svg.skipped(source));
            missing_letters |= svg.missing_letters;
            foreign_object |= svg.foreign_object;
        }
    }
    if !skipped.is_empty() {
        *line += &format!(", {WITHOUT_LINKS}");
    }
    if missing_letters {
        *line += ", without some letters the built-in font lacks, such as emoji or Chinese";
    }
    if foreign_object {
        *line += ", without its <foreignObject> parts: write labels as <text>";
    }
    skipped
}

/// The answer, and what an SVG had to do without.
fn identify(source: &str, bytes: Vec<u8>) -> Result<(String, Vec<String>), RasterError> {
    let header = Header::read(source, &bytes, None)?;
    let format = match header.stored {
        Stored::Coded(Codec::Jpeg) => "JPEG",
        Stored::Coded(Codec::Png) => "PNG",
        Stored::Coded(Codec::WebP) => "WebP",
        Stored::Gif => "GIF",
        Stored::Svg(_) => "SVG",
    };
    let frames = match header.motion {
        Motion::Still => "1 frame".to_owned(),
        Motion::Gif { frames, centis } => format!("{frames} frames, {}", seconds(centis)),
        Motion::FirstOnly => "animated, and raster reads its first picture only".to_owned(),
    };
    let weight = weight(bytes.len());
    // A JPEG can't be see-through, and reading its pixels is most of the cost.
    let see_through = match (&header.stored, header.motion) {
        (Stored::Coded(Codec::Jpeg), _) => false,
        (_, Motion::Gif { .. }) => see_through_film(source, &header, bytes)?,
        _ => see_through(&decode::picture(source, &header, bytes)?),
    };
    let see_through = if see_through {
        "see-through".to_owned()
    } else if header.played() < header.frames() {
        format!("not see-through in its first {} frames", header.played())
    } else {
        "not see-through".to_owned()
    };
    let line = format!(
        "{format}, {}, {weight}, {frames}, {see_through}",
        header.size
    );
    let skipped = drawing(&header).and_then(|svg| svg.skipped(source));
    Ok((line, skipped.into_iter().collect()))
}

fn convert(input: &ConvertInput, bytes: Vec<u8>) -> Result<Made, RasterError> {
    let source = input.source.as_str();
    let header = Header::read(source, &bytes, input.width)?;
    let asked = match input.format {
        Some(Target::Mp4) => return film(input, &header, bytes),
        Some(Target::Jpeg) => Some(Format::Jpeg),
        Some(Target::Png) => Some(Format::Png),
        None => None,
    };
    let halved = header.reading == Reading::Halved;
    let mut notes = Vec::new();
    let (mut picture, usual) = if let Motion::Gif { .. } = header.motion {
        let sheet = sheet::sheet(source, &header, bytes, input.crop, input.background)?;
        notes.push(still_of(input, &sheet, &header));
        let usual = if see_through(&sheet.picture) {
            Format::Png
        } else {
            Format::Jpeg
        };
        (sheet.picture, usual)
    } else {
        if header.motion == Motion::FirstOnly {
            notes.push("the first picture of an animation".to_owned());
        }
        let usual = if matches!(header.stored, Stored::Coded(Codec::Jpeg)) {
            Format::Jpeg
        } else {
            Format::Png
        };
        let whole = decode::picture(source, &header, bytes)?;
        (decode::cut(source, &header, whole, input.crop)?, usual)
    };
    if input.crop.is_some() {
        let at = if halved { " at half its size" } else { "" };
        notes.push(format!("cut from {}{at}", header.size));
    }
    let format = asked.unwrap_or(usual);
    if see_through(&picture) {
        match input.background {
            Some(behind) => picture = flattened(picture, behind.pixel()).into(),
            None if format == Format::Jpeg => {
                return Err(RasterError::SeeThrough {
                    source: source.to_owned(),
                });
            }
            // People open a chart on a dark page too, and then its black labels are gone.
            None if matches!(header.stored, Stored::Svg(_)) => {
                notes.push("see-through: --background white puts white behind it".to_owned());
            }
            None => {}
        }
    }
    let read = Size::new(picture.width(), picture.height());
    let asked = input.resize.map_or(read, |bounds| read.within(bounds));
    if asked != read {
        picture = resized(picture, asked)?;
    }
    // A cut says already that it is at half its size.
    let before = if halved && input.crop.is_none() {
        header.size
    } else {
        read
    };
    let limit = limit(input.max_bytes);
    let wanted = input.quality.unwrap_or(DEFAULT_QUALITY);
    let (Fitted { bytes, size }, quality) = encode::still(picture, format, wanted, limit)?;
    let fit = round_weight(limit);
    if size != asked && quality != wanted {
        notes.push(format!(
            "shrunk from {before} and lowered to quality {quality} to fit {fit}"
        ));
    } else if size != asked {
        notes.push(format!("shrunk from {before} to fit {fit}"));
    } else {
        if asked != read {
            notes.push(format!("resized from {before}"));
        } else if asked != before {
            notes.push(format!(
                "shrunk from {before}: raster reads a JPEG this large at half its size"
            ));
        }
        if quality != wanted {
            notes.push(format!("lowered to quality {quality} to fit {fit}"));
        }
    }
    if format == Format::Png && input.quality.is_some() {
        notes.push(NO_QUALITY.to_owned());
    }
    let name = match format {
        Format::Jpeg => "JPEG",
        Format::Png => "PNG",
    };
    notes.insert(0, format!("{size}, {name}, {}", weight(bytes.len())));
    let mut line = notes.join(", ");
    let skipped = svg_notes(&mut line, [(&input.source, &header)]);
    Ok(Made {
        bytes,
        content_type: format.content_type(),
        line,
        skipped,
    })
}

/// A GIF as a silent video, its loop repeated because a chat plays a video once.
fn film(input: &ConvertInput, header: &Header, bytes: Vec<u8>) -> Result<Made, RasterError> {
    let source = input.source.as_str();
    let why = match (header.motion, &header.stored) {
        (Motion::Gif { .. }, _) => None,
        (Motion::FirstOnly, _) => Some(Motionless::FirstOnly),
        (Motion::Still, Stored::Gif) => Some(Motionless::GifOfOneFrame),
        (Motion::Still, _) => Some(Motionless::Picture),
    };
    if let Some(why) = why {
        return Err(RasterError::NoVideo {
            source: source.to_owned(),
            why,
        });
    }
    if !header.joins() {
        return Err(too_long(source, header));
    }
    let bounds = input
        .resize
        .map_or(LARGEST_GIF, |bounds| bounds.within_each(LARGEST_GIF));
    let behind = input.background.unwrap_or(Colour::WHITE);
    let mut before = header.size;
    let mut coloured = false;
    let mut shots = Vec::new();
    let mut film = Film::open(source, bytes)?;
    while let Some(stored) = film.advance()? {
        let frame = decode::cut(source, header, film.canvas.clone().into(), input.crop)?;
        before = Size::new(frame.width(), frame.height());
        let (frame, seen_through) = opaque_within(frame, bounds, behind)?;
        coloured |= seen_through;
        shots.push(Shot::new(&frame.into_rgb8(), shown_for(stored)));
    }
    drop(film);
    let fuel = GIF_FUEL.saturating_sub(header.pixels() * SHOT_FUEL);
    let limit = limit(input.max_bytes);
    let Video {
        bytes,
        size,
        plays,
        centis,
        mut coarser,
        held,
    } = video::video(&shots, limit, fuel)?;
    let count = format!("{} frames", shots.len());
    let mut notes = vec![size.to_string(), count.clone()];
    if plays > 1 {
        notes.push(format!("played {plays} times"));
    }
    notes.extend([seconds(centis), round_weight(bytes.len())]);
    if input.crop.is_some() {
        notes.push(format!("cut from {}", header.size));
    }
    let asked = before.within(bounds);
    let fit = round_weight(limit);
    if size != even(asked) {
        let lower = if coarser && held == Held::Weight {
            coarser = false;
            " and in lower quality"
        } else {
            ""
        };
        let why = held.why(limit, &count);
        notes.push(format!("shrunk from {before}{lower}{why}"));
    } else if asked != before && input.resize.is_some_and(|resize| resize == bounds) {
        notes.push(format!("resized from {before}"));
    } else if asked != before {
        notes.push(format!(
            "shrunk from {before}: a video is at most {} pixels on its longer side",
            LARGEST_GIF.edge()
        ));
    }
    if coarser {
        notes.push(format!("in lower quality to fit {fit}"));
    }
    if coloured && input.background.is_none() {
        notes.push("white where it was see-through".to_owned());
    }
    if input.quality.is_some() {
        notes.push(NO_QUALITY.to_owned());
    }
    Ok(Made {
        bytes,
        content_type: "video/mp4",
        line: notes.join(", "),
        skipped: Vec::new(),
    })
}

/// A frame no larger than `bounds`, with one colour behind it, and whether any of that shows.
fn opaque_within(
    picture: DynamicImage,
    bounds: Size,
    behind: Colour,
) -> Result<(DynamicImage, bool), RasterError> {
    let mut picture = without_idle_alpha(picture);
    let size = Size::new(picture.width(), picture.height());
    let small = size.within(bounds);
    if small != size {
        picture = resized(picture, small)?;
    }
    if !see_through(&picture) {
        return Ok((picture, false));
    }
    Ok((flattened(picture, behind.pixel()).into(), true))
}

fn too_long(source: &str, header: &Header) -> RasterError {
    RasterError::GifTooLong {
        source: source.to_owned(),
        frames: header.frames(),
        pixels: header.pixels(),
    }
}

/// An agent that wanted a smaller moving GIF learns here that this one doesn't move.
fn still_of(input: &ConvertInput, sheet: &sheet::Sheet, header: &Header) -> String {
    let (frames, played) = (header.frames(), header.played());
    let of = if played < frames {
        format!("the first {played} of its {frames} frames")
    } else {
        format!("its {frames} frames")
    };
    let mut note = format!(
        "a still of {} of {of}, {} across",
        sheet.shown, sheet.columns
    );
    if sheet.tile != sheet.frame {
        note += &format!(", each shrunk from {} to {}", sheet.frame, sheet.tile);
    }
    let mut keep = String::new();
    if let Some(bounds) = input.resize {
        keep += &format!(" --resize {bounds}");
    }
    if let Some(bytes) = input.max_bytes {
        keep += &format!(" --max-bytes {bytes}");
    }
    if !keep.is_empty() && header.joins() {
        note += &format!(" (to keep it moving: raster gif {}{keep})", input.source);
    }
    note
}

fn gif(
    input: &GifInput,
    read: impl Fn(&str) -> Result<Vec<u8>, RasterError>,
) -> Result<Made, RasterError> {
    let headers = headers(input, &read)?;
    let bounds = input
        .resize
        .map_or(LARGEST_GIF, |bounds| bounds.within_each(LARGEST_GIF));
    let delay = input.delay.unwrap_or(DEFAULT_DELAY_MS) / 10;
    let delay = u16::try_from(delay).unwrap_or(u16::MAX).max(2);
    let mut frames = Vec::new();
    let mut whitened = false;
    let mut used_delay = false;
    // Each picture is shrunk as it is read, so five phone photos fit in memory.
    let mut take = |picture: DynamicImage, own: Option<u16>| {
        let (picture, seen_through) = opaque_within(picture, bounds, Colour::WHITE)?;
        whitened |= seen_through;
        used_delay |= own.is_none();
        let centis = own.unwrap_or(delay);
        frames.push(Frame { picture, centis });
        Ok::<_, RasterError>(())
    };
    let mut fuel = GIF_FUEL;
    for (source, header) in input.sources.iter().zip(&headers) {
        let bytes = read(source)?;
        if matches!(header.stored, Stored::Gif) {
            fuel -= header.pixels() * FILM_READ_FUEL;
            let mut film = Film::open(source, bytes)?;
            while let Some(stored) = film.advance()? {
                // A still kept as a GIF often has no speed of its own.
                let own = stored > 0 || header.motion != Motion::Still;
                take(film.canvas.clone().into(), own.then(|| shown_for(stored)))?;
            }
        } else {
            fuel -= header.pixels() * PHOTO_READ_FUEL;
            let whole = decode::picture(source, header, bytes)?;
            match input.grid {
                None => take(whole, None)?,
                Some(grid) => {
                    for part in grid.parts(header.size) {
                        let part = whole.crop_imm(part.x, part.y, part.width, part.height);
                        take(part, None)?;
                    }
                }
            }
        }
    }
    let canvas = |sizes: &mut dyn Iterator<Item = Size>| sizes.fold(Size::new(1, 1), Size::and);
    let before = canvas(&mut headers.iter().map(|header| {
        let grid = header.grid(input.grid);
        grid.map_or(header.size, |grid| grid.trimmed(header.size))
    }));
    let asked = canvas(
        &mut frames
            .iter()
            .map(|frame| Size::new(frame.picture.width(), frame.picture.height())),
    );
    let limit = limit(input.max_bytes);
    let (Fitted { bytes, size }, held) = encode::moving(&frames, limit, fuel)?;
    let centis = frames.iter().map(|frame| u64::from(frame.centis)).sum();
    let count = match frames.len() {
        1 => "1 frame".to_owned(),
        count => format!("{count} frames"),
    };
    let mut line = format!(
        "{size}, {count}, {}, {}",
        seconds(centis),
        weight(bytes.len())
    );
    if let Some(grid) = input.grid {
        line += &cut_into(grid, &headers);
    }
    if size != asked {
        line += &format!(", shrunk from {before}{}", held.why(limit, &count));
    } else if asked != before && input.resize.is_some_and(|resize| resize == bounds) {
        line += &format!(", resized from {before}");
    } else if asked != before {
        line += &format!(
            ", shrunk from {before}: a GIF is at most {} pixels on its longer side",
            LARGEST_GIF.edge()
        );
    }
    if whitened {
        line += ", white where it was see-through";
    }
    for (source, header) in input.sources.iter().zip(&headers) {
        if header.motion == Motion::FirstOnly {
            line += &format!(", only the first picture of {source}, an animation");
        }
    }
    let skipped = svg_notes(&mut line, input.sources.iter().zip(&headers));
    if input.delay.is_some() && !used_delay {
        line += ", --delay did nothing: a GIF keeps its own speed";
    }
    Ok(Made {
        bytes,
        content_type: "image/gif",
        line,
        skipped,
    })
}

/// Says how large the cells of each picture were, once for pictures of one size.
fn cut_into(grid: Grid, headers: &[Header]) -> String {
    let mut sizes: Vec<Size> = Vec::new();
    for header in headers {
        if header.grid(Some(grid)).is_some() && !sizes.contains(&header.size) {
            sizes.push(header.size);
        }
    }
    if sizes.is_empty() {
        return ", --grid did nothing: it cuts pictures, not GIFs".to_owned();
    }
    let cells = |size: &Size| format!(", {} cells of {size}, 1% trimmed", grid.cell(*size));
    sizes.iter().map(cells).collect()
}

/// Looks at every file before the first is decoded, so that too much is refused at once.
fn headers(
    input: &GifInput,
    read: impl Fn(&str) -> Result<Vec<u8>, RasterError>,
) -> Result<Vec<Header>, RasterError> {
    let mut headers = Vec::new();
    for source in &input.sources {
        let header = Header::read(source, &read(source)?, None)?;
        if header.reading == Reading::Halved {
            return Err(RasterError::TooLargeForGif {
                source: source.clone(),
                size: header.size,
            });
        }
        headers.push(header);
    }
    let files = || input.sources.iter().zip(&headers);
    let longest = files().max_by_key(|(_, header)| header.frames());
    let largest = files().max_by_key(|(_, header)| header.pixels());
    let (Some((longest, _)), Some(largest)) = (longest, largest) else {
        return Err(RasterError::FileCount);
    };
    if let Some((source, header)) = files().find(|(_, header)| !header.joins()) {
        return Err(too_long(source, header));
    }
    for (source, header) in files() {
        if let Some(grid) = header.grid(input.grid) {
            let cell = grid.cell(header.size);
            if cell.width.min(cell.height) < SMALLEST_CELL {
                return Err(RasterError::GridTooFine {
                    source: source.clone(),
                    grid,
                    size: header.size,
                });
            }
        }
    }
    let shown = |header: &Header| header.grid(input.grid).map_or(header.frames(), Grid::cells);
    let frames = headers.iter().map(shown).sum();
    if frames > MAX_GIF_FRAMES {
        return Err(RasterError::TooManyFramesTogether {
            longest: longest.clone(),
            frames,
        });
    }
    let pixels = headers.iter().map(Header::pixels).sum();
    if pixels > MAX_GIF_PIXELS {
        // A large photo loses nothing: it is shrunk for the GIF anyway.
        let photos = files().filter(|(_, header)| {
            header.frames() == 1 && header.size.within(LARGEST_GIF) != header.size
        });
        let (largest, header) = photos
            .max_by_key(|(_, header)| header.pixels())
            .unwrap_or(largest);
        return Err(RasterError::TooManyPixelsTogether {
            largest: largest.clone(),
            moving: header.frames() > 1,
            bounds: room_for(header, pixels, headers.len()),
            pixels,
        });
    }
    Ok(headers)
}

/// The box that makes the largest file small enough to join the others: all the room they leave,
/// or its even share when they leave much less. Always smaller than the file is.
fn room_for(largest: &Header, together: u64, files: usize) -> Size {
    if largest.frames() == 1 {
        return LARGEST_GIF;
    }
    let others = together - largest.pixels();
    let room = MAX_GIF_PIXELS.saturating_sub(others);
    let share = MAX_GIF_PIXELS / files.max(1) as u64;
    let room = if room < share / 2 { share } else { room };
    let square = |edge| Size::new(edge, edge);
    (1..largest.size.edge())
        .rev()
        .map(square)
        .find(|bounds| largest.size.within(*bounds).pixels() * largest.frames() <= room)
        .unwrap_or(square(1))
}

fn seconds(centis: u64) -> String {
    format!("{:.1} s", centis as f64 / 100.0)
}

#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod guest {
    dekopon_provider_sdk::export!(super::RasterProvider);
}

#[cfg(test)]
mod tests;
