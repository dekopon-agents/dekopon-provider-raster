#![allow(clippy::expect_used, clippy::panic)]

#[path = "../tests/pictures/mod.rs"]
mod pictures;
#[path = "../tests/videos/mod.rs"]
mod videos;

use super::*;
use dekopon_provider_sdk::{CommandRunOutcome, provider};
use image::{AnimationDecoder, Rgb, RgbImage, codecs::gif::GifDecoder};
use std::io::Cursor;

fn command(line: &str) -> CommandRunOutcome {
    let words: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    provider::command::<RasterProvider>(&words, false)
}

fn printed(line: &str) -> String {
    match command(line) {
        CommandRunOutcome::Rendered { stdout, stderr, .. } => stdout + &stderr,
        CommandRunOutcome::Failed { error } => error.message,
        other => panic!("{line} runs: {other:?}"),
    }
}

fn raster(line: &str, files: &[&[u8]]) -> Result<Made, String> {
    let CommandRunOutcome::Proposed {
        capability, input, ..
    } = command(line)
    else {
        panic!("{line}: {}", printed(line))
    };
    let file = |source: &str| {
        let number: usize = source["chat-asset:".len()..].parse().expect("a number");
        Ok(files[number - 1].to_vec())
    };
    let made = if capability.as_str() == "raster.gif" {
        gif(&serde_json::from_value(input).expect("the input"), file)
    } else {
        let input: ConvertInput = serde_json::from_value(input).expect("the input");
        file(&input.source).and_then(|bytes| convert(&input, bytes))
    };
    made.map_err(|error| error.to_string())
}

fn refusal(line: &str, files: &[&[u8]]) -> String {
    raster(line, files).expect_err("a refusal")
}

fn size_of(made: &Made) -> (u32, u32) {
    let picture = image::load_from_memory(&made.bytes).expect("a picture");
    (picture.width(), picture.height())
}

#[test]
fn help_opens_with_the_seven_examples_and_they_all_run() {
    let help = printed("--help");
    assert!(
        help.starts_with("Make a copy small enough to look at:\n"),
        "{help}"
    );
    assert_eq!(printed(""), help);
    let examples: Vec<&str> = help
        .lines()
        .take(15)
        .filter_map(|line| line.trim().strip_prefix("raster "))
        .collect();
    assert_eq!(examples.len(), 7);
    for example in examples {
        assert!(
            matches!(command(example), CommandRunOutcome::Proposed { .. }),
            "{example}"
        );
    }
    for verb in ["identify", "convert", "gif"] {
        let help = printed(&format!("{verb} --help"));
        let example = help
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("raster "));
        let example = example.expect("an example first");
        assert!(
            matches!(command(example), CommandRunOutcome::Proposed { .. }),
            "{example}"
        );
    }
}

// The page every agent has in front of it, on every turn.
#[test]
fn the_first_page_says_what_raster_is_for_and_stays_short() {
    let help = printed("--help");
    assert!(help.len() < 1_500, "{} bytes", help.len());
    let page = help.split_whitespace().collect::<Vec<_>>().join(" ");
    for fact in [
        "You set GIF order and timing.",
        "Raster attaches up to 8 MiB and sends nothing.",
        "up to 100 MiB, 50 megapixels (JPEG: 200).",
        "No HEIC: heic converts the photo. No video: ask for screenshots.",
        concat!(
            "Draw your own SVG chart: fs cat chart.svg | asset attach --type image/svg+xml ",
            "raster convert chat-asset:3 --format png ",
            "Check the result for omissions (\"without\") before sharing. Colours can change silently. ",
            "Queue the PNG for viewing with its returned number (here 8): asset send chat-asset:8 ",
            "Offer the SVG (chat-asset:3) for editing if wanted.",
        ),
        "Don't open a GIF, a model can't: raster convert chat-asset:N gives a still of its frames.",
        "raster gif chat-asset:3 --grid 3x3 --delay 120",
        "Make a video of a GIF, if the chat takes none: raster convert chat-asset:3 --format mp4",
    ] {
        assert!(page.contains(fact), "{fact}: {help}");
    }
    assert!(!page.contains("every word and colour stays"), "{help}");
}

#[test]
fn gif_help_shows_how_to_give_each_picture_its_own_time() {
    let help = printed("gif --help");
    let page = help.split_whitespace().collect::<Vec<_>>().join(" ");
    let says = "raster gif chat-asset:3 --delay 500, then raster gif chat-asset:<that GIF> chat-asset:4 --delay 3000";
    assert!(page.contains(says), "{help}");
    let photo = pictures::png(&pictures::photo(60, 40, 1));
    let first = raster("gif chat-asset:1 --delay 500", &[&photo]).expect("a GIF");
    let line = "gif chat-asset:1 chat-asset:2 --delay 3000";
    let made = raster(line, &[&first.bytes, &photo]).expect("a GIF");
    let delays: Vec<u16> = played(&made).iter().map(|(_, centis)| *centis).collect();
    assert_eq!(delays, [50, 300]);
}

#[test]
fn a_wrong_word_is_answered_with_the_right_one() {
    let photo = "convert chat-asset:3";
    for (line, says) in [
        ("convert photo.jpg", "like chat-asset:3"),
        ("convert chat-asset:0", "like chat-asset:3"),
        (
            &format!("{photo} --crop 1500x900+10"),
            "like 1500x900+8300+100",
        ),
        (
            &format!("{photo} --crop 0x900+10+10"),
            "like 1500x900+8300+100",
        ),
        (
            &format!("{photo} --crop 10x10+-5+10"),
            "like 1500x900+8300+100",
        ),
        (&format!("{photo} --resize 1600"), "like 1600x1600"),
        (&format!("{photo} --resize 50%"), "like 1600x1600"),
        (&format!("{photo} --resize 0x5"), "like 1600x1600"),
        (&format!("{photo} --width 0"), "like 1600"),
        (&format!("{photo} --width 50%"), "like 1600"),
        (&format!("{photo} --format gif"), "raster gif chat-asset:N"),
        (&format!("{photo} --format webp"), "write jpeg, png or mp4"),
        (&format!("{photo} --quality 0"), "1..=100"),
        (&format!("{photo} --background red"), "'#RRGGBB'"),
        (&format!("{photo} --background #12345é"), "'#RRGGBB'"),
        (&format!("{photo} --max-bytes 5XB"), "like 5MB"),
        (&format!("{photo} --max-bytes 0"), "like 5MB"),
        ("gif chat-asset:3 --delay 5", "20..=600000"),
        (
            "gif chat-asset:3 --grid 3",
            "2 to 25 cells together, like 3x3",
        ),
        (
            "gif chat-asset:3 --grid 0x9",
            "2 to 25 cells together, like 3x3",
        ),
        (
            "gif chat-asset:3 --grid 1x1",
            "2 to 25 cells together, like 3x3",
        ),
        (
            "gif chat-asset:3 --grid 2x13",
            "2 to 25 cells together, like 3x3",
        ),
        (
            "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5 chat-asset:6",
            "First: raster gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5. Then add the rest to that GIF: raster gif chat-asset:<the GIF> chat-asset:6",
        ),
    ] {
        let printed = printed(line);
        assert!(printed.contains(says), "{line}: {printed}");
    }
    let piped =
        provider::command::<RasterProvider>(&["identify".into(), "chat-asset:3".into()], true);
    assert!(matches!(piped, CommandRunOutcome::Failed { .. }));
}

#[test]
fn sizes_and_colours_are_read_as_people_write_them() {
    for (text, bytes) in [
        ("5MB", 5_000_000),
        ("5MiB", 5_242_880),
        ("1.5mb", 1_500_000),
        ("500kB", 500_000),
        ("2KiB", 2048),
        ("812", 812),
    ] {
        assert_eq!(options::byte_count(text), Ok(bytes), "{text}");
    }
    let orange = Ok(Rgb([255, 128, 0]));
    assert_eq!("#ff8000".parse().map(Colour::pixel), orange);
    assert_eq!("FF8000".parse().map(Colour::pixel), orange);
}

#[test]
fn a_box_keeps_the_shape_and_never_enlarges() {
    for (size, bounds, fitted) in [
        ((4032, 3024), (2000, 2000), (2000, 1500)),
        ((3024, 4032), (2000, 2000), (1500, 2000)),
        ((400, 300), (2000, 2000), (400, 300)),
        ((3200, 2000), (1465, 1465), (1465, 916)),
        ((14000, 3), (100, 100), (100, 1)),
        ((100, 100), (50, 20), (20, 20)),
    ] {
        let fit = Size::new(size.0, size.1).within(Size::new(bounds.0, bounds.1));
        assert_eq!((fit.width, fit.height), fitted, "{size:?} in {bounds:?}");
    }
}

#[test]
fn a_file_raster_cannot_read_says_what_to_do_instead() {
    let heic = b"\0\0\0\x18ftypmif1\0\0\0\0mif1heic....";
    assert_eq!(
        refusal("convert chat-asset:1", &[heic]),
        "chat-asset:1 is a HEIC photo, which raster can't read. first: heic --format auto chat-asset:1"
    );
    let avif = b"\0\0\0\x18ftypmif1\0\0\0\0mif1avif....";
    for bytes in [
        avif.as_slice(),
        b"\0\0\0\x18ftypisom",
        b"\0\0\0\0ftyp",
        b"<!DOCTYPE html><html><svg/></html>",
        b"<!-- none -->",
        b"<?xml version='1.0'><html/>",
        b"svg",
        b"",
    ] {
        let refused = refusal("convert chat-asset:1", &[bytes]);
        assert!(
            refused.contains("not a JPEG, PNG, WebP, GIF or SVG"),
            "{refused}"
        );
    }
    let png = pictures::png(&pictures::photo(300, 200, 1));
    let film = pictures::gif((30, 20), &[([1, 2, 3], 5), ([4, 5, 6], 5)]);
    for cut in [
        &png[..500],
        &png[..20],
        &film[..film.len() - 9],
        &film[..13],
    ] {
        let refused = refusal("convert chat-asset:1", &[cut]);
        assert!(refused.contains("chat-asset:1 is damaged"), "{refused}");
        assert_eq!(refusal("gif chat-asset:1", &[cut]), refused);
    }
}

