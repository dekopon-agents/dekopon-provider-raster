//! Whole command lines on the built component, under 100 billion fuel and 512 MiB.
#![allow(clippy::expect_used, clippy::panic)]

mod live;
mod pictures;
mod videos;

use dekopon_provider_sdk_testkit::{ConformanceError, conformance};
use dekopon_raster_provider::RasterProvider;
use image::{AnimationDecoder, DynamicImage, Rgb, RgbImage, codecs::gif::GifDecoder};
use live::{Answer, FUEL, MEMORY, component, replay, run};
use std::io::Cursor;

fn picture(answer: &Answer) -> DynamicImage {
    let [(content_type, bytes)] = answer.files.as_slice() else {
        panic!("one attachment: {}", answer.text)
    };
    let format = image::guess_format(bytes).expect("a picture");
    assert_eq!(format.to_mime_type(), content_type);
    assert!(bytes.len() <= 8 * 1024 * 1024);
    image::load_from_memory(bytes).expect("a whole picture")
}

fn size(answer: &Answer) -> (u32, u32) {
    let picture = picture(answer);
    (picture.width(), picture.height())
}

/// Each frame with its delay in milliseconds.
fn frames(bytes: &[u8]) -> Vec<(RgbImage, u32)> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).expect("a GIF");
    let frames = decoder.into_frames().collect_frames().expect("its frames");
    frames
        .into_iter()
        .map(|frame| {
            let delay = frame.delay().numer_denom_ms().0;
            (DynamicImage::from(frame.into_buffer()).into_rgb8(), delay)
        })
        .collect()
}

fn frames_of(answer: &Answer) -> Vec<(RgbImage, u32)> {
    frames(&answer.files[0].1)
}

fn blue(picture: &RgbImage) -> u64 {
    let sum: u64 = picture
        .pixels()
        .map(|Rgb([_, _, blue])| u64::from(*blue))
        .sum();
    sum / picture.pixels().len() as u64
}

fn within_limits(answer: &Answer) {
    eprintln!(
        "{} [{:.1} billion fuel, {} MiB]",
        answer.text.trim(),
        answer.fuel as f64 / 1e9,
        answer.memory >> 20
    );
    assert!(!answer.failed, "{}", answer.text);
    assert!(answer.fuel > 0 && answer.fuel <= FUEL);
    assert!(answer.memory <= MEMORY as u64);
}

#[test]
fn the_built_component_conforms() -> Result<(), ConformanceError> {
    conformance::<RasterProvider>(component())
}

#[test]
fn a_photo_is_resized_and_a_small_one_is_not_enlarged() {
    let photo = pictures::jpeg(&pictures::photo(4032, 3024, 1));
    let answer = run("convert chat-asset:1 --resize 2000x2000", &[&photo]);
    assert_eq!(size(&answer), (2000, 1500));
    assert!(
        answer.text.starts_with("2000x1500, JPEG, "),
        "{}",
        answer.text
    );
    assert!(
        answer.text.ends_with(", resized from 4032x3024\n"),
        "{}",
        answer.text
    );
    let small = pictures::jpeg(&pictures::photo(400, 300, 1));
    let answer = run("convert chat-asset:1 --resize 2000x2000", &[&small]);
    assert_eq!(size(&answer), (400, 300));
}

