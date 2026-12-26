# dekopon-provider-raster

A Dekopon provider. The `raster` command shrinks, crops and converts the pictures in a chat, makes GIFs of them, draws an SVG as a PNG, and turns a GIF into an MP4 for a chat that takes no GIF. Each command attaches a new picture and leaves the original alone. Nothing is sent: that takes a separately authorized `asset send`.

```sh
raster identify chat-asset:3
raster convert chat-asset:3 --resize 1600x1600
raster convert chat-asset:3 --crop 1500x900+8300+100
raster convert chat-asset:3 --format jpeg --max-bytes 1MB
raster convert chat-asset:3 --format png --width 1600        # an SVG
raster gif chat-asset:3 chat-asset:4 chat-asset:5 --delay 900 --max-bytes 5MB
raster gif chat-asset:3 --grid 3x3 --delay 120
raster convert chat-asset:3 --format mp4
```

The answer is one line that says what was made, and what was given up to make it fit:

```text
1465x916, 3 frames, 2.7 s, 4.75 MB, shrunk from 3200x2000 to fit 5.0 MB
```

## What it does

- Reads JPEG, PNG, WebP, GIF and SVG, up to 100 MiB and 48 Mi pixels (32 Mi with 16 bits a colour, or 24 Mi if some of it can be see-through), and a JPEG of up to 192 Mi. Writes JPEG, PNG, GIF and MP4, up to 8 MiB. Of an animated PNG or WebP it reads the first picture, and says so.
- `convert` crops first, then resizes to fit within the box. It keeps the shape and never enlarges. A photo comes out upright, and its other metadata, such as where it was taken, is dropped.
- A JPEG of over 48 Mi pixels, such as a phone's photo of 108 or 200 megapixels, is read at half its size, because all of it would not fit in memory. `--crop` still counts the pixels of the original, and the answer says what the copy was shrunk or cut from. A progressive or CMYK JPEG that large is refused, and `gif` takes the smaller copy.
- `convert` of an SVG draws it, at its own size or as wide as `--width` says, up to 48 Mi pixels. Every label comes out in one built-in font, Liberation Sans, which is as wide as Arial: no bold, no italics, and no letters it lacks, such as emoji or Chinese. Pictures inside the SVG as `data:` links are drawn. Links to files or the network are never opened: the answer says so, and stderr gives their number and the line of the first, never a link itself, which can hold a token. A mistake in the SVG is refused with its line and column. `identify` and `gif` take an SVG too, at its own size.
- `gif` puts one to five files on one canvas, in order, white where a picture doesn't fill it, at most 2000 pixels on the longer side. A GIF adds its own frames at its own speed, so a second command can add more pictures to the first GIF. Its files may have 1000 frames and 100 million pixels together, counting every frame. Hundreds of frames can come out smaller than asked, so that the call doesn't run out of fuel, and the answer says so.
- `gif --grid 3x3` cuts each picture into nine equal cells, left to right and then down, and each is a frame. Any grid of 2 to 25 cells works, if a cell has at least 16 pixels on each side. It trims 1% off each side of a cell, because image models often draw thin lines between them. A GIF is not cut.
- `convert` of a GIF gives a still: up to nine of its frames in a grid, left to right. It is a JPEG, or a PNG where the frames are see-through.
- `convert --format mp4` of a GIF gives a silent video, with every frame at its own speed: H.264 in the Constrained Baseline profile, without B-frames, and with the index before the data, which is what WhatsApp's documentation asks for. A chat plays a video once, so the loop is repeated until it lasts at least six seconds. Sides are even, so an odd one loses its last row or column, and the longer one is at most 2000 pixels. White goes behind see-through parts, unless `--background` says otherwise. The GIF may have 1000 frames and 100 million pixels, counting every frame; one that is too much work comes out smaller, and the answer says so.
- A result over 8 MiB, or over `--max-bytes`, gives up quality first (a JPEG's down to 70), and then size, until it fits.
- Every refusal says what to type next, where something can be typed.

## Authorization and limits

| Capability | Effect | Needs |
| --- | --- | --- |
| `raster.identify` | read-only | nothing beyond the picture it is passed |
| `raster.convert` | local-write | the asset `attach` grant |
| `raster.gif` | local-write | the asset `attach` grant |

The risk of all three is low. A repeated `convert`, or a repeated `gif` of one file, can be answered with the picture the first one made.

The largest pictures need 100 billion fuel, 512 MiB of memory and a 120-second timeout, which are above the broker's defaults. The host's isolation is mandatory: the pictures come from anyone.

## Building and testing

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows) cloned next to this repository:

```sh
../provider-workflows/build.sh                     # writes raster-provider.wasm
DEKOPON_PROVIDER_COMPONENT=$PWD/raster-provider.wasm cargo test --locked
```

`tests/component.rs` runs whole command lines on the built component under those three limits. The tests draw their own pictures.

Licensed under either of Apache-2.0 or MIT, at your option. The font in `fonts/` is Liberation Sans 2.1.5, unchanged, under the [SIL Open Font License 1.1](fonts/LiberationSans-LICENSE).
