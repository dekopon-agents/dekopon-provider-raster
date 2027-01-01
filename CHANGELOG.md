# Changelog

## [Unreleased]

## [0.10.0] - 2027-01-01

- Ignore CSS comments when warning about SVG colour loss (#14)

## [0.9.0] - 2026-12-31

- Show how to check raster after installing by digest (#12)
- Show how to queue a PNG preview and offer the editable SVG in raster help (#13)

## [0.8.0] - 2026-12-30

- Guide operators from installing raster to a first resized photo (#11)

## [0.7.0] - 2026-12-29

- Report unused GIF delays and omitted SVG content in the saved answer (#10)

## [0.6.0] - 2026-12-26

- `raster gif` with more than five files prints two commands that keep the options it was given, such as `--delay` and `--grid`, and says how to keep the pictures as large as each other when the first GIF is shrunk.

## [0.5.0] - 2026-12-26

- `raster convert` makes a smaller copy, or cuts a part, of a JPEG of up to 200 megapixels, which it reads at half its size. `raster identify` reads one too.

## [0.4.0] - 2026-12-25

- `raster convert` draws an SVG, such as a chart, as a PNG. `--width` sets its size, its labels use one built-in font, and what it links to outside itself is left out, and stderr says how many links that is.

## [0.3.0] - 2026-12-25

- Release from main, without a pull request (#6)

## [0.2.0] - 2026-12-25

- `raster gif --grid 3x3` cuts one picture of nine frames into a GIF.
- `raster convert --format mp4` makes a silent video of a GIF, for a chat that takes no GIF. The loop is repeated for at least six seconds.
- The first page of help says what `raster` is for, what it can't read, and how to look at a GIF.

## [0.1.0] - 2026-12-23

- `raster identify` says a picture's format, size, bytes and frames, and whether it is see-through.
- `raster convert` crops, resizes and converts a picture, and gives a still of a GIF's frames.
- `raster gif` makes a looping GIF of one to five pictures or GIFs.
- Every result fits 8 MiB and `--max-bytes`, and the answer says what was given up for that.