#[test]
fn a_sideways_photo_comes_out_upright_without_its_metadata_and_is_made_once() {
    let mut stored = RgbImage::from_pixel(300, 200, Rgb([20, 20, 200]));
    // Turn 6 shows the stored left edge at the top.
    image::imageops::replace(
        &mut stored,
        &RgbImage::from_pixel(60, 200, Rgb([220, 20, 20])),
        0,
        0,
    );
    let photo = pictures::turned_jpeg(&stored, 6);
    let line = "convert chat-asset:1 --resize 2000x2000";
    let first = replay(line, &[&photo], Some(Vec::new()));
    let upright = picture(&first).into_rgb8();
    assert_eq!(upright.dimensions(), (200, 300));
    assert!(upright.get_pixel(100, 10).0[0] > 180, "red on top");
    assert!(upright.get_pixel(100, 290).0[2] > 180, "blue below");
    let has = |bytes: &[u8], what: &[u8]| bytes.windows(what.len()).any(|part| part == what);
    assert!(has(&photo, b"GPS-LATITUDE"));
    assert!(!has(&first.files[0].1, b"GPS-LATITUDE") && !has(&first.files[0].1, b"Exif"));

    let earlier = first.derived.expect("a result to reuse");
    let second = replay(line, &[&photo], Some(vec![earlier.clone()]));
    assert!(second.files.is_empty(), "made again: {}", second.text);
    assert!(second.text.starts_with(&first.text), "{}", second.text);
    assert!(
        second.aside.contains("chat-asset:9 reused"),
        "{}",
        second.aside
    );
    let other = replay(
        "convert chat-asset:1 --resize 50x50",
        &[&photo],
        Some(vec![earlier]),
    );
    assert_eq!(size(&other), (33, 50));
}

#[test]
fn a_wide_picture_crops_and_a_huge_one_is_refused_with_its_size() {
    let wide = pictures::photo(14000, 1000, 1);
    let answer = run(
        "convert chat-asset:1 --crop 1500x900+8300+100",
        &[&pictures::png(&wide)],
    );
    let part = image::imageops::crop_imm(&wide, 8300, 100, 1500, 900).to_image();
    assert!(picture(&answer).into_rgb8() == part, "{}", answer.text);
    assert!(
        answer.text.contains("cut from 14000x1000"),
        "{}",
        answer.text
    );
    let huge = pictures::png(&RgbImage::new(10000, 6000));
    let answer = run("convert chat-asset:1 --crop 100x100+0+0", &[&huge]);
    assert!(answer.failed);
    assert_eq!(
        answer.text.trim(),
        "chat-asset:1 is 10000x6000, 60 million pixels, and raster reads up to 50 million. Ask for a smaller copy of it."
    );
}

#[test]
fn a_see_through_picture_becomes_a_jpeg_only_with_a_background() {
    let picture_file = pictures::see_through_png(&pictures::half_red(200, 100));
    let refused = run("convert chat-asset:1 --format jpeg", &[&picture_file]);
    assert!(refused.failed && refused.files.is_empty());
    assert_eq!(
        refused.text.trim(),
        "chat-asset:1 has see-through parts and a JPEG has none. Say what goes behind it: --background white, or keep --format png"
    );
    let answer = run(
        "convert chat-asset:1 --format jpeg --background white",
        &[&picture_file],
    );
    assert_eq!(answer.files[0].0, "image/jpeg");
    let flat = picture(&answer).into_rgb8();
    assert!(flat.get_pixel(190, 50).0.iter().all(|level| *level > 250));
    assert!(flat.get_pixel(10, 50).0[0] > 180);
}

#[test]
fn three_pictures_make_a_looping_gif_and_a_fourth_joins_it() {
    let shots = [1, 2, 3].map(|seed| pictures::png(&pictures::photo(3200, 2000, seed)));
    let shots = shots.each_ref().map(Vec::as_slice);
    let line = "gif chat-asset:1 chat-asset:2 chat-asset:3 --delay 900 --max-bytes 5MB";
    let answer = run(line, &shots);
    within_limits(&answer);
    let [(content_type, made)] = answer.files.as_slice() else {
        panic!("one attachment: {}", answer.text)
    };
    assert_eq!(content_type, "image/gif");
    assert!(made.len() < 5_000_000);
    assert!(
        answer.text.contains(", 3 frames, 2.7 s, "),
        "{}",
        answer.text
    );
    let lighter = run(&line.replace("5MB", "2MB"), &shots);
    assert!(lighter.files[0].1.len() <= 2_000_000);
    let says = ", shrunk from 3200x2000 to fit 2.0 MB\n";
    assert!(lighter.text.ends_with(says), "{}", lighter.text);
    let looped = made
        .windows(16)
        .any(|part| part == b"NETSCAPE2.0\x03\x01\0\0\0");
    assert!(looped, "it loops without end");
    let three = frames(made);
    let blues: Vec<u64> = three.iter().map(|(frame, _)| blue(frame)).collect();
    assert!(
        blues.is_sorted_by(|a, b| a + 20 < *b),
        "in order: {blues:?}"
    );

    let fourth = pictures::jpeg(&RgbImage::from_pixel(300, 300, Rgb([10, 200, 10])));
    let answer = run(
        "gif chat-asset:1 chat-asset:2 --delay 400",
        &[made, &fourth],
    );
    within_limits(&answer);
    let four = frames(&answer.files[0].1);
    let delays: Vec<u32> = four.iter().map(|(_, delay)| *delay).collect();
    assert_eq!(delays, [900, 900, 900, 400]);
    let (last, _) = &four[3];
    let (width, height) = last.dimensions();
    assert!(
        last.get_pixel(3, 3).0.iter().all(|level| *level > 245),
        "white around"
    );
    assert!(
        last.get_pixel(width / 2, height / 2).0[1] > 180,
        "green within"
    );
}