#[test]
fn a_crop_is_cut_at_the_edge_and_refused_outside_with_the_size() {
    let png = pictures::png(&pictures::photo(300, 200, 1));
    let made = raster("convert chat-asset:1 --crop 100x100+250+150", &[&png]).expect("a part");
    assert_eq!(size_of(&made), (50, 50));
    for outside in ["10x10+300+0", "10x10+0+200"] {
        let refused = refusal(&format!("convert chat-asset:1 --crop {outside}"), &[&png]);
        assert_eq!(
            refused,
            format!(
                "--crop {outside} is outside chat-asset:1, which is 300x200. Its left edge goes up to 299 and its top edge up to 199."
            )
        );
    }
}

#[test]
fn crop_comes_before_resize() {
    let png = pictures::png(&pictures::photo(300, 200, 1));
    let line = "convert chat-asset:1 --resize 50x50 --crop 100x80+150+100";
    let made = raster(line, &[&png]).expect("a part");
    assert_eq!(size_of(&made), (50, 40));
    assert!(
        made.line.ends_with("cut from 300x200, resized from 100x80"),
        "{}",
        made.line
    );
}

fn large_photo() -> RgbImage {
    RgbImage::from_fn(9001, 7001, |x, y| {
        if (4000..5001).contains(&x) && (3000..4001).contains(&y) {
            Rgb([20, 200, 20])
        } else if x < 4500 {
            Rgb([200, 20, 20])
        } else {
            Rgb([20, 20, 200])
        }
    })
}

fn is_near(pixel: Rgb<u8>, colour: [u8; 3]) -> bool {
    let levels = pixel.0.iter().zip(colour);
    levels.into_iter().all(|(a, b)| a.abs_diff(b) < 12)
}

#[test]
fn a_jpeg_over_the_limit_is_read_at_half_its_size_and_says_so() {
    let photo = pictures::jpeg(&large_photo());
    for (options, size, says) in [
        (
            "--resize 1600x1600",
            (1600, 1245),
            ", resized from 9001x7001",
        ),
        (
            "",
            (4501, 3501),
            ", shrunk from 9001x7001: raster reads a JPEG this large at half its size",
        ),
        (
            "--resize 8000x8000",
            (4501, 3501),
            ", shrunk from 9001x7001: raster reads a JPEG this large at half its size",
        ),
        (
            "--crop 1000x1000+4000+3000",
            (500, 500),
            ", cut from 9001x7001 at half its size",
        ),
        (
            "--crop 999x1+4001+3001",
            (500, 1),
            ", cut from 9001x7001 at half its size",
        ),
        (
            "--crop 100x4294967295+9000+7000",
            (1, 1),
            ", cut from 9001x7001 at half its size",
        ),
        (
            "--crop 1000x1000+4000+3000 --resize 50x50",
            (50, 50),
            ", cut from 9001x7001 at half its size, resized from 500x500",
        ),
    ] {
        let line = format!("convert chat-asset:1 {options}");
        let made = raster(&line, &[&photo]).expect("a copy");
        assert_eq!(size_of(&made), size, "{line}");
        assert!(made.line.ends_with(says), "{line}: {}", made.line);
        let picture = image::load_from_memory(&made.bytes)
            .expect("it")
            .into_rgb8();
        let middle = *picture.get_pixel(size.0 / 2, size.1 / 2);
        let colour = if options.contains("+9000") {
            [20, 20, 200]
        } else {
            [20, 200, 20]
        };
        assert!(is_near(middle, colour), "{line}: {middle:?}");
    }
    let made = raster("convert chat-asset:1 --max-bytes 30kB", &[&photo]).expect("a light one");
    let says = ", shrunk from 9001x7001 and lowered to quality 70 to fit 30.0 kB";
    assert!(made.line.ends_with(says), "{}", made.line);
    assert_eq!(
        refusal("convert chat-asset:1 --crop 10x10+9001+0", &[&photo]),
        "--crop 10x10+9001+0 is outside chat-asset:1, which is 9001x7001. Its left edge goes up to 9000 and its top edge up to 7000."
    );
}

#[test]
fn a_turned_and_a_grey_jpeg_over_the_limit_come_out_like_smaller_ones() {
    let turned = pictures::turned_jpeg(&large_photo(), 6);
    let (line, _) = identify("chat-asset:1", turned.clone()).expect("a JPEG");
    assert!(line.starts_with("JPEG, 7001x9001, "), "{line}");
    let made = raster("convert chat-asset:1 --resize 900x900", &[&turned]).expect("a copy");
    assert_eq!(size_of(&made), (700, 900));
    assert!(
        made.line.ends_with(", resized from 7001x9001"),
        "{}",
        made.line
    );
    let picture = image::load_from_memory(&made.bytes)
        .expect("it")
        .into_rgb8();
    assert!(
        is_near(*picture.get_pixel(350, 10), [200, 20, 20]),
        "red on top"
    );
    assert!(
        is_near(*picture.get_pixel(350, 890), [20, 20, 200]),
        "blue below"
    );
    let line = "convert chat-asset:1 --crop 1000x100+0+0";
    let made = raster(line, &[&turned]).expect("a part");
    assert_eq!(size_of(&made), (500, 50));

    let grey = image::GrayImage::from_fn(9000, 6000, |x, _| image::Luma([(x / 40) as u8]));
    let mut file = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut file)
        .encode_image(&grey)
        .expect("a JPEG");
    let made = raster("convert chat-asset:1 --resize 900x900", &[&file]).expect("a copy");
    let picture = image::load_from_memory(&made.bytes)
        .expect("it")
        .into_rgb8();
    assert!(is_near(*picture.get_pixel(450, 300), [112; 3]));
}

#[test]
fn a_jpeg_raster_cannot_halve_is_refused_before_its_pixels_are_read() {
    let (large, largest) = ((12000, 9000), (16384, 12288));
    for (size, frame, colours, says) in [
        (
            large,
            0xC2,
            3,
            "108 million pixels, and raster reads up to 50 million of a progressive or CMYK JPEG. ",
        ),
        (
            large,
            0xC0,
            4,
            "108 million pixels, and raster reads up to 50 million of a progressive or CMYK JPEG. ",
        ),
        (
            (16384, 12289),
            0xC0,
            3,
            "201 million pixels, and raster reads up to 201 million. ",
        ),
        (
            (20000, 15000),
            0xC0,
            3,
            "300 million pixels, and raster reads up to 201 million. ",
        ),
    ] {
        let file = pictures::jpeg_start(size, frame, colours);
        let says = format!(
            "chat-asset:1 is {}x{}, {says}Ask for a smaller copy of it.",
            size.0, size.1
        );
        assert_eq!(refusal("convert chat-asset:1", &[&file]), says);
        assert_eq!(refusal("gif chat-asset:1", &[&file]), says);
        let refused = identify("chat-asset:1", file).expect_err("a refusal");
        assert_eq!(refused.to_string(), says);
    }
    let file = pictures::jpeg_start(largest, 0xC0, 3);
    let (line, _) = identify("chat-asset:1", file.clone()).expect("a JPEG");
    assert!(line.starts_with("JPEG, 16384x12288, "), "{line}");
    let refused = refusal("convert chat-asset:1", &[&file]);
    assert!(refused.starts_with("chat-asset:1 is damaged"), "{refused}");
}

#[test]
fn a_gif_takes_the_smaller_copy_of_a_large_jpeg() {
    let small = pictures::png(&pictures::photo(300, 200, 1));
    let files = vec![small, pictures::jpeg(&large_photo())];
    let (made, refusals) = heeding("gif chat-asset:1 chat-asset:2", files);
    assert!(made.line.contains(", 2 frames, "), "{}", made.line);
    assert_eq!(
        refusals,
        [
            "chat-asset:2 is 9001x7001, 63 million pixels, and raster gif takes pictures of up to 50 million. Shrink it first: raster convert chat-asset:2 --resize 2000x2000"
        ]
    );
}

#[test]
fn a_jpeg_gives_up_quality_first_and_then_size_and_says_so() {
    let png = pictures::png(&pictures::photo(1200, 900, 1));
    let whole = raster("convert chat-asset:1 --format jpeg", &[&png]).expect("a JPEG");
    let lowest = raster("convert chat-asset:1 --format jpeg --quality 70", &[&png]).expect("one");
    let between = usize::midpoint(whole.bytes.len(), lowest.bytes.len());
    let line = format!("convert chat-asset:1 --format jpeg --max-bytes {between}");
    let made = raster(&line, &[&png]).expect("a lighter one");
    assert_eq!(size_of(&made), (1200, 900));
    assert_eq!(made.bytes, lowest.bytes);
    assert!(
        made.line.contains("lowered to quality 70 to fit "),
        "{}",
        made.line
    );
    for (format, note) in [
        (
            "jpeg",
            ", shrunk from 1200x900 and lowered to quality 70 to fit 30.0 kB",
        ),
        ("png", ", shrunk from 1200x900 to fit 30.0 kB"),
    ] {
        let line = format!("convert chat-asset:1 --format {format} --max-bytes 30kB");
        let made = raster(&line, &[&png]).expect("a smaller one");
        assert!(made.bytes.len() <= 30_000 && size_of(&made).0 < 1200);
        assert!(made.line.ends_with(note), "{}", made.line);
    }
}

