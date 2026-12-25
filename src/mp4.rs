//! Writes the boxes of an MP4 with one silent H.264 track, its index before its data.
use crate::{RasterError, options::Size};

/// The units a delay is counted in.
const TICKS_A_SECOND: u32 = 1000;
const TICKS_A_CENTI: u32 = 10;
/// Moves nothing: a picture is shown as it is stored.
const AS_STORED: [u32; 9] = [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000];
const DOTS_AN_INCH: u32 = 72 << 16;

/// One loop of H.264, a sample a frame. The first is the only key frame.
#[derive(Default)]
pub(crate) struct Loop {
    pub(crate) samples: Vec<Sample>,
    /// The sequence and the picture parameters, which a player reads first.
    pub(crate) sequence: Vec<u8>,
    pub(crate) picture: Vec<u8>,
}

pub(crate) struct Sample {
    /// Each unit after its length.
    pub(crate) bytes: Vec<u8>,
    pub(crate) centis: u16,
}

/// The loop's bytes, `plays` times over.
pub(crate) fn file(size: Size, film: &Loop, plays: usize) -> Result<Vec<u8>, RasterError> {
    let [_, profile, limits, level, ..] = film.sequence[..] else {
        return Err(RasterError::Encode(
            "the video has no parameters".to_owned(),
        ));
    };
    let samples = || (0..plays).flat_map(|_| &film.samples);
    let count = word(plays * film.samples.len())?;
    let ticks = |sample: &Sample| u32::from(sample.centis) * TICKS_A_CENTI;
    let total = samples().map(ticks).sum();
    let mut lengths = Vec::new();
    for sample in samples() {
        lengths.push(word(sample.bytes.len())?);
    }

    let mut parameters = vec![1, profile, limits, level, 0xff, 0xe1];
    parameters.extend(half(film.sequence.len())?);
    parameters.extend(&film.sequence);
    parameters.push(1);
    parameters.extend(half(film.picture.len())?);
    parameters.extend(&film.picture);

    let mut entry = vec![0; 24];
    entry[7] = 1;
    entry.extend(half(size.width as usize)?);
    entry.extend(half(size.height as usize)?);
    entry.extend(words(&[DOTS_AN_INCH, DOTS_AN_INCH, 0]));
    entry.extend([0, 1]);
    entry.extend([0; 32]);
    entry.extend([0, 24, 0xff, 0xff]);

    let delays: Vec<u32> = samples().flat_map(|sample| [1, ticks(sample)]).collect();
    let mut keys = Vec::new();
    for play in 0..plays {
        keys.push(word(play * film.samples.len() + 1)?);
    }
    let index = |start: u32| -> Result<Vec<u8>, RasterError> {
        let table = tag(
            b"stbl",
            &[
                &tag(
                    b"stsd",
                    &[
                        &words(&[0, 1]),
                        &tag(b"avc1", &[&entry, &tag(b"avcC", &[&parameters])?])?,
                    ],
                )?,
                &tag(b"stts", &[&words(&[0, count]), &words(&delays)])?,
                &tag(b"stss", &[&words(&[0, word(plays)?]), &words(&keys)])?,
                &tag(b"stsc", &[&words(&[0, 1, 1, count, 1])])?,
                &tag(b"stsz", &[&words(&[0, 0, count]), &words(&lengths)])?,
                &tag(b"stco", &[&words(&[0, 1, start])])?,
            ],
        )?;
        let here = tag(b"url ", &[&words(&[1])])?;
        let source = tag(b"dinf", &[&tag(b"dref", &[&words(&[0, 1]), &here])?])?;
        let information = tag(
            b"minf",
            &[&tag(b"vmhd", &[&words(&[1, 0, 0])])?, &source, &table],
        )?;
        let undetermined = 0x55c4_0000;
        let media = tag(
            b"mdia",
            &[
                &tag(
                    b"mdhd",
                    &[&words(&[0, 0, 0, TICKS_A_SECOND, total, undetermined])],
                )?,
                &tag(b"hdlr", &[&words(&[0, 0]), b"vide", &[0; 12], b"Video\0"])?,
                &information,
            ],
        )?;
        let track = tag(
            b"tkhd",
            &[
                &words(&[3, 0, 0, 1, 0, total, 0, 0, 0, 0]),
                &words(&AS_STORED),
                &words(&[size.width << 16, size.height << 16]),
            ],
        )?;
        let film = tag(
            b"mvhd",
            &[
                &words(&[0, 0, 0, TICKS_A_SECOND, total, 1 << 16, 1 << 24, 0, 0]),
                &words(&AS_STORED),
                &words(&[0, 0, 0, 0, 0, 0, 2]),
            ],
        )?;
        tag(b"moov", &[&film, &tag(b"trak", &[&track, &media])?])
    };
    let kind = tag(b"ftyp", &[b"isom", &words(&[0x200]), b"isomavc1mp42"])?;
    // The index says where the data starts, and is as long whatever it says.
    let start = kind.len() + index(0)?.len() + 8;
    let data: Vec<&[u8]> = samples().map(|sample| &sample.bytes[..]).collect();
    Ok([kind, index(word(start)?)?, tag(b"mdat", &data)?].concat())
}

fn tag(name: &[u8; 4], parts: &[&[u8]]) -> Result<Vec<u8>, RasterError> {
    let length = 8 + parts.iter().map(|part| part.len()).sum::<usize>();
    let mut out = Vec::with_capacity(length);
    out.extend(word(length)?.to_be_bytes());
    out.extend(name);
    parts.iter().for_each(|part| out.extend(*part));
    Ok(out)
}

fn words(all: &[u32]) -> Vec<u8> {
    all.iter().flat_map(|word| word.to_be_bytes()).collect()
}

fn word(count: usize) -> Result<u32, RasterError> {
    u32::try_from(count).map_err(|error| RasterError::Encode(error.to_string()))
}

fn half(count: usize) -> Result<[u8; 2], RasterError> {
    u16::try_from(count)
        .map(u16::to_be_bytes)
        .map_err(|error| RasterError::Encode(error.to_string()))
}