#[test]
fn a_48_megapixel_photo_finishes_within_the_live_limits() {
    let photo = pictures::jpeg(&pictures::photo(8000, 6000, 1));
    std::thread::scope(|scope| {
        for (line, expected) in [
            (
                "convert chat-asset:1 --resize 2000x2000",
                Some((2000, 1500)),
            ),
            ("convert chat-asset:1 --resize 6000x6000", None),
            ("convert chat-asset:1 --format jpeg --max-bytes 1MB", None),
            // At full size this PNG alone would cost more than the whole call may.
            ("convert chat-asset:1 --format png", None),
        ] {
            let photo = &photo;
            scope.spawn(move || {
                let answer = run(line, &[photo]);
                within_limits(&answer);
                let made = size(&answer);
                assert!(expected.is_none_or(|expected| made == expected), "{made:?}");
                let shape = f64::from(made.0) / f64::from(made.1);
                assert!((shape - 4.0 / 3.0).abs() < 0.01, "{made:?}");
                if line.contains("1MB") {
                    assert!(answer.files[0].1.len() <= 1_000_000);
                }
            });
        }
    });
}

#[test]
fn a_108_megapixel_photo_of_a_sign_can_be_read_from_its_smaller_copy() {
    let sign = |width: u32| {
        let line = format!("convert chat-asset:1 --width {width}");
        picture(&run(&line, &[pictures::sign().as_bytes()])).into_rgb8()
    };
    // The sign is in the middle, and its letters are 150 pixels high.
    let mut upright = pictures::photo(12000, 9000, 1);
    image::imageops::replace(&mut upright, &sign(1800), 5100, 3600);
    let photo = pictures::jpeg(&upright);
    let turned = pictures::turned_jpeg(&image::imageops::rotate270(&upright), 6);
    drop(upright);
    std::thread::scope(|scope| {
        for file in [&photo, &turned] {
            let sign = &sign;
            scope.spawn(move || {
                let answer = run("convert chat-asset:1 --resize 1600x1600", &[file]);
                within_limits(&answer);
                let says = ", resized from 12000x9000\n";
                assert!(answer.text.ends_with(says), "{}", answer.text);
                assert_eq!(size(&answer), (1600, 1200));
                let copy = picture(&answer).into_rgb8();
                let copied = image::imageops::crop_imm(&copy, 680, 480, 240, 240).to_image();
                pictures::assert_sign_is_read(&copied, &sign(240));
            });
            scope.spawn(move || {
                let answer = run("convert chat-asset:1 --crop 1800x1800+5100+3600", &[file]);
                within_limits(&answer);
                let says = ", cut from 12000x9000 at half its size\n";
                assert!(answer.text.ends_with(says), "{}", answer.text);
                pictures::assert_sign_is_read(&picture(&answer).into_rgb8(), &sign(900));
            });
            scope.spawn(move || {
                let answer = run("identify chat-asset:1", &[file]);
                let says = "JPEG, 12000x9000, ";
                assert!(answer.text.starts_with(says), "{}", answer.text);
            });
        }
    });
}