#[test]
fn a_limit_nothing_fits_ends_with_one_that_works() {
    let png = pictures::png(&pictures::photo(1200, 900, 1));
    let film = pictures::film((1200, 900), 3, 20, pictures::noise);
    for (command, file) in [
        ("convert chat-asset:1", &png),
        ("gif chat-asset:1", &png),
        ("convert chat-asset:1 --format mp4", &film),
    ] {
        let refused = refusal(&format!("{command} --max-bytes 100"), &[file]);
        assert!(
            refused.starts_with("a limit of 100 bytes is too small: at 64x48 "),
            "{refused}"
        );
        let (_, advice) = refused.split_once("Try ").expect("advice");
        assert!(
            raster(&format!("{command} {advice}"), &[file]).is_ok(),
            "{refused}"
        );
    }
}

#[test]
fn a_see_through_picture_stays_so_as_a_png_and_its_colour_does_not_bleed() {
    let png = pictures::see_through_png(&pictures::half_red(400, 200));
    let made = raster("convert chat-asset:1 --resize 100x100", &[&png]).expect("a PNG");
    let small = image::load_from_memory(&made.bytes)
        .expect("a picture")
        .into_rgba8();
    assert_eq!(small.get_pixel(90, 25).0[3], 0);
    for pixel in small.pixels().filter(|pixel| pixel.0[3] > 40) {
        assert!(pixel.0[0] > 185, "a dark edge: {pixel:?}");
    }
    let opaque = "convert chat-asset:1 --crop 100x100+0+0 --format jpeg";
    assert!(
        raster(opaque, &[&png]).is_ok(),
        "this part has nothing see-through"
    );
    let black = raster("convert chat-asset:1 --background black", &[&png]).expect("a PNG");
    let black = image::load_from_memory(&black.bytes).expect("a picture");
    assert!(!black.color().has_alpha());
    assert_eq!(black.into_rgb8().get_pixel(390, 100), &Rgb([0, 0, 0]));
}

fn patchwork() -> Vec<u8> {
    let mut encoder =
        ::gif::Encoder::new(Vec::new(), 40, 30, &[250, 250, 0, 0, 90, 200]).expect("a GIF");
    for (index, dispose) in [
        ::gif::DisposalMethod::Keep,
        ::gif::DisposalMethod::Previous,
        ::gif::DisposalMethod::Background,
        ::gif::DisposalMethod::Any,
        ::gif::DisposalMethod::Previous,
        ::gif::DisposalMethod::Keep,
    ]
    .into_iter()
    .enumerate()
    {
        let shift = u16::try_from(index).expect("few frames");
        let (width, height) = if index == 0 { (40, 30) } else { (20, 15) };
        let pixels = (0..width * height)
            .map(|at| u8::from(at % 3 == 0))
            .collect();
        let own = (index % 2 == 1).then(|| vec![shift as u8 * 40, 0, 0, 0, 200, 0]);
        let mut frame = ::gif::Frame {
            width,
            height,
            left: shift * 5,
            top: shift * 4,
            dispose,
            transparent: (index > 1).then_some(1),
            palette: own,
            buffer: pixels,
            ..Default::default()
        };
        frame.delay = 10 + shift;
        encoder.write_frame(&frame).expect("a frame");
    }
    encoder.into_inner().expect("a GIF")
}

#[test]
fn a_gif_plays_as_another_decoder_plays_it() {
    let bytes = patchwork();
    let decoder = GifDecoder::new(Cursor::new(&bytes)).expect("a GIF");
    let mut film = Film::open("chat-asset:1", bytes.clone()).expect("a film");
    let mut played = 0;
    for expected in decoder.into_frames() {
        let expected = expected.expect("a frame");
        let centis = film.advance().expect("a frame").expect("as many frames");
        assert_eq!(u32::from(centis) * 10, expected.delay().numer_denom_ms().0);
        assert!(film.canvas == *expected.buffer(), "frame {played}");
        played += 1;
    }
    assert_eq!(played, 6);
    assert!(film.advance().expect("the end").is_none());
}

#[test]
fn a_gif_becomes_a_grid_of_its_frames_in_order() {
    let shades: Vec<_> = (0..40).map(|shade| ([shade * 6, 0, 0], 10)).collect();
    let film = pictures::gif((1000, 500), &shades);
    let made = raster("convert chat-asset:1 --format png", &[&film]).expect("a still");
    assert_eq!(size_of(&made), (3 * 661 + 16, 3 * 331 + 16));
    assert!(
        made.line.ends_with(
            "a still of 9 of its 40 frames, 3 across, each shrunk from 1000x500 to 661x331"
        ),
        "{}",
        made.line
    );
    let grid = image::load_from_memory(&made.bytes)
        .expect("a picture")
        .into_rgb8();
    let seen: Vec<u8> = (0..9)
        .map(|place| {
            grid.get_pixel(place % 3 * 669 + 300, place / 3 * 339 + 150)
                .0[0]
        })
        .collect();
    assert!(seen.is_sorted_by(|a, b| a < b), "{seen:?}");
    assert_eq!((seen[0], seen[8]), (0, 39 * 6), "the first and the last");

    let line = "convert chat-asset:1 --resize 800x800 --crop 500x500+500+0";
    let made = raster(line, &[&film]).expect("a still");
    assert_eq!(size_of(&made), (800, 800));
    let says = "(to keep it moving: raster gif chat-asset:1 --resize 800x800), cut from 1000x500";
    assert!(made.line.contains(says), "{}", made.line);
}

#[test]
fn delay_is_reported_only_when_no_frame_used_it() {
    let moving = pictures::gif((50, 40), &[([9, 99, 9], 0), ([99, 9, 9], 40)]);
    let timed = pictures::gif((50, 40), &[([9, 99, 9], 10)]);
    let still = pictures::gif((50, 40), &[([9, 99, 9], 0)]);
    let photo = pictures::png(&pictures::photo(50, 40, 1));
    let line = "gif chat-asset:1 --delay 100";
    for film in [&moving, &timed] {
        let made = raster(line, &[film]).expect("a GIF");
        let says = ", --delay did nothing: a GIF keeps its own speed";
        assert!(made.line.ends_with(says), "{}", made.line);
    }
    for made in [
        raster("gif chat-asset:1", &[&moving]),
        raster(line, &[&still]),
        raster(
            "gif chat-asset:1 chat-asset:2 --delay 100",
            &[&photo, &moving],
        ),
    ] {
        let made = made.expect("a GIF");
        assert!(!made.line.contains("--delay"), "{}", made.line);
    }
}

#[test]
fn a_gif_of_one_frame_is_a_picture_like_any_other() {
    let film = pictures::gif((50, 40), &[([9, 99, 9], 0)]);
    let made = raster("convert chat-asset:1", &[&film]).expect("a picture");
    assert_eq!((made.content_type, size_of(&made)), ("image/png", (50, 40)));
    assert!(!made.line.contains("still"), "{}", made.line);
    let made = raster("gif chat-asset:1 --delay 500", &[&film]).expect("a GIF");
    assert!(
        made.line.starts_with("50x40, 1 frame, 0.5 s, "),
        "{}",
        made.line
    );
}

fn played(made: &Made) -> Vec<(RgbImage, u16)> {
    let mut film = Film::open("chat-asset:1", made.bytes.clone()).expect("a film");
    let mut frames = Vec::new();
    while let Some(centis) = film.advance().expect("a frame") {
        let frame = DynamicImage::from(film.canvas.clone());
        frames.push((frame.into_rgb8(), centis));
    }
    frames
}

fn are_the_cells(frames: &[(RgbImage, u16)]) {
    for (index, (frame, _)) in (0..).zip(frames) {
        let near = |pixel: &Rgb<u8>, colour: Rgb<u8>| {
            let apart = |(a, b): (&u8, &u8)| a.abs_diff(*b) < 9;
            pixel.0.iter().zip(&colour.0).all(apart)
        };
        let own = pictures::cell_colour(index);
        let black = |pixel: &Rgb<u8>| near(pixel, Rgb([0; 3]));
        let strange = frame
            .pixels()
            .find(|pixel| !near(pixel, own) && !black(pixel));
        assert_eq!(strange, None, "frame {index}, which is {own:?}");
        let row: Vec<bool> = (0..frame.width()).map(|x| black(&frame[(x, 45)])).collect();
        let squares = row.windows(2).filter(|pair| !pair[0] && pair[1]).count();
        assert_eq!(squares as u32, index + 1, "the number of frame {index}");
    }
}

#[test]
fn a_grid_cuts_one_picture_into_its_frames_in_order() {
    for (size, grid, line, starts, cells) in [
        (
            (1254, 1254),
            (3, 3),
            5,
            "410x410, 9 frames, 1.1 s, ",
            "418x418",
        ),
        (
            (1672, 941),
            (4, 2),
            3,
            "410x460, 8 frames, 1.0 s, ",
            "418x470",
        ),
        (
            (1100, 1000),
            (3, 3),
            0,
            "358x327, 9 frames, 1.1 s, ",
            "366x333",
        ),
        (
            (2399, 701),
            (5, 1),
            5,
            "469x687, 5 frames, 0.6 s, ",
            "479x701",
        ),
    ] {
        let png = pictures::png(&pictures::sheet(size, grid, line));
        let command = format!("gif chat-asset:1 --grid {}x{} --delay 120", grid.0, grid.1);
        let made = raster(&command, &[&png]).expect("a GIF");
        let says = format!(", {cells} cells of {}x{}, 1% trimmed", size.0, size.1);
        let line = &made.line;
        assert!(line.starts_with(starts) && line.ends_with(&says), "{line}");
        let frames = played(&made);
        assert_eq!(frames.len() as u32, grid.0 * grid.1);
        assert!(frames.iter().all(|(_, centis)| *centis == 12));
        are_the_cells(&frames);
    }
}

