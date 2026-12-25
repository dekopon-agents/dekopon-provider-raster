//! Draws an SVG with one built-in font, and with nothing from outside the file.
use crate::{RasterError, options::Size};
use image::RgbaImage;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{
        self, Font, FontData, FontKey, FontResolver, ImageHrefResolver, Options, Resolvers, Tree,
        roxmltree::{Document, Error as XmlError, ParsingOptions, TextPos},
    },
};
use std::num::NonZeroU32;

/// Liberation Sans. Its letters are as wide as those of Arial and Helvetica, which most charts are
/// laid out for.
const FONT: &[u8] = include_bytes!("../fonts/LiberationSans-Regular.ttf");
/// Elements within elements. Each level takes some of the call stack, and usvg's own limit of 1024
/// is more than a component has room for.
const MAX_DEPTH: u32 = 200;
/// Of the links that were skipped, enough to find them all in the file.
const NAMED_LINKS: usize = 3;
const NAMED_LETTERS: usize = 80;

/// The built-in font, whatever font a label asks for.
struct OneFont;

impl FontResolver for OneFont {
    fn select_font(&self, _: &Font) -> Option<FontKey> {
        Some(FontKey(0))
    }

    fn select_fallback(&self, _: char, _: &Font, _: &[FontKey]) -> Option<FontKey> {
        None
    }

    fn load(&self, _: FontKey) -> Option<FontData> {
        Some(FontData::new(FONT, 0))
    }
}

/// An SVG that was read and not yet drawn.
#[derive(Debug)]
pub(crate) struct Drawing {
    tree: Tree,
    outside: Vec<String>,
}

impl Drawing {
    pub(crate) fn read(source: &str, bytes: &[u8]) -> Result<Self, RasterError> {
        let mistake = |cause: String, at: TextPos| RasterError::SvgMistake {
            source: source.to_owned(),
            // The refusal names the place itself.
            cause: cause.replace(&format!(" at {at}"), ""),
            line: at.row,
            column: at.col,
        };
        let text = std::str::from_utf8(bytes).map_err(|error| {
            let read = String::from_utf8_lossy(&bytes[..error.valid_up_to()]);
            mistake("a letter that is not UTF-8".to_owned(), end_of(&read))
        })?;
        let options = ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(text, options).map_err(|error| {
            let at = match error {
                // These say they are at the start.
                XmlError::UnclosedRootNode
                | XmlError::UnexpectedEndOfStream
                | XmlError::NoRootNode => end_of(text.trim_end()),
                _ => error.pos(),
            };
            mistake(error.to_string(), at)
        })?;
        let resolvers = Resolvers {
            image_href: ImageHrefResolver {
                // The default one opens files.
                resolve_string: Box::new(|_, _, _| None),
                ..ImageHrefResolver::default()
            },
            font: &OneFont,
        };
        let options = Options {
            max_depth: MAX_DEPTH,
            ..Options::default()
        };
        let tree = Tree::from_xmltree(&document, &options, &resolvers).map_err(|error| {
            let cause = match &error {
                // The only limit left once the file is parsed.
                usvg::Error::ParsingFailed(XmlError::NodesLimitReached) => {
                    format!("its elements are more than {MAX_DEPTH} deep in one another")
                }
                usvg::Error::ParsingFailed(cause) => cause.to_string(),
                other => other.to_string(),
            };
            let root = document.root_element().range().start;
            mistake(cause, document.text_pos_at(root))
        })?;
        Ok(Self {
            tree,
            outside: outside(&document),
        })
    }

    /// Its own size, or the one with this width and the same shape.
    pub(crate) fn size(&self, width: Option<NonZeroU32>) -> Size {
        let own = self.tree.size();
        // A cast from a float stops at the largest u32.
        let side = |length: f32| (length.round() as u32).max(1);
        match width {
            None => Size::new(side(own.width()), side(own.height())),
            Some(width) => {
                let height = own.height() / own.width() * width.get() as f32;
                Size::new(width.get(), side(height))
            }
        }
    }