#[test]
fn a_200_megapixel_photo_finishes_within_the_live_limits() {
    // Nearly as heavy as a file may be, too.
    let mut photo = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut photo, 88)
        .encode_image(&pictures::photo(16384, 12288, 1))
        .expect("a JPEG");
    std::thread::scope(|scope| {
        for (line, expected) in [
            ("convert chat-asset:1 --resize 1600x1600", (1600, 1200)),
            ("convert chat-asset:1", (8192, 6144)),
        ] {
            let photo = &photo;
            scope.spawn(move || {
                let answer = run(line, &[photo]);
                within_limits(&answer);
                assert_eq!(size(&answer), expected);
            });
        }
    });
}

#[test]
fn five_phone_photos_make_a_gif_within_the_live_limits() {
    let photo = pictures::jpeg(&pictures::photo(4032, 3024, 1));
    let answer = run(
        "gif chat-asset:1 chat-asset:2 chat-asset:3 chat-asset:4 chat-asset:5",
        &[photo.as_slice(); 5],
    );
    within_limits(&answer);
    assert_eq!(frames(&answer.files[0].1).len(), 5);
    assert!(answer.files[0].1.len() <= 8 * 1024 * 1024);
}

#[test]
fn a_sheet_of_frames_becomes_a_gif_within_the_live_limits() {
    let sheet = pictures::png(&pictures::sheet((1254, 1254), (3, 3), 5));
    let answer = run("gif chat-asset:1 --grid 3x3 --delay 120", &[&sheet]);
    within_limits(&answer);
    let says = ", 418x418 cells of 1254x1254, 1% trimmed\n";
    assert!(answer.text.ends_with(says), "{}", answer.text);
    let made = frames_of(&answer);
    assert_eq!(made.len(), 9);
    assert!(
        made.iter()
            .all(|(frame, delay)| *delay == 120 && frame.dimensions() == (410, 410))
    );

    // The largest picture an image service returns, in the most cells.
    let largest = pictures::photo(3840, 2160, 1);
    // As much as raster reads at once.
    let huge = pictures::jpeg(&pictures::photo(8000, 6000, 1));
    let largest = pictures::png(&largest);
    std::thread::scope(|scope| {
        for (files, count) in [
            (vec![largest.as_slice()], 25),
            (vec![huge.as_slice(); 2], 50),
        ] {
            scope.spawn(move || {
                let names = ["chat-asset:1", "chat-asset:2"][..files.len()].join(" ");
                let answer = run(&format!("gif {names} --grid 5x5"), &files);
                within_limits(&answer);
                assert_eq!(frames_of(&answer).len(), count);
            });
        }
    });
}

#[test]
fn a_long_gif_finishes_or_is_refused_with_what_to_type() {
    let film = |frames: u32| {
        let shades = (0..frames).map(|shade| ([(shade % 200) as u8, 9, 90], 5));
        pictures::gif((1280, 720), &shades.collect::<Vec<_>>())
    };
    let (long, joined) = (film(1200), film(100));
    let still = run("convert chat-asset:1", &[&long]);
    within_limits(&still);
    assert!(
        still
            .text
            .contains("a still of 9 of the first 1085 of its 1200 frames, 3 across"),
        "{}",
        still.text
    );
    let refused = run("gif chat-asset:1", &[&long]);
    assert_eq!(
        refused.text.trim(),
        "chat-asset:1 has 1200 frames, 1106 million pixels; raster makes a GIF or a video of up to 1000 frames and 100 million pixels. raster convert chat-asset:1 shows 9 of its frames"
    );
    let answer = run("gif chat-asset:1 --resize 640x640", &[&joined]);
    within_limits(&answer);
    assert_eq!(frames(&answer.files[0].1).len(), 100);
}