#[test]
fn a_grid_cuts_the_stills_and_a_gif_beside_them_adds_its_frames() {
    let film = pictures::gif((410, 410), &[([200, 9, 9], 30), ([9, 9, 200], 40)]);
    let sheet = pictures::png(&pictures::sheet((1254, 1254), (3, 3), 5));
    let line = "gif chat-asset:1 chat-asset:2 --grid 3x3 --delay 120";
    let made = raster(line, &[&film, &sheet]).expect("a GIF");
    let frames = played(&made);
    let delays: Vec<u16> = frames.iter().map(|(_, centis)| *centis).collect();
    assert_eq!(delays, [30, 40, 12, 12, 12, 12, 12, 12, 12, 12, 12]);
    are_the_cells(&frames[2..]);

    let title = pictures::gif((410, 410), &[([200, 9, 9], 300)]);
    let made = raster(line, &[&title, &sheet]).expect("a GIF");
    assert!(made.line.contains(", 10 frames, 4.1 s, "), "{}", made.line);
    let made = raster("gif chat-asset:1 --grid 3x3", &[&film]).expect("a GIF");
    let says = ", --grid did nothing: it cuts pictures, not GIFs";
    assert!(
        made.line.contains(", 2 frames, ") && made.line.ends_with(says),
        "{}",
        made.line
    );

    let other = pictures::png(&pictures::sheet((900, 600), (3, 3), 0));
    let line = "gif chat-asset:1 chat-asset:1 chat-asset:2 --grid 3x3 --max-bytes 50kB";
    let made = raster(line, &[&sheet, &other]).expect("a GIF");
    let says = "418x418 cells of 1254x1254, 1% trimmed, 300x200 cells of 900x600, 1% trimmed, shrunk from 410x410 to fit 50.0 kB";
    assert!(
        made.line.contains(", 27 frames, ") && made.line.ends_with(says),
        "{}",
        made.line
    );
}

fn two_commands(options: &str) -> (String, String) {
    let six = "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5 chat-asset:6";
    let refused = printed(&format!("{six} {options}"));
    let (first, second) = refused
        .split_once("First: raster ")
        .and_then(|(_, both)| both.split_once(". Then add the rest to that GIF: raster "))
        .expect("two commands");
    let (second, _) = second
        .split_once(". If the first GIF was shrunk, its size is the --resize for the second")
        .expect("what to do with a GIF that was shrunk");
    (first.to_owned(), second.to_owned())
}

#[test]
fn both_commands_for_six_files_repeat_the_options_that_were_given() {
    let six = "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5 chat-asset:6";
    assert_eq!(
        printed(&format!("{six} --delay 120 --grid 3x3")),
        "raster gif takes five files at a time. First: raster gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5 --delay 120 --grid 3x3. Then add the rest to that GIF: raster gif chat-asset:<the GIF> chat-asset:6 --delay 120 --grid 3x3. If the first GIF was shrunk, its size is the --resize for the second, or it shows smaller than the new pictures"
    );
    for (given, repeated) in [
        ("", ""),
        ("--delay 120 --grid 3x3", " --delay 120 --grid 3x3"),
        (
            "--max-bytes 2.5MB --resize 640x480",
            " --resize 640x480 --max-bytes 2500000",
        ),
    ] {
        let (first, second) = two_commands(given);
        assert_eq!(
            first,
            format!(
                "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5{repeated}"
            )
        );
        assert_eq!(
            second,
            format!("gif chat-asset:<the GIF> chat-asset:6{repeated}")
        );
    }
}

#[test]
fn the_two_commands_for_six_files_make_the_gif_the_one_asked_for() {
    let sheet = pictures::png(&pictures::sheet((1200, 240), (3, 3), 0));
    let mut files = vec![sheet; 6];
    let (first, second) = two_commands("--delay 120 --grid 3x3 --max-bytes 5MB");
    let slices: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let made = raster(&first, &slices).expect("the first GIF");
    files.push(made.bytes);
    let slices: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let made = raster(&second.replace("<the GIF>", "7"), &slices).expect("the whole GIF");
    assert_eq!(size_of(&made), (392, 78));
    let frames = played(&made);
    assert_eq!(frames.len(), 6 * 9);
    assert!(frames.iter().all(|(_, centis)| *centis == 12));
    frames.chunks(9).for_each(are_the_cells);
}

#[test]
fn the_size_of_a_first_gif_that_was_shrunk_makes_the_sixth_picture_as_large() {
    let photo = |seed| pictures::png(&pictures::photo(600, 600, seed));
    let mut files: Vec<Vec<u8>> = (1..=6).map(photo).collect();
    let (first, second) = two_commands("--max-bytes 300kB");
    let slices: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let made = raster(&first, &slices).expect("the first GIF");
    let (width, height) = size_of(&made);
    assert!(width < 600, "{}", made.line);
    files.push(made.bytes);
    let slices: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let second = second.replace("<the GIF>", "7");
    let margins = |line: &str| {
        let frames = played(&raster(line, &slices).expect("the whole GIF"));
        assert_eq!(frames.len(), 6);
        let white = |(frame, _): &&(RgbImage, u16)| is_near(frame[(0, 0)], [255; 3]);
        frames.iter().filter(white).count()
    };
    assert_eq!(margins(&second), 5);
    assert_eq!(margins(&format!("{second} --resize {width}x{height}")), 0);
}

#[test]
fn a_grid_too_fine_for_the_picture_is_refused_with_its_size() {
    let small = pictures::png(&RgbImage::new(79, 48));
    assert_eq!(
        refusal("gif chat-asset:1 --grid 5x3", &[&small]),
        "--grid 5x3 cuts chat-asset:1, which is 79x48, into cells of 15x16, and a cell is at least 16 pixels on each side. This picture has room for up to 4 columns and 3 rows."
    );
    let made = raster("gif chat-asset:1 --grid 4x3", &[&small]).expect("a GIF");
    assert_eq!(size_of(&made), (17, 14));
}

#[test]
fn the_cells_of_a_grid_count_as_frames_beside_a_long_gif() {
    let sheet = pictures::png(&pictures::sheet((90, 90), (3, 3), 0));
    let line = "gif chat-asset:1 chat-asset:2 --grid 3x3";
    let film = |frames| pictures::gif((20, 20), &vec![([1, 2, 3], 5); frames]);
    let refused = refusal(line, &[&film(992), &sheet]);
    assert!(
        refused.starts_with("together these have 1001 frames, "),
        "{refused}"
    );
    let made = raster(line, &[&film(991), &sheet]).expect("a GIF");
    assert!(made.line.contains(", 1000 frames, "), "{}", made.line);
}

#[test]
fn a_gif_is_at_most_2000_pixels_long_and_says_why_it_shrank() {
    let wide = pictures::png(&RgbImage::from_pixel(3000, 300, Rgb([10, 90, 10])));
    let high = pictures::png(&RgbImage::from_pixel(100, 400, Rgb([90, 10, 10])));
    let made = raster("gif chat-asset:1 chat-asset:2", &[&wide, &high]).expect("a GIF");
    assert_eq!(size_of(&made), (2000, 400));
    let says = "shrunk from 3000x400: a GIF is at most 2000 pixels on its longer side";
    assert!(made.line.ends_with(says), "{}", made.line);
    let made = raster("gif chat-asset:1 --resize 500x500", &[&wide]).expect("a GIF");
    assert!(
        made.line.ends_with(", resized from 3000x300"),
        "{}",
        made.line
    );
    let tiny = pictures::png(&RgbImage::from_pixel(1, 1, Rgb([250, 10, 10])));
    let made = raster("gif chat-asset:1", &[&tiny]).expect("a GIF");
    let made = image::load_from_memory(&made.bytes).expect("a picture");
    assert_eq!((made.width(), made.height()), (1, 1));
    let Rgb([red, green, blue]) = made.into_rgb8()[(0, 0)];
    assert!(red > 245 && green < 15 && blue < 15, "{red} {green} {blue}");
}

#[test]
fn too_many_pixels_for_one_gif_are_refused_with_the_one_to_shrink() {
    let large = pictures::png(&RgbImage::new(7000, 6000));
    let small = pictures::png(&RgbImage::new(10, 10));
    let line = "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4";
    assert_eq!(
        refusal(line, &[&small, &large, &large, &large]),
        "together these are 126 million pixels, and raster gif reads up to 100 million. Shrink each first: raster convert chat-asset:4 --resize 2000x2000"
    );
    let long = pictures::gif((1000, 1000), &[([1, 2, 3], 5); 101]);
    let refused = refusal("gif chat-asset:1", &[&long]);
    assert!(
        refused.ends_with("raster convert chat-asset:1 shows 9 of its frames"),
        "{refused}"
    );
}

fn heeding(line: &str, mut files: Vec<Vec<u8>>) -> (Made, Vec<String>) {
    let mut refusals = Vec::new();
    loop {
        let slices: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
        let refused = match raster(line, &slices) {
            Ok(made) => return (made, refusals),
            Err(refused) => refused,
        };
        assert!(!refusals.contains(&refused), "in circles: {refused}");
        let (_, advice) = refused.rsplit_once("raster ").expect("a command");
        let source = advice.split_whitespace().nth(1).expect("a file");
        let number: usize = source["chat-asset:".len()..].parse().expect("a number");
        let made = raster(advice, &slices).expect("advice that works");
        files[number - 1] = made.bytes;
        refusals.push(refused);
    }
}