    /// `None` for a size no canvas can have.
    pub(crate) fn draw(&self, size: Size) -> Option<RgbaImage> {
        let own = self.tree.size();
        let scale = Transform::from_scale(
            size.width as f32 / own.width(),
            size.height as f32 / own.height(),
        );
        let mut canvas = Pixmap::new(size.width, size.height)?;
        resvg::render(&self.tree, scale, &mut canvas.as_mut());
        RgbaImage::from_raw(size.width, size.height, canvas.take_demultiplied())
    }

    /// Says which links were skipped, if there were any.
    pub(crate) fn skipped(&self, source: &str) -> Option<String> {
        if self.outside.is_empty() {
            return None;
        }
        let named = self.outside.iter().take(NAMED_LINKS).map(|link| {
            let short: String = link.chars().take(NAMED_LETTERS).collect();
            if short.len() < link.len() {
                format!("{short}...")
            } else {
                short
            }
        });
        let mut named = named.collect::<Vec<_>>().join(", ");
        if let more @ 1.. = self.outside.len().saturating_sub(NAMED_LINKS) {
            named += &format!(" and {more} more");
        }
        Some(format!(
            "{source} is drawn without what it links to, because raster opens nothing outside an SVG: {named}. A picture shows if it is inside the SVG, as a data: link"
        ))
    }
}

/// Whether the first element is an `svg`. What comes after it can still be wrong.
pub(crate) fn is_svg(bytes: &[u8]) -> bool {
    let mut rest = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    loop {
        rest = rest.trim_ascii_start();
        let end: &[u8] = if rest.starts_with(b"<?") {
            b"?>"
        } else if rest.starts_with(b"<!--") {
            b"-->"
        } else {
            break;
        };
        let Some(at) = rest.windows(end.len()).position(|part| part == end) else {
            return false;
        };
        rest = &rest[at + end.len()..];
    }
    let name = match rest.strip_prefix(b"<!DOCTYPE") {
        Some(doctype) => doctype.trim_ascii_start(),
        None => rest.strip_prefix(b"<").unwrap_or_default(),
    };
    let ends = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/' | b'[');
    let name = name.split(ends).next().unwrap_or_default();
    // It may have a prefix, as in `svg:svg`.
    name.rsplit(|byte| *byte == b':').next() == Some(b"svg")
}

/// What the file links to outside itself, once each: pictures, parts of other files, styles and
/// fonts.
fn outside(document: &Document) -> Vec<String> {
    let mut links: Vec<String> = Vec::new();
    for node in document.descendants() {
        // Nobody can click on a picture, so an `a` loses nothing.
        let shown = node.tag_name().name() != "a";
        let hrefs = node
            .attributes()
            .filter(|attribute| shown && attribute.name() == "href")
            .map(|attribute| attribute.value());
        let styled = node
            .parent()
            .filter(|parent| node.is_text() && parent.tag_name().name() == "style")
            .and_then(|_| node.text());
        let styles = node.attributes().map(|attribute| attribute.value());
        for link in hrefs.chain(styles.chain(styled).flat_map(style_links)) {
            let link = link.split_whitespace().collect::<Vec<_>>().join(" ");
            let inside = link.is_empty() || link.starts_with('#') || starts_data(&link);
            if !inside && !links.contains(&link) {
                links.push(link);
            }
        }
    }
    links
}

fn starts_data(link: &str) -> bool {
    link.get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

/// `url(...)`, and `@import` with only a name in quotes.
fn style_links(style: &str) -> impl Iterator<Item = &str> {
    let quotes = ['"', '\''];
    let urls = style
        .split("url(")
        .skip(1)
        .filter_map(|rest| rest.split(')').next())
        .map(move |url| url.trim().trim_matches(quotes));
    let imports = style
        .split("@import")
        .skip(1)
        .filter_map(move |rest| rest.trim_start().strip_prefix(quotes))
        .filter_map(move |rest| rest.split(quotes).next());
    urls.chain(imports)
}

/// The place just after a text, counted as an editor counts.
fn end_of(text: &str) -> TextPos {
    let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let last = text.rsplit('\n').next().unwrap_or_default();
    TextPos::new(
        count(text.split('\n').count()),
        count(last.chars().count() + 1),
    )
}
