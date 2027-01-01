use crate::{RasterError, options::Size};
use image::RgbaImage;
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{
        self, Font, FontData, FontKey, FontResolver, ImageHrefResolver, Options, Resolvers, Tree,
        roxmltree::{Attribute, Document, Error as XmlError, Node, ParsingOptions, TextPos},
    },
};
use std::{
    borrow::Cow,
    num::NonZeroU32,
    sync::atomic::{AtomicBool, Ordering},
};

// Liberation Sans. Its letters are as wide as those of Arial and Helvetica, which most charts are
// laid out for.
const FONT: &[u8] = include_bytes!("../fonts/LiberationSans-Regular.ttf");
// Elements within elements. Each level takes some of the call stack, and usvg's own limit of 1024
// is more than a component has room for.
const MAX_DEPTH: u32 = 200;

#[derive(Default)]
struct OneFont {
    missing_letters: AtomicBool,
}

impl FontResolver for OneFont {
    fn select_font(&self, _: &Font) -> Option<FontKey> {
        Some(FontKey(0))
    }

    fn select_fallback(&self, _: char, _: &Font, _: &[FontKey]) -> Option<FontKey> {
        // usvg stops looking after the first missing letter in a run of text.
        self.missing_letters.store(true, Ordering::Relaxed);
        None
    }

    fn load(&self, _: FontKey) -> Option<FontData> {
        Some(FontData::new(FONT, 0))
    }
}

#[derive(Debug)]
pub(crate) struct Drawing {
    tree: Tree,
    outside: Option<Outside>,
    pub(crate) missing_letters: bool,
    pub(crate) variable_paint: bool,
    pub(crate) foreign_object: bool,
}

impl Drawing {
    pub(crate) fn read(source: &str, bytes: &[u8]) -> Result<Self, RasterError> {
        let mistake = |cause: String, at: TextPos| RasterError::SvgMistake {
            source: source.to_owned(),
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
                XmlError::UnclosedRootNode
                | XmlError::UnexpectedEndOfStream
                | XmlError::NoRootNode => end_of(text.trim_end()),
                _ => error.pos(),
            };
            mistake(error.to_string(), at)
        })?;
        let font = OneFont::default();
        let resolvers = Resolvers {
            image_href: ImageHrefResolver {
                // The default one opens files.
                resolve_string: Box::new(|_, _, _| None),
                ..ImageHrefResolver::default()
            },
            font: &font,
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
            missing_letters: font.missing_letters.load(Ordering::Relaxed),
            variable_paint: document.descendants().any(uses_variable_paint),
            foreign_object: document
                .descendants()
                .any(|node| node.has_tag_name("foreignObject")),
        })
    }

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

    pub(crate) fn skipped(&self, source: &str) -> Option<String> {
        let Outside { links, line } = self.outside?;
        let links = match links {
            1 => format!("1 link, in the tag on line {line}"),
            links => format!("{links} links, the first in the tag on line {line}"),
        };
        Some(format!(
            "{source} is drawn without what it links to, because raster opens nothing outside an SVG: {links}. A picture shows if it is inside the SVG, as a data: link"
        ))
    }
}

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
            // The mistake is named better by the parser than by "not a picture".
            return rest.windows(4).any(|part| part == b"<svg");
        };
        rest = &rest[at + end.len()..];
    }
    let name = match rest.strip_prefix(b"<!DOCTYPE") {
        Some(doctype) => doctype.trim_ascii_start(),
        None => rest.strip_prefix(b"<").unwrap_or_default(),
    };
    let ends = |byte: &u8| byte.is_ascii_whitespace() || matches!(byte, b'>' | b'/' | b'[');
    let name = name.split(ends).next().unwrap_or_default();
    name.rsplit(|byte| *byte == b':').next() == Some(b"svg")
}

// What was left out because it is outside the file. A link can hold a password or a token, so
// nothing here has its text.
#[derive(Clone, Copy, Debug)]
struct Outside {
    links: usize,
    line: u32,
}

fn outside(document: &Document) -> Option<Outside> {
    let mut found: Option<Outside> = None;
    for node in document.descendants() {
        let (tag, links) = if let Some(style) = node.text().filter(|_| in_style(&node)) {
            (node.parent().unwrap_or(node), style_links(style))
        } else if node.pi().is_some_and(|pi| pi.target == "xml-stylesheet") {
            (node, 1)
        } else {
            (
                node,
                node.attributes().map(|own| links_of(&node, &own)).sum(),
            )
        };
        if links > 0 {
            let line = || document.text_pos_at(tag.range().start).row;
            found
                .get_or_insert_with(|| Outside {
                    links: 0,
                    line: line(),
                })
                .links += links;
        }
    }
    found
}

fn in_style(node: &Node) -> bool {
    let parent = node.parent().filter(|_| node.is_text());
    parent.is_some_and(|parent| parent.tag_name().name() == "style")
}

fn uses_variable_paint(node: Node) -> bool {
    if in_style(&node) {
        return node.text().is_some_and(style_uses_variable_paint);
    }
    node.attributes().any(|attribute| match attribute.name() {
        "style" => style_uses_variable_paint(attribute.value()),
        name => variable_paint(name, attribute.value()),
    })
}

fn style_uses_variable_paint(style: &str) -> bool {
    without_css_comments(style)
        .split(['{', '}', ';'])
        .filter_map(|declaration| declaration.split_once(':'))
        .any(|(name, value)| variable_paint(name.trim(), value))
}

fn variable_paint(name: &str, value: &str) -> bool {
    (name.eq_ignore_ascii_case("fill") || name.eq_ignore_ascii_case("stroke"))
        && without_css_comments(value)
            .as_bytes()
            .windows(4)
            .any(|part| part.eq_ignore_ascii_case(b"var("))
}

fn without_css_comments(mut css: &str) -> Cow<'_, str> {
    if !css.contains("/*") {
        return Cow::Borrowed(css);
    }
    let mut clean = String::with_capacity(css.len());
    while let Some((before, comment)) = css.split_once("/*") {
        clean.push_str(before);
        clean.push(' ');
        css = comment.split_once("*/").map_or("", |(_, after)| after);
    }
    clean.push_str(css);
    Cow::Owned(clean)
}

fn links_of(node: &Node, attribute: &Attribute) -> usize {
    if attribute.name() != "href" {
        return style_links(attribute.value());
    }
    // Nobody can click on a picture, so an `a` loses nothing.
    let shown = node.tag_name().name() != "a";
    usize::from(shown && is_outside(attribute.value()))
}

fn is_outside(link: &str) -> bool {
    let link = link.trim();
    let data = link
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"));
    !(link.is_empty() || link.starts_with('#') || data)
}

fn style_links(style: &str) -> usize {
    let quotes = ['"', '\''];
    let style = style.to_ascii_lowercase();
    let urls = style
        .split("url(")
        .skip(1)
        .filter_map(|rest| rest.split(')').next())
        .map(|url| url.trim().trim_matches(quotes));
    let imports = style
        .split("@import")
        .skip(1)
        .filter_map(|rest| rest.trim_start().strip_prefix(quotes))
        .filter_map(|rest| rest.split(quotes).next());
    urls.chain(imports).filter(|link| is_outside(link)).count()
}

fn end_of(text: &str) -> TextPos {
    let count = |count: usize| u32::try_from(count).unwrap_or(u32::MAX);
    let last = text.rsplit('\n').next().unwrap_or_default();
    TextPos::new(
        count(text.split('\n').count()),
        count(last.chars().count() + 1),
    )
}