#[test]
fn doing_what_a_refusal_says_makes_the_gif() {
    let film = |size, frames| pictures::gif(size, &vec![([1, 2, 3], 5); frames]);
    let two = "gif chat-asset:1 chat-asset:2 --resize 100x100";
    let (made, refusals) = heeding(two, vec![film((640, 360), 240); 2]);
    assert!(made.line.contains(", 480 frames, "), "{}", made.line);
    assert_eq!(
        refusals,
        [
            "together these are 111 million pixels, and raster gif reads up to 100 million. Shrink each first: raster gif chat-asset:2 --resize 575x575"
        ]
    );
    let photo = pictures::png(&RgbImage::new(7000, 6000));
    let (made, refusals) = heeding(two, vec![film((1000, 1000), 90), photo]);
    assert!(made.line.contains(", 91 frames, "), "{}", made.line);
    assert_eq!(refusals.len(), 1);
    assert!(
        refusals[0].ends_with("raster convert chat-asset:2 --resize 2000x2000"),
        "{refusals:?}"
    );
    let five = "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5";
    let (_, refusals) = heeding(
        &format!("{five} --resize 100x100"),
        vec![film((1000, 1000), 60); 5],
    );
    assert!(refusals.len() <= 5, "{refusals:?}");
    let (made, refusals) = heeding(two, vec![film((40, 30), 700), film((40, 30), 500)]);
    assert!(made.line.contains(", 501 frames, "), "{}", made.line);
    assert_eq!(
        refusals,
        [
            "together these have 1200 frames, and raster gif reads up to 1000. Join a still of 9 frames in place of chat-asset:1: raster convert chat-asset:1"
        ]
    );
}

#[test]
fn a_still_names_the_moving_gif_only_where_it_can_be_made() {
    let line = "convert chat-asset:1 --resize 480x480";
    for ((size, frames), says) in [
        (((640, 360), 430), true),
        (((640, 360), 450), false),
        (((20, 10), 1001), false),
    ] {
        let film = pictures::gif(size, &vec![([1, 2, 3], 5); frames]);
        let made = raster(line, &[&film]).expect("a still");
        let hint = "to keep it moving: raster gif chat-asset:1 --resize 480x480";
        assert_eq!(made.line.contains(hint), says, "{}", made.line);
        assert_eq!(
            raster("gif chat-asset:1 --resize 48x48", &[&film]).is_ok(),
            says
        );
    }
}

fn vanishing() -> Vec<u8> {
    let mut encoder = ::gif::Encoder::new(Vec::new(), 40, 30, &[200, 0, 0]).expect("a GIF");
    for (transparent, dispose) in [
        (None, ::gif::DisposalMethod::Background),
        (Some(0), ::gif::DisposalMethod::Keep),
    ] {
        let frame = ::gif::Frame {
            width: 40,
            height: 30,
            delay: 50,
            dispose,
            transparent,
            buffer: vec![0; 40 * 30].into(),
            ..Default::default()
        };
        encoder.write_frame(&frame).expect("a frame");
    }
    encoder.into_inner().expect("a GIF")
}

#[test]
fn a_see_through_gif_is_treated_as_any_see_through_picture() {
    let film = vanishing();
    let (told, _) = identify("chat-asset:1", film.clone()).expect("a GIF");
    assert!(told.ends_with(", 2 frames, 1.0 s, see-through"), "{told}");
    assert_eq!(
        refusal("convert chat-asset:1 --format jpeg", &[&film]),
        "chat-asset:1 has see-through parts and a JPEG has none. Say what goes behind it: --background white, or keep --format png"
    );
    let second = |made: &Made| {
        let still = image::load_from_memory(&made.bytes).expect("a picture");
        (still.color().has_alpha(), still.into_rgba8()[(68, 15)].0)
    };
    for line in ["convert chat-asset:1", "convert chat-asset:1 --format png"] {
        let made = raster(line, &[&film]).expect("a still");
        assert_eq!(made.content_type, "image/png");
        let (alpha, pixel) = second(&made);
        assert!(alpha && pixel[3] == 0, "{pixel:?}");
    }
    let line = "convert chat-asset:1 --format jpeg --background black";
    let made = raster(line, &[&film]).expect("a still");
    assert_eq!(made.content_type, "image/jpeg");
    assert!(second(&made).1[0] < 30, "black behind");
    let made = raster("gif chat-asset:1", &[&film]).expect("a GIF");
    assert!(
        made.line.ends_with(", white where it was see-through"),
        "{}",
        made.line
    );
}

#[test]
fn webp_is_read_and_an_animation_gives_its_first_picture_and_says_so() {
    let picture = pictures::photo(300, 200, 1);
    let mut webp = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
        .encode(&picture, 300, 200, image::ExtendedColorType::Rgb8)
        .expect("a WebP");
    let (told, _) = identify("chat-asset:1", webp.clone()).expect("a WebP");
    assert!(told.starts_with("WebP, 300x200, "), "{told}");
    let made = raster("convert chat-asset:1", &[&webp]).expect("a PNG");
    let read = image::load_from_memory(&made.bytes).expect("a picture");
    assert!(read.into_rgb8() == picture);

    let mut moving = pictures::png(&picture);
    let says = b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\0\xf3\x8d\x93\x70";
    moving.splice(33..33, says.iter().copied());
    let made = raster("convert chat-asset:1", &[&moving]).expect("a PNG");
    assert!(
        made.line.ends_with(", the first picture of an animation"),
        "{}",
        made.line
    );
    let made = raster("gif chat-asset:1 chat-asset:2", &[&webp, &moving]).expect("a GIF");
    assert!(
        made.line
            .ends_with(", only the first picture of chat-asset:2, an animation"),
        "{}",
        made.line
    );
}

#[test]
fn quality_on_a_png_is_not_ignored_in_silence() {
    let png = pictures::png(&pictures::photo(300, 200, 1));
    let made = raster("convert chat-asset:1 --quality 40", &[&png]).expect("a PNG");
    let says = ", --quality did nothing: it is for --format jpeg";
    assert!(made.line.ends_with(says), "{}", made.line);
}

#[test]
fn a_gif_of_one_frame_keeps_its_time_beside_another() {
    let photo = pictures::png(&pictures::photo(60, 40, 1));
    let first = raster("gif chat-asset:1 --delay 900", &[&photo]).expect("a GIF");
    let made = raster(
        "gif chat-asset:1 chat-asset:2 --delay 400",
        &[&first.bytes, &photo],
    )
    .expect("a GIF");
    assert!(made.line.contains(", 2 frames, 1.3 s, "), "{}", made.line);
}

#[test]
fn a_small_picture_stays_as_large_as_it_is_in_a_gif_that_shrinks() {
    let photo = pictures::png(&pictures::photo(1600, 1200, 1));
    let red = pictures::png(&RgbImage::from_pixel(300, 300, Rgb([200, 10, 10])));
    let line = "gif chat-asset:1 chat-asset:2 --max-bytes 500kB";
    let made = raster(line, &[&photo, &red]).expect("a GIF");
    let (width, height) = size_of(&made);
    assert!(width < 1000 && height > 300, "{}", made.line);
    let mut film = Film::open("chat-asset:1", made.bytes).expect("a film");
    film.advance().expect("the photo");
    film.advance().expect("the red one");
    let row = height / 2;
    let red = (0..width).filter(|x| film.canvas[(*x, row)].0[1] < 100);
    assert_eq!(red.count(), 300);
}

#[test]
fn fewer_pixels_fit_with_16_bits_a_colour() {
    let mut png = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png);
    let deep = image::ExtendedColorType::Rgb16;
    image::ImageEncoder::write_image(encoder, &vec![0; 6000 * 6000 * 6], 6000, 6000, deep)
        .expect("a PNG");
    assert_eq!(
        refusal("convert chat-asset:1", &[&png]),
        "chat-asset:1 is 6000x6000, 36 million pixels, and raster reads up to 34 million with 16 bits a colour. Ask for a smaller copy of it."
    );
}

#[test]
fn identify_tells_frames_and_see_through_parts() {
    let film = pictures::gif((50, 40), &[([9, 99, 9], 50), ([9, 9, 99], 0)]);
    let (film, _) = identify("chat-asset:1", film).expect("a GIF");
    assert!(film.starts_with("GIF, 50x40, "), "{film}");
    assert!(
        film.ends_with(" bytes, 2 frames, 0.6 s, not see-through"),
        "{film}"
    );
    let png = pictures::see_through_png(&pictures::half_red(40, 20));
    let (png, _) = identify("chat-asset:1", png).expect("a PNG");
    assert!(png.ends_with(", 1 frame, see-through"), "{png}");
}

#[test]
fn a_closed_pipe_is_an_error_with_its_cause() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let error = answer(&mut Closed, "line").expect_err("closed");
    assert!(error.to_string().contains("broken pipe"), "{error}");
}

const TO_VIDEO: &str = "convert chat-asset:1 --format mp4";

fn even_frames(film: &[u8], behind: Colour) -> Vec<RgbImage> {
    let decoder = GifDecoder::new(Cursor::new(film)).expect("a GIF");
    let frames = decoder.into_frames().map(|frame| {
        let frame = flattened(frame.expect("a frame").into_buffer().into(), behind.pixel());
        let (width, height) = (frame.width() & !1, frame.height() & !1);
        image::imageops::crop_imm(&frame, 0, 0, width, height).to_image()
    });
    frames.collect()
}