#[test]
fn a_photo_joins_a_long_gif_within_the_live_limits() {
    let photo = pictures::jpeg(&pictures::photo(4032, 3024, 1));
    std::thread::scope(|scope| {
        for (size, frames, line) in [
            (
                (480, 270),
                120,
                "gif chat-asset:1 chat-asset:2 --max-bytes 5MB",
            ),
            ((320, 240), 240, "gif chat-asset:1 chat-asset:2"),
            // As much as one GIF may hold: 1000 frames and 100 million pixels.
            ((480, 208), 999, "gif chat-asset:1 chat-asset:3"),
        ] {
            let photo = &photo;
            scope.spawn(move || {
                let shades = (0..frames).map(|shade| ([(shade % 200) as u8, 9, 90], 5));
                let film = pictures::gif(size, &shades.collect::<Vec<_>>());
                let small = pictures::png(&RgbImage::new(480, 208));
                let answer = run(line, &[&film, photo, &small]);
                within_limits(&answer);
                let made = frames_of(&answer);
                assert_eq!(made.len(), frames + 1);
                assert_eq!((made[0].1, made[frames].1), (50, 700));
                let says = format!(": {} frames are too much work any larger\n", frames + 1);
                assert!(answer.text.ends_with(&says), "{}", answer.text);
            });
        }
    });
}

#[test]
fn a_large_smooth_picture_becomes_a_png_within_the_live_limits() {
    // Its PNG weighs just over the limit, which is dearer than one that weighs far more.
    let large = image::imageops::fast_blur(&pictures::photo(7000, 5100, 1), 3.0);
    let answer = run(
        "convert chat-asset:1 --format png",
        &[&pictures::jpeg(&large)],
    );
    within_limits(&answer);
    assert!(answer.text.ends_with(" to fit 8.4 MB\n"), "{}", answer.text);
}

#[test]
fn identify_says_what_a_picture_is_and_attaches_nothing() {
    let photo = pictures::turned_jpeg(&pictures::photo(300, 200, 1), 6);
    let answer = run("identify chat-asset:1", &[&photo]);
    assert!(
        answer.text.starts_with("JPEG, 200x300, "),
        "{}",
        answer.text
    );
    assert!(
        answer.text.ends_with(" kB, 1 frame, not see-through\n"),
        "{}",
        answer.text
    );
    assert!(answer.files.is_empty());
}

const TO_VIDEO: &str = "convert chat-asset:1 --format mp4";

fn video_within_limits(line: &str, film: &[u8]) -> (Answer, videos::Video) {
    let answer = run(line, &[film]);
    within_limits(&answer);
    let [(content_type, bytes)] = answer.files.as_slice() else {
        panic!("one attachment: {}", answer.text)
    };
    assert_eq!(content_type, "video/mp4");
    assert!(bytes.len() <= 8 * 1024 * 1024);
    let video = videos::read(bytes);
    assert_eq!(video.boxes, ["ftyp", "moov", "mdat"]);
    (answer, video)
}

#[test]
fn a_gif_of_nine_frames_becomes_a_video_that_shows_them_as_it_does() {
    let sheet = pictures::png(&pictures::sheet((1254, 1254), (3, 3), 5));
    let gif = run("gif chat-asset:1 --grid 3x3 --delay 110", &[&sheet]);
    let (answer, video) = video_within_limits(TO_VIDEO, &gif.files[0].1);
    let says = "410x410, 9 frames, played 7 times, 6.9 s, ";
    assert!(answer.text.starts_with(says), "{}", answer.text);
    assert_eq!((video.size, video.millis), ((410, 410), 9 * 110 * 7));
    // Constrained Baseline is profile 66 with the second limit set. No frame looks ahead.
    assert_eq!((video.profile[0], video.profile[1] & 0x40), (66, 0x40));
    assert_eq!(video.kinds, "IPPPPPPPP".repeat(7));
    assert_eq!(video.keys, [1, 10, 19, 28, 37, 46, 55]);
    let drawn = frames_of(&gif);
    let shown = video.one_of(7);
    assert_eq!(shown.len(), 9);
    for (index, (frame, delay)) in shown.iter().enumerate() {
        assert_eq!(*delay, 110);
        let apart = |other: usize| videos::apart(frame, &drawn[other].0);
        assert!(apart(index) < 4.0, "frame {index}: {}", apart(index));
        let nearest = (0..9).min_by(|a, b| apart(*a).total_cmp(&apart(*b)));
        assert_eq!(nearest, Some(index), "in order");
    }
}

