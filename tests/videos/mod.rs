//! Reads an MP4 back, box by box, and decodes every frame in it.
#![allow(
    dead_code,
    reason = "the unit and the component tests share this, and each uses a part"
)]
use image::{Rgb, RgbImage};
use rusty_h264_decoder::Decoder;

pub struct Video {
    /// The outermost boxes, in order.
    pub boxes: Vec<String>,
    pub size: (u32, u32),
    /// The profile, its limits and the level.
    pub profile: [u8; 3],
    /// What each frame is coded as: `I` stands alone, `P` looks back.
    pub kinds: String,
    /// The frames a player may start at, counted from one.
    pub keys: Vec<u32>,
    /// Each frame with its milliseconds.
    pub frames: Vec<(RgbImage, u32)>,
    pub millis: u32,
}

impl Video {
    /// The frames of one loop, after a look at every other loop being the same.
    pub fn one_of(&self, plays: usize) -> &[(RgbImage, u32)] {
        assert_eq!(self.frames.len() % plays, 0);
        let mut loops = self.frames.chunks(self.frames.len() / plays);
        let first = loops.next().expect("a loop");
        assert!(loops.all(|next| next == first), "each loop is the same");
        first
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes"))
}

fn boxes(mut bytes: &[u8]) -> Vec<(String, &[u8])> {
    let mut found = Vec::new();
    while !bytes.is_empty() {
        let (one, rest) = bytes.split_at(word(bytes, 0) as usize);
        let name = String::from_utf8(one[4..8].to_vec()).expect("a name");
        found.push((name, &one[8..]));
        bytes = rest;
    }
    found
}

fn within<'a>(bytes: &'a [u8], path: &str) -> &'a [u8] {
    path.split('/').fold(bytes, |bytes, name| {
        let mut all = boxes(bytes).into_iter();
        all.find(|(found, _)| found == name).expect(name).1
    })
}

/// The rows of a table, which start after its flags and its count.
fn rows(table: &[u8], start: usize, columns: usize) -> Vec<Vec<u32>> {
    let count = word(table, start - 4) as usize;
    let words: Vec<u32> = (0..count * columns)
        .map(|index| word(table, start + index * 4))
        .collect();
    assert_eq!(table.len(), start + words.len() * 4, "no more, no less");
    words.chunks(columns).map(<[u32]>::to_vec).collect()
}

/// The second number of a slice says its kind; each is written as so many zeros, then as many bits.
fn kind(slice: &[u8]) -> char {
    let mut bits = slice[1..]
        .iter()
        .flat_map(|byte| (0..8).rev().map(move |bit| byte >> bit & 1));
    let mut number = || {
        let zeros = bits.by_ref().take_while(|bit| *bit == 0).count();
        let rest = bits.by_ref().take(zeros);
        rest.fold(1_u32, |so_far, bit| so_far << 1 | u32::from(bit)) - 1
    };
    number();
    ['P', 'B', 'I'][number() as usize % 5]
}

pub fn read(file: &[u8]) -> Video {
    let outer = boxes(file).into_iter().map(|(name, _)| name).collect();
    let track = within(file, "moov/trak");
    let table = within(track, "mdia/minf/stbl");
    // One entry, whose own fields come before the box of its parameters.
    let entry = &within(table, "stsd")[8..];
    let size = word(entry, 8 + 24);
    let parameters = within(&entry[8 + 78..], "avcC");
    let (sequence, rest) = parameters[8..].split_at(parameters[7].into());
    let picture = &rest[3..];
    assert_eq!(picture.len(), usize::from(rest[2]));

    let mut at = rows(within(table, "stco"), 8, 1)[0][0] as usize;
    let lengths = rows(within(table, "stsz"), 12, 1);
    let delays = rows(within(table, "stts"), 8, 2);
    assert_eq!(
        rows(within(table, "stsc"), 8, 3),
        [[1, lengths.len() as u32, 1]]
    );
    assert_eq!(word(within(track, "mdia/mdhd"), 12), 1000, "milliseconds");
    let mut delays = delays
        .iter()
        .flat_map(|row| std::iter::repeat_n(row[1], row[0] as usize));
    let mut decoder = Decoder::new();
    let start = [0, 0, 0, 1];
    let mut kinds = String::new();
    let mut frames = Vec::new();
    for length in lengths {
        let mut stream = [&start, sequence, &start, picture].concat();
        let end = at + length[0] as usize;
        while at < end {
            let unit = &file[at + 4..at + 4 + word(file, at) as usize];
            kinds.push(kind(unit));
            stream.extend(start);
            stream.extend(unit);
            at += 4 + unit.len();
        }
        assert_eq!(at, end);
        let planes = decoder.decode(&stream).expect("H.264").expect("a frame");
        let picture = RgbImage::from_fn(planes.width as u32, planes.height as u32, |x, y| {
            let (x, y) = (x as usize, y as usize);
            let colour = y / 2 * (planes.width / 2) + x / 2;
            let light = 1.164 * (f32::from(planes.y[y * planes.width + x]) - 16.0);
            let u = f32::from(planes.u[colour]) - 128.0;
            let v = f32::from(planes.v[colour]) - 128.0;
            Rgb([
                light + 1.596 * v,
                light - 0.392 * u - 0.813 * v,
                light + 2.017 * u,
            ]
            .map(|level| level.round().clamp(0.0, 255.0) as u8))
        });
        frames.push((picture, delays.next().expect("a delay")));
    }
    assert_eq!((at, delays.next()), (file.len(), None));
    Video {
        boxes: outer,
        size: (size >> 16, size & 0xffff),
        profile: [sequence[1], sequence[2], sequence[3]],
        kinds,
        keys: rows(within(table, "stss"), 8, 1).concat(),
        frames,
        millis: word(within(file, "moov/mvhd"), 16),
    }
}

/// How far apart two pictures of one size are: the mean over every level of every pixel.
pub fn apart(one: &RgbImage, other: &RgbImage) -> f64 {
    assert_eq!(one.dimensions(), other.dimensions());
    let sum: u64 = one
        .iter()
        .zip(other.iter())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    sum as f64 / one.as_raw().len() as f64
}