#[test]
fn a_video_keeps_the_order_and_the_delays_of_the_gif() {
    let shades: Vec<_> = (0..9_u8)
        .map(|index| ([index * 28, 250 - index * 28, 90], 3 + u16::from(index) * 4))
        .collect();
    let film = pictures::gif((64, 48), &[&shades[..], &[([0; 3], 0)]].concat());
    let made = raster(TO_VIDEO, &[&film]).expect("a video");
    assert_eq!(made.content_type, "video/mp4");
    assert!(
        made.line
            .starts_with("64x48, 10 frames, played 4 times, 7.2 s, "),
        "{}",
        made.line
    );
    let video = videos::read(&made.bytes);
    assert_eq!(video.boxes, ["ftyp", "moov", "mdat"]);
    assert_eq!(video.millis, 7_240);
    // One key frame a loop: two in a row would need numbers the encoder doesn't give them.
    assert_eq!(video.kinds, "IPPPPPPPPP".repeat(4));
    let shown = video.one_of(4);
    let delays: Vec<u32> = shown.iter().map(|(_, delay)| *delay).collect();
    assert_eq!(delays, [30, 70, 110, 150, 190, 230, 270, 310, 350, 100]);
    for ((frame, _), drawn) in shown.iter().zip(even_frames(&film, Colour::WHITE)) {
        assert!(videos::apart(frame, &drawn) < 4.0);
    }
    let film = pictures::gif((64, 48), &[([9, 99, 9], 300), ([99, 9, 9], 300)]);
    let made = raster(TO_VIDEO, &[&film]).expect("a video");
    assert!(
        made.line.starts_with("64x48, 2 frames, 6.0 s, "),
        "{}",
        made.line
    );
}

// Colour is stored for each two by two, so a pattern finer than that is compared in grey.
fn grey(frame: &RgbImage) -> RgbImage {
    let grey = DynamicImage::from(frame.clone()).into_luma8();
    DynamicImage::from(grey).into_rgb8()
}

#[test]
fn an_odd_a_thin_and_a_see_through_gif_become_videos() {
    let odd = pictures::film((61, 47), 3, 20, pictures::ball);
    let black: Colour = "black".parse().expect("a colour");
    let white = ", white where it was see-through";
    for (film, more, behind, size, note) in [
        (odd, "", Colour::WHITE, (60, 46), None),
        (
            pictures::see_through_film((61, 47), 3),
            "",
            Colour::WHITE,
            (60, 46),
            Some(white),
        ),
        (
            pictures::see_through_film((61, 47), 3),
            " --background black",
            black,
            (60, 46),
            None,
        ),
        (vanishing(), "", Colour::WHITE, (40, 30), Some(white)),
        (patchwork(), "", Colour::WHITE, (40, 30), Some(white)),
    ] {
        let made = raster(&format!("{TO_VIDEO}{more}"), &[&film]).expect("a video");
        assert_eq!(
            made.line.contains("see-through"),
            note.is_some(),
            "{}",
            made.line
        );
        assert!(
            note.is_none_or(|note| made.line.ends_with(note)),
            "{}",
            made.line
        );
        let video = videos::read(&made.bytes);
        assert_eq!(video.size, size);
        let drawn = even_frames(&film, behind);
        for ((frame, _), drawn) in video.frames.iter().zip(&drawn) {
            let apart = videos::apart(&grey(frame), &grey(drawn));
            assert!(apart < 9.0, "{apart}: {}", made.line);
        }
    }
    let thin = pictures::gif((1, 1), &[([250, 10, 10], 50), ([10, 10, 250], 50)]);
    let video = videos::read(&raster(TO_VIDEO, &[&thin]).expect("a video").bytes);
    assert_eq!(video.size, (2, 2));
    assert!(video.frames[0].0[(1, 1)].0[0] > 200 && video.frames[1].0[(1, 1)].0[2] > 200);
}

#[test]
fn a_video_is_cut_and_resized_like_a_picture() {
    let film = pictures::film((600, 400), 4, 50, pictures::ball);
    let line =
        "convert chat-asset:1 --resize 150x150 --crop 300x200+20+80 --format mp4 --quality 9";
    let made = raster(line, &[&film]).expect("a video");
    let says =
        ", cut from 600x400, resized from 300x200, --quality did nothing: it is for --format jpeg";
    assert!(
        made.line
            .starts_with("150x100, 4 frames, played 3 times, 6.0 s, ")
            && made.line.ends_with(says),
        "{}",
        made.line
    );
    let video = videos::read(&made.bytes);
    for ((frame, _), drawn) in video.frames.iter().zip(even_frames(&film, Colour::WHITE)) {
        let part = image::imageops::crop_imm(&drawn, 20, 80, 300, 200).to_image();
        let part = resized(part.into(), Size::new(150, 100)).expect("a part");
        let apart = videos::apart(&grey(frame), &grey(&part.into_rgb8()));
        assert!(apart < 5.0, "{apart}");
    }
    let outside = refusal(
        "convert chat-asset:1 --format mp4 --crop 9x9+600+0",
        &[&film],
    );
    assert!(outside.contains("is outside chat-asset:1"), "{outside}");

    let wide = pictures::gif((3001, 300), &[([9, 99, 9], 50), ([99, 9, 9], 50)]);
    let made = raster(TO_VIDEO, &[&wide]).expect("a video");
    let says = "shrunk from 3001x300: a video is at most 2000 pixels on its longer side";
    assert!(
        made.line.starts_with("2000x200, ") && made.line.ends_with(says),
        "{}",
        made.line
    );
}

#[test]
fn a_video_gives_up_quality_first_and_then_size_and_says_so() {
    let film = pictures::film((600, 400), 6, 20, pictures::noise);
    let whole = raster(TO_VIDEO, &[&film]).expect("a video").bytes.len();
    let roomy = whole + whole / 9;
    for (limit, smaller, says) in [
        (roomy, false, ""),
        (whole * 4 / 5, false, ", in lower quality to fit "),
        (
            whole / 20,
            true,
            ", shrunk from 600x400 and in lower quality to fit ",
        ),
    ] {
        let line = format!("{TO_VIDEO} --max-bytes {limit}");
        let made = raster(&line, &[&film]).expect("a video");
        assert!(made.bytes.len() <= limit, "{}", made.line);
        assert!(made.line.contains(says), "{}", made.line);
        assert_eq!(
            made.line.contains(" to fit "),
            limit != roomy,
            "{}",
            made.line
        );
        let video = videos::read(&made.bytes);
        assert_eq!(video.size.0 < 600, smaller, "{}", made.line);
    }
    let heavy = pictures::film((1200, 1200), 5, 5, pictures::noise);
    let made = raster(TO_VIDEO, &[&heavy]).expect("a video");
    assert!(made.bytes.len() <= MAX_OUTPUT_BYTES);
    assert!(
        made.line.contains(", played 24 times, ") && made.line.ends_with(" to fit 8.4 MB"),
        "{}",
        made.line
    );
}

#[test]
fn what_does_not_move_is_refused_with_the_command_that_makes_it_move() {
    let sheet = pictures::png(&pictures::sheet((300, 300), (3, 3), 0));
    let refused = refusal(TO_VIDEO, &[&sheet]);
    assert_eq!(
        refused,
        "chat-asset:1 doesn't move, so there is no video to make. Make a GIF of two or more pictures first: raster gif chat-asset:1 chat-asset:<another>, or of one picture that holds nine frames: raster gif chat-asset:1 --grid 3x3. Then: raster convert chat-asset:<that GIF> --format mp4"
    );
    let one = pictures::gif((98, 98), &[([9, 99, 9], 50)]);
    let refused = refusal(TO_VIDEO, &[&one]);
    assert_eq!(
        refused,
        "chat-asset:1 is a GIF of one frame, so there is no video to make. Add another picture to it first: raster gif chat-asset:1 chat-asset:<another>. Then: raster convert chat-asset:<that GIF> --format mp4"
    );
    for (line, files) in [
        ("gif chat-asset:1 chat-asset:2", [&sheet, &one]),
        ("gif chat-asset:1 --grid 3x3", [&sheet, &one]),
        ("gif chat-asset:1 chat-asset:2", [&one, &sheet]),
    ] {
        let film = raster(line, &files.map(Vec::as_slice)).expect("a GIF");
        assert!(raster(TO_VIDEO, &[&film.bytes]).is_ok(), "{line}");
    }

    let mut moving = sheet;
    let says = b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\0\xf3\x8d\x93\x70";
    moving.splice(33..33, says.iter().copied());
    assert_eq!(
        refusal(TO_VIDEO, &[&moving]),
        "chat-asset:1 is an animation, and raster reads only its first picture, so there is no video to make. Ask for it as a GIF."
    );
    let long = pictures::gif((1000, 1000), &[([1, 2, 3], 5); 101]);
    assert_eq!(
        refusal(TO_VIDEO, &[&long]),
        "chat-asset:1 has 101 frames, 101 million pixels; raster makes a GIF or a video of up to 1000 frames and 100 million pixels. raster convert chat-asset:1 shows 9 of its frames"
    );
}

fn svg(inside: &str) -> String {
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='200' height='100'>\n{inside}\n</svg>"
    )
}

fn drawn(line: &str, svg: &str) -> (RgbImage, Made) {
    let made = raster(line, &[svg.as_bytes()]).expect("a picture");
    let picture = image::load_from_memory(&made.bytes).expect("a picture");
    (picture.into_rgb8(), made)
}