#[test]
fn a_long_a_large_and_a_noisy_gif_become_videos_within_the_live_limits() {
    /// Noise in eight colours: as many bytes as a GIF of this size may have.
    fn noise(x: u32, y: u32, frame: u32) -> u8 {
        pictures::noise(x, y, frame) & 0x92
    }
    fn late(x: u32, y: u32, frame: u32) -> u8 {
        if frame < 5 { 9 } else { noise(x, y, frame) }
    }
    fn still(x: u32, y: u32, _: u32) -> u8 {
        noise(x, y, 0)
    }
    type Draw = fn(u32, u32, u32) -> u8;
    let films: [((u16, u16), u32, Draw, &str); 9] = [
        (
            (800, 450),
            176,
            pictures::ball,
            "800x450, 176 frames, 8.8 s, ",
        ),
        (
            (1373, 1373),
            6,
            pictures::ball,
            "1372x1372, 6 frames, played 20 times, 6.0 s, ",
        ),
        // The most pixels a GIF may have: all new in every frame, only in the last ones, or never.
        ((2000, 2000), 25, noise, ""),
        ((2000, 2000), 25, late, ""),
        ((2000, 2000), 25, still, ""),
        ((2000, 2000), 2, noise, ""),
        ((5000, 5000), 4, noise, ""),
        ((300, 330), 999, noise, ""),
        ((500, 500), 400, pictures::ball, "500x500, 400 frames, "),
    ];
    std::thread::scope(|scope| {
        for (size, frames, draw, says) in films {
            scope.spawn(move || {
                let film = pictures::film(size, frames, 5, draw);
                let (answer, video) = video_within_limits(TO_VIDEO, &film);
                assert!(answer.text.starts_with(says), "{}", answer.text);
                assert_eq!(video.frames.len() % frames as usize, 0);
                assert!(video.millis >= 6_000);
                // Noise comes out smaller, and still large enough to look at.
                let (width, height) = video.size;
                assert!(width.max(height) > 70, "{}", answer.text);
            });
        }
    });
}

#[test]
fn a_large_see_through_gif_becomes_a_smaller_video_within_the_live_limits() {
    let film = pictures::see_through_film((2000, 2000), 25);
    let line = format!("{TO_VIDEO} --resize 1500x1500 --background black --max-bytes 1MB");
    let (answer, video) = video_within_limits(&line, &film);
    assert!(answer.files[0].1.len() <= 1_000_000, "{}", answer.text);
    let corner = video.frames[0].0[(2, 2)];
    assert!(corner.0.iter().all(|level| *level < 12), "{corner:?}");
}

#[test]
fn a_chart_becomes_a_png_with_every_label_within_the_live_limits() {
    let chart = pictures::chart("Helvetica, Arial, sans-serif");
    let answer = run("convert chat-asset:1 --format png", &[chart.as_bytes()]);
    within_limits(&answer);
    assert!(answer.text.starts_with("800x450, PNG, ") && answer.aside.is_empty());
    pictures::assert_every_label(&picture(&answer).into_rgb8());

    // As much as raster draws at once.
    let answer = run("convert chat-asset:1 --width 9450", &[chart.as_bytes()]);
    within_limits(&answer);
    assert_eq!(size(&answer), (9450, 5316));
}

#[test]
fn an_svg_with_a_mistake_or_a_huge_canvas_is_refused_in_one_line() {
    let wrong = pictures::chart("Arial").replace("R&amp;D", "R&D");
    let refused = run("convert chat-asset:1 --format png", &[wrong.as_bytes()]);
    assert!(refused.failed && refused.files.is_empty());
    assert_eq!(
        refused.text,
        "chat-asset:1 is an SVG with a mistake at line 28, column 24: malformed entity reference. Fix it there and attach it again.\n"
    );
    for size in ["width='90000' height='60000'", "width='1e38' height='1e38'"] {
        let huge = format!("<svg {size}><circle r='9'/></svg>");
        let refused = run("convert chat-asset:1", &[huge.as_bytes()]);
        assert!(refused.failed && refused.files.is_empty());
        let says = "raster draws up to 50 million. Draw it smaller: raster convert chat-asset:1 --width 2000\n";
        assert!(refused.text.ends_with(says), "{}", refused.text);
    }
}