#[test]
fn a_chart_becomes_a_png_with_every_label_in_whatever_font_it_names() {
    let line = "convert chat-asset:1 --format png";
    let (chart, made) = drawn(line, &pictures::chart("sans-serif"));
    assert_eq!(
        (made.content_type, chart.dimensions()),
        ("image/png", (800, 450))
    );
    assert_eq!(
        made.line,
        format!("800x450, PNG, {}", weight(made.bytes.len()))
    );
    assert!(made.skipped.is_empty(), "{:?}", made.skipped);
    pictures::assert_every_label(&chart);
    for font in ["Arial", "Comic Sans MS, cursive", "serif", "monospace", ""] {
        let (same, _) = drawn("convert chat-asset:1", &pictures::chart(font));
        assert!(same == chart, "{font}");
    }
}

#[test]
fn an_svg_is_drawn_at_the_width_asked_for_and_not_enlarged() {
    let chart = pictures::chart("Arial");
    let (small, _) = drawn("convert chat-asset:1", &chart);
    let (large, made) = drawn("convert chat-asset:1 --width 1600", &chart);
    assert_eq!(large.dimensions(), (1600, 900));
    assert!(made.line.starts_with("1600x900, PNG, "), "{}", made.line);
    let edge: Vec<_> = (102..107).map(|x| *large.get_pixel(x, 800)).collect();
    let (white, bar) = (Rgb([255; 3]), Rgb([0x33, 0x66, 0xCC]));
    assert_eq!(edge, [white, white, bar, bar, bar]);
    let (back, _) = drawn("convert chat-asset:1 --width 1600 --resize 800x800", &chart);
    assert!(videos::apart(&back, &small) < 2.0);
    let (part, _) = drawn(
        "convert chat-asset:1 --width 1600 --crop 100x50+104+790",
        &chart,
    );
    assert_eq!((part.dimensions(), *part.get_pixel(0, 0)), ((100, 50), bar));

    let photo = pictures::png(&pictures::photo(300, 200, 1));
    let film = pictures::gif((300, 200), &[([1, 2, 3], 5), ([4, 5, 6], 5)]);
    for file in [photo, film] {
        let refused = refusal("convert chat-asset:1 --width 150", &[&file]);
        assert_eq!(
            refused,
            "--width is for an SVG, and chat-asset:1 is none. Make it smaller instead: raster convert chat-asset:1 --resize 150x100"
        );
        let (_, advice) = refused.split_once(": raster ").expect("advice");
        assert_eq!(size_of(&raster(advice, &[&file]).expect("a copy")).0, 150);
    }
}

#[test]
fn a_mistake_in_an_svg_is_named_with_its_line_and_column() {
    let says = |line: u32, column: u32, cause: &str| {
        format!(
            "chat-asset:1 is an SVG with a mistake at line {line}, column {column}: {cause}. Fix it there and attach it again."
        )
    };
    let unclosed = "the root node was opened but never closed";
    let latin = [b"<svg>\n<text>K".as_slice(), b"\xF6ln</text></svg>"].concat();
    for (file, refused) in [
        (
            svg("<text>North</txt>").into_bytes(),
            says(2, 12, "expected 'text' tag, not 'txt'"),
        ),
        (
            svg("<text>R&D</text>").into_bytes(),
            says(2, 8, "malformed entity reference"),
        ),
        (
            svg("<g>").into_bytes(),
            says(3, 1, "expected 'g' tag, not 'svg'"),
        ),
        (b"<svg>\n<g>\n</g>\n".to_vec(), says(3, 5, unclosed)),
        (
            b"<svg>\n<rect wid".to_vec(),
            says(2, 10, "unexpected end of stream"),
        ),
        (latin, says(2, 8, "a letter that is not UTF-8")),
        (
            b"<!-- none -->\n<svg width='0' height='5'/>".to_vec(),
            says(2, 1, "SVG has an invalid size"),
        ),
        (
            b"<?xml version='1.0'>\n<svg width='5' height='5'/>".to_vec(),
            says(1, 20, "expected a whitespace not '>'"),
        ),
        (
            b"<!-- a chart\n<svg width='5' height='5'/>".to_vec(),
            says(2, 28, "expected '-->'"),
        ),
    ] {
        for verb in ["convert", "gif"] {
            assert_eq!(refusal(&format!("{verb} chat-asset:1"), &[&file]), refused);
        }
        let refusal = identify("chat-asset:1", file).expect_err("a refusal");
        assert_eq!(refusal.to_string(), refused);
    }
}

#[test]
fn an_svg_that_asks_for_too_many_pixels_is_refused_with_a_width_that_works() {
    let refused = |size: &str, millions: &str, width: u32| {
        format!(
            "chat-asset:1 is an SVG that would be {size}, {millions} million pixels, and raster draws up to 50 million. Draw it smaller: raster convert chat-asset:1 --width {width}"
        )
    };
    for (width, height, line, says) in [
        (
            "100000",
            "50000",
            "convert chat-asset:1",
            refused("100000x50000", "5000", 2000),
        ),
        (
            "100000",
            "50000",
            "gif chat-asset:1",
            refused("100000x50000", "5000", 2000),
        ),
        (
            "20",
            "9000000",
            "convert chat-asset:1",
            refused("20x9000000", "180", 1),
        ),
        (
            "1e30",
            "1e30",
            "convert chat-asset:1",
            refused("4294967295x4294967295", "18446744065120", 2000),
        ),
        (
            "800",
            "450",
            "convert chat-asset:1 --width 20000",
            refused("20000x11250", "225", 2000),
        ),
        (
            "1",
            "1",
            "convert chat-asset:1 --width 4294967295",
            refused("4294967295x4294967295", "18446744065120", 2000),
        ),
    ] {
        let file =
            format!("<svg width='{width}' height='{height}'><rect width='9' height='9'/></svg>");
        let refusal = refusal(line, &[file.as_bytes()]);
        assert_eq!(refusal, says);
        let (_, advice) = refusal.split_once("smaller: raster ").expect("advice");
        assert!(raster(advice, &[file.as_bytes()]).is_ok(), "{advice}");
    }
    let narrow = b"<svg width='1' height='60000000'/>";
    for line in ["convert chat-asset:1", "convert chat-asset:1 --width 1"] {
        assert_eq!(
            refusal(line, &[narrow]),
            "chat-asset:1 is an SVG that would be 1x60000000, 60 million pixels, and raster draws up to 50 million. No --width makes it fit: give the SVG a smaller width or height and attach it again."
        );
    }
}

#[test]
fn what_an_svg_links_to_outside_itself_is_left_out_and_counted() {
    let folder = tempfile::tempdir().expect("a folder");
    let red = pictures::png(&RgbImage::from_pixel(40, 40, Rgb([250, 0, 0])));
    let file = folder.path().join("red.png");
    std::fs::write(&file, &red).expect("a file");
    let file = file.to_str().expect("a path");
    let bar = "<rect width='50' height='50' fill='blue'/>";
    let (plain, made) = drawn("convert chat-asset:1", &svg(bar));
    assert!(made.skipped.is_empty(), "{:?}", made.skipped);
    let one = "1 link, in the tag on line 3";
    let two = "2 links, the first in the tag on line 3";
    for (inside, found) in [
        (
            format!("<image href='{file}' width='90' height='90'/>"),
            one,
        ),
        (
            "<image xlink:href='https://example.com/a.png' width='90' height='90'/>".into(),
            one,
        ),
        (
            "<use href='icons.svg#sun'/>\n<use href='b.svg#sun'/>".into(),
            two,
        ),
        (
            "<style>\n@import url( 'https://example.com/css?family=A' );</style>".into(),
            one,
        ),
        (
            "<style><![CDATA[ @import \"a.css\"; ]]></style>".into(),
            one,
        ),
        (
            "<style>@font-face { font-family: A; src: url(a.woff2), URL(a.ttf) }</style>".into(),
            two,
        ),
        ("<g style='mask: url(\"b.svg#m\")'/>".into(), one),
    ] {
        let (picture, made) = drawn("convert chat-asset:1", &svg(&format!("{bar}\n{inside}")));
        assert!(picture == plain, "{inside} changed the picture");
        let says = format!(
            "chat-asset:1 is drawn without what it links to, because raster opens nothing outside an SVG: {found}. A picture shows if it is inside the SVG, as a data: link"
        );
        assert_eq!(made.skipped, [says]);
        let says = ", without what the SVG links to outside itself";
        assert!(made.line.ends_with(says), "{}", made.line);
    }
    let styled = format!("<?xml-stylesheet href='a.css'?>\n{}", svg(bar));
    let (_, made) = drawn("gif chat-asset:1", &styled);
    assert!(
        made.skipped[0].contains(": 1 link, in the tag on line 1. "),
        "{made:?}"
    );
}

// A signed link is a password, and what a command prints is kept in more places than the file.
#[test]
fn no_part_of_a_link_in_an_svg_is_printed() {
    let link = "sftp://user:SECRET@files.example/SECRET/a.png?token=SECRET#SECRET";
    for inside in [
        format!("<image href='{link}'/>"),
        format!("<image xlink:href='{link}'/>"),
        format!("<use href='{link}'/>"),
        format!("<rect fill='url({link})' width='9' height='9'/>"),
        format!("<style>@import '{link}'; @font-face {{ src: url({link}) }}</style>"),
    ] {
        let linked = svg(&inside);
        let huge = linked.replace("width='200'", "width='900000'");
        let broken = linked.replace("</svg>", "");
        let mut printed = Vec::new();
        for file in [&linked, &huge, &broken] {
            match identify("chat-asset:1", file.clone().into_bytes()) {
                Ok((line, skipped)) => printed.extend([line, skipped.concat()]),
                Err(refusal) => printed.push(refusal.to_string()),
            }
            for line in ["convert chat-asset:1", "gif chat-asset:1"] {
                match raster(line, &[file.as_bytes()]) {
                    Ok(made) => printed.extend([made.line, made.skipped.concat()]),
                    Err(refusal) => printed.push(refusal.to_string()),
                }
            }
        }
        assert_eq!(printed.len(), 3 * 2 + 6);
        for text in printed {
            for part in ["SECRET", "sftp", "files.example", "a.png"] {
                assert!(!text.contains(part), "{inside}: {text}");
            }
        }
    }
}

#[test]
fn what_an_svg_has_inside_is_drawn_and_not_counted() {
    let red = pictures::png(&RgbImage::from_pixel(40, 40, Rgb([250, 0, 0])));
    let red: String = red.iter().map(|byte| format!("%{byte:02X}")).collect();
    let inside = format!(
        "<defs><rect id='r' width='50' height='50'/><linearGradient id='g'><stop stop-color='lime'/></linearGradient></defs><a href='https://example.com'><use href='#r' fill='url(#g)'/></a><image x='100' width='40' height='40' href='data:image/png,{red}'/>"
    );
    let (picture, made) = drawn("convert chat-asset:1 --background black", &svg(&inside));
    let seen = [(25, 25), (120, 20), (80, 80)].map(|(x, y)| picture.get_pixel(x, y).0);
    assert_eq!(seen, [[0, 255, 0], [250, 0, 0], [0, 0, 0]]);
    assert!(made.skipped.is_empty(), "{:?}", made.skipped);
}

#[test]
fn missing_letters_are_reported_without_printing_the_label() {
    let chart = svg("<text y='50'>Private 🍊</text>");
    for command in ["convert chat-asset:1", "gif chat-asset:1"] {
        let made = raster(command, &[chart.as_bytes()]).expect("a picture");
        let says = ", without some letters the built-in font lacks, such as emoji or Chinese";
        assert!(made.line.ends_with(says), "{}", made.line);
        assert!(!made.line.contains("Private") && !made.line.contains('🍊'));
        assert!(made.skipped.is_empty());
    }
}

const VARIABLE_RECT: &str =
    "<style>:root { --c: red }</style><rect width='50' height='50' fill='var(--c)'/>";
const COLOUR_NOTE: &str = ", SVG colours may be lost with var(), so write each colour out";

#[test]
fn variable_paint_warns_once_per_picture_or_gif() {
    let rect = svg(VARIABLE_RECT);
    let (picture, png) = drawn("convert chat-asset:1 --format png", &rect);
    assert_eq!(picture.get_pixel(25, 25).0, [0; 3]);
    let stroke = svg("<path d='M0 0L50 50' style='fill:none; stroke: var(--edge, red)'/>");
    let rule =
        svg("<style>.bar { fill:var(--bar) }</style><rect class='bar' width='50' height='50'/>");
    let gif = raster(
        "gif chat-asset:1 chat-asset:2",
        &[stroke.as_bytes(), rule.as_bytes()],
    )
    .expect("a GIF");
    for made in [
        png,
        drawn("gif chat-asset:1", &rect).1,
        drawn("convert chat-asset:1", &stroke).1,
        drawn("convert chat-asset:1", &rule).1,
        gif,
    ] {
        assert_eq!(made.line.matches(COLOUR_NOTE).count(), 1, "{}", made.line);
        for name in ["--c", "--edge", "--bar"] {
            assert!(!made.line.contains(name), "{}", made.line);
        }
        assert!(made.skipped.is_empty());
    }
}

#[test]
fn css_comments_do_not_hide_variable_paint() {
    let rule = svg(
        "<style>.bar { /* primary series */ fill: var(--series, red) }</style><rect class='bar' width='50' height='50'/>",
    );
    let inline =
        svg("<path d='M0 0L50 50' style='fill:none; /* arrows */ stroke:var(--edge, red)'/>");
    let clean = svg("<rect width='50' height='50' fill='red'/>");
    for chart in [&rule, &inline] {
        let (_, made) = drawn("convert chat-asset:1", chart);
        assert_eq!(made.line.matches(COLOUR_NOTE).count(), 1, "{}", made.line);
        for pair in [[chart, &clean], [&clean, chart]] {
            let made = raster("gif chat-asset:1 chat-asset:2", &pair.map(String::as_bytes))
                .expect("a GIF");
            assert_eq!(made.line.matches(COLOUR_NOTE).count(), 1, "{}", made.line);
        }
    }
}

#[test]
fn css_comments_alone_do_not_trigger_a_colour_note() {
    for inside in [
        "<rect width='50' height='50' style='fill: red /* was var(--series) */'/>",
        "<style>.bar { /* ; fill: var(--c); */ fill: red }</style><rect class='bar' width='50' height='50'/>",
        "<rect width='50' height='50' stroke='red /* was var(--edge) */'/>",
    ] {
        for command in ["convert chat-asset:1", "gif chat-asset:1"] {
            let (_, made) = drawn(command, &svg(inside));
            assert!(!made.line.contains("colours"), "{}", made.line);
        }
    }
}

#[test]
fn literal_paint_and_a_label_about_var_need_no_colour_note() {
    let chart = svg(
        "<rect width='50' height='50' fill='red' style='opacity:var(--alpha)'/><text y='80'>var()</text>",
    );
    for command in ["convert chat-asset:1", "gif chat-asset:1"] {
        let (_, made) = drawn(command, &chart);
        assert!(!made.line.contains("colours"), "{}", made.line);
    }
}

// If the drawing library learns one of these, the help can lose a sentence.
#[test]
fn a_css_variable_is_black_and_a_foreign_object_is_left_out_as_the_help_says() {
    let page = printed("convert --help");
    let page = page.split_whitespace().collect::<Vec<_>>().join(" ");
    let says = "Write each colour out, because var() comes out black, and labels as <text>, because <foreignObject> is left out.";
    assert!(page.contains(says), "{page}");
    let inside = format!(
        "{VARIABLE_RECT}<foreignObject x='50' width='150' height='100'><p xmlns='http://www.w3.org/1999/xhtml'>North</p></foreignObject>"
    );
    let (picture, made) = drawn("convert chat-asset:1 --background white", &svg(&inside));
    assert!(made.line.contains(COLOUR_NOTE), "{}", made.line);
    let says = ", without its <foreignObject> parts: write labels as <text>";
    assert!(made.line.ends_with(says), "{}", made.line);
    assert_eq!(picture.get_pixel(25, 25).0, [0; 3]);
    assert!(
        picture
            .enumerate_pixels()
            .all(|(x, y, seen)| (x < 50 && y < 50) || seen.0 == [255; 3])
    );
}

#[test]
fn an_svg_is_a_see_through_picture_like_any_other() {
    let half = svg("<rect width='100' height='100' fill='red' fill-opacity='.5'/>");
    let made = raster("convert chat-asset:1", &[half.as_bytes()]).expect("a PNG");
    let says = ", see-through: --background white puts white behind it";
    assert!(made.line.ends_with(says), "{}", made.line);
    let picture = image::load_from_memory(&made.bytes)
        .expect("a picture")
        .into_rgba8();
    assert_eq!(picture.get_pixel(50, 50).0, [255, 0, 0, 128]);
    assert_eq!(picture.get_pixel(150, 50).0[3], 0);
    let (white, made) = drawn("convert chat-asset:1 --background white", &half);
    assert_eq!(white.get_pixel(150, 50).0, [255; 3]);
    assert!(!made.line.contains("see-through"), "{}", made.line);
    let refused = refusal("convert chat-asset:1 --format jpeg", &[half.as_bytes()]);
    assert!(refused.contains("--background white"), "{refused}");
    let refused = refusal(TO_VIDEO, &[half.as_bytes()]);
    assert!(
        refused.starts_with("chat-asset:1 doesn't move"),
        "{refused}"
    );
    let (line, skipped) = identify("chat-asset:1", half.into_bytes()).expect("an SVG");
    assert!(line.starts_with("SVG, 200x100, "), "{line}");
    assert!(line.ends_with(" bytes, 1 frame, see-through"), "{line}");
    assert!(skipped.is_empty());
}

#[test]
fn an_svg_joins_a_gif() {
    let chart = pictures::chart("Arial");
    let photo = pictures::png(&pictures::photo(800, 450, 1));
    let line = "gif chat-asset:1 chat-asset:2";
    let made = raster(line, &[chart.as_bytes(), &photo]).expect("a GIF");
    let frames = played(&made);
    assert_eq!(frames.len(), 2);
    let (still, _) = drawn("convert chat-asset:1", &chart);
    assert!(videos::apart(&frames[0].0, &still) < 3.0);
}

#[test]
fn an_svg_is_known_by_its_first_element() {
    for start in [
        "\u{FEFF}<svg",
        "\n <svg",
        "<?xml version='1.0'?><svg",
        "<?xml version='1.0'?>\n<!-- a <chart> -->\n<!DOCTYPE svg PUBLIC '-//W3C//DTD SVG 1.1//EN' 'http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd'>\n<svg",
        "<!DOCTYPE svg [<!ENTITY blue '#00f'>]><svg fill='&blue;'",
    ] {
        let file = format!("{start} width='20' height='10'><rect width='20' height='10'/></svg>");
        assert_eq!(
            drawn("convert chat-asset:1", &file).0.dimensions(),
            (20, 10),
            "{start}"
        );
    }
    let prefixed = "<s:svg xmlns:s='http://www.w3.org/2000/svg' width='20' height='10'><s:rect width='20' height='10' fill='red'/></s:svg>";
    let (picture, _) = drawn("convert chat-asset:1", prefixed);
    assert_eq!(picture.get_pixel(10, 5).0, [255, 0, 0]);
}