#[test]
fn an_svg_that_names_an_outside_picture_is_drawn_without_it_and_stderr_says_only_that() {
    let chart = pictures::chart("Arial");
    let logo = "<image href=\"https://example.com/logo.png?token=SECRET\" width=\"800\" height=\"450\"/></svg>";
    let linked = chart.replace("</svg>", logo);
    let plain = run("convert chat-asset:1", &[chart.as_bytes()]);
    let answer = run("convert chat-asset:1", &[linked.as_bytes()]);
    within_limits(&answer);
    assert!(answer.files == plain.files, "the same picture");
    let line = plain.text.trim_end();
    let line = format!("{line}, without what the SVG links to outside itself\n");
    assert_eq!(answer.text, line);
    // The link is a secret when it is signed, so no part of it is printed.
    let last = linked.lines().count();
    let says = format!(
        "chat-asset:1 is drawn without what it links to, because raster opens nothing outside an SVG: 1 link, in the tag on line {last}. A picture shows if it is inside the SVG, as a data: link\n"
    );
    assert_eq!(answer.aside, says);
    let command = "convert chat-asset:1";
    let first = replay(command, &[linked.as_bytes()], Some(Vec::new()));
    let earlier = first.derived.expect("a result to reuse");
    let again = replay(command, &[linked.as_bytes()], Some(vec![earlier]));
    assert!(again.files.is_empty(), "made again: {}", again.text);
    // Its stderr is not kept, so the answer has to say it.
    assert!(again.text.starts_with(&line), "{}", again.text);
    assert_eq!(
        run("identify chat-asset:1", &[linked.as_bytes()]).aside,
        says
    );
}

#[test]
fn all_svg_omissions_stay_on_the_saved_line() {
    let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='200' height='100'>
        <text y='50'>Private 🍊</text><foreignObject>Hidden</foreignObject>
        <image href='outside.png'/></svg>";
    let files = &[svg.as_bytes()];
    let says = ", without what the SVG links to outside itself, without some letters the built-in font lacks, such as emoji or Chinese, without its <foreignObject> parts: write labels as <text>\n";
    for command in ["convert chat-asset:1", "gif chat-asset:1"] {
        let first = replay(command, files, Some(Vec::new()));
        assert_eq!(first.text.lines().count(), 1);
        assert!(first.text.ends_with(says), "{}", first.text);
        for part in ["Private", "🍊", "Hidden", "outside.png"] {
            assert!(!first.text.contains(part) && !first.aside.contains(part));
        }
        let earlier = first.derived.expect("a result to reuse");
        let again = replay(command, files, Some(vec![earlier]));
        assert!(again.files.is_empty(), "made again: {}", again.text);
        assert!(first.aside.contains("1 link") && !again.aside.contains("1 link"));
        assert!(again.text.starts_with(&first.text), "{}", again.text);
    }
    let identified = run("identify chat-asset:1", files);
    assert!(identified.text.ends_with("1 frame, see-through\n"));
}

#[test]
fn a_deep_svg_is_drawn_or_refused_and_never_kills_the_call() {
    // What takes the most of the call stack at each level.
    let layers = [
        ("<g opacity='.99'>", "</g>"),
        (
            "<g clip-path='url(#c)' mask='url(#m)' filter='url(#f)'>",
            "</g>",
        ),
        ("<svg width='90' height='90' viewBox='0 0 91 91'>", "</svg>"),
        ("<switch>", "</switch>"),
    ];
    for (open, close) in layers {
        for (depth, drawn) in [(190, true), (300, false), (20_000, false)] {
            let deep = format!(
                "<svg width='90' height='90'><clipPath id='c'><rect width='80' height='80'/></clipPath><mask id='m'><rect width='80' height='80' fill='white'/></mask><filter id='f'><feOffset dx='0'/></filter>{}<rect width='9' height='9'/>{}</svg>",
                open.repeat(depth),
                close.repeat(depth)
            );
            let answer = run("convert chat-asset:1", &[deep.as_bytes()]);
            if drawn {
                within_limits(&answer);
                assert_eq!(size(&answer), (90, 90));
            } else {
                assert_eq!(
                    answer.text,
                    "chat-asset:1 is an SVG with a mistake at line 1, column 1: its elements are more than 200 deep in one another. Fix it there and attach it again.\n"
                );
            }
        }
    }
}
