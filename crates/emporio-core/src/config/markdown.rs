//! The markdown subset of curated articles and section subtitles, parsed into plain blocks
//! a frontend can lay out. Raw HTML, math and footnotes are dropped, like in Bazaar.
//!
//! Image syntax with an `appstream://<id>` or `bazaar-hook://?id=…&title=…` destination is
//! an app tile row, see [`Block::Tiles`].

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

/// Inline text with its style.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    /// Link destination, if the span is (part of) a link.
    pub link: Option<String>,
}

/// An inline app tile.
#[derive(Clone, Debug, PartialEq)]
pub enum Tile {
    /// `appstream://<appid>`: a real app.
    App(String),
    /// `bazaar-hook://?id=&title=&subtitle=&icon=`: a tile not backed by an app. Bazaar runs
    /// an `article-app` hook when it is clicked; emporio shows it without an action.
    Fake {
        id: String,
        title: String,
        subtitle: String,
        icon: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    Quote(Vec<Block>),
    List {
        first: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Code {
        lang: Option<String>,
        text: String,
    },
    Rule,
    Table {
        head: Vec<Vec<Span>>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Image {
        alt: String,
        uri: String,
    },
    Tiles(Vec<Tile>),
}

/// Percent-decoding of a URI component (`%20` → space, `+` is kept).
pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = s.get(i + 1..i + 3)
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses an `appstream://` or `bazaar-hook://` destination; `None` for a plain image.
fn tiles(destination: &str) -> Option<Vec<Tile>> {
    let mut tiles = Vec::new();
    for part in destination.split(',') {
        if let Some(id) = part.strip_prefix("appstream://") {
            tiles.push(Tile::App(percent_decode(id.trim_end_matches('/'))));
        } else if let Some(query) = part.strip_prefix("bazaar-hook://") {
            let query = query.trim_start_matches('/').trim_start_matches('?');
            let mut tile = Tile::Fake {
                id: String::new(),
                title: String::new(),
                subtitle: String::new(),
                icon: None,
            };
            if let Tile::Fake {
                id,
                title,
                subtitle,
                icon,
            } = &mut tile
            {
                for pair in query.split('&') {
                    let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
                    let value = percent_decode(value);
                    match key {
                        "id" => *id = value,
                        "title" => *title = value,
                        "subtitle" => *subtitle = value,
                        "icon" => *icon = Some(value).filter(|v| !v.is_empty()),
                        _ => {}
                    }
                }
            }
            tiles.push(tile);
        }
    }
    (!tiles.is_empty()).then_some(tiles)
}

/// What an open container collects children into.
enum Frame {
    Quote(Vec<Block>),
    List {
        first: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Item(Vec<Block>),
}

/// Table cells of one row.
type Row = Vec<Vec<Span>>;

#[derive(Default)]
struct Builder {
    /// Finished top-level blocks.
    done: Vec<Block>,
    stack: Vec<Frame>,
    spans: Vec<Span>,
    bold: u32,
    italic: u32,
    strike: u32,
    links: Vec<String>,
    code: Option<(Option<String>, String)>,
    /// Alt text of the image being read.
    image: Option<(String, String)>,
    table: Option<(Row, Vec<Row>)>,
    row: Row,
    in_head: bool,
}

impl Builder {
    fn push_block(&mut self, block: Block) {
        match self.stack.last_mut() {
            Some(Frame::Quote(blocks) | Frame::Item(blocks)) => blocks.push(block),
            Some(Frame::List { .. }) | None => self.done.push(block),
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        if let Some((alt, _)) = &mut self.image {
            alt.push_str(text);
            return;
        }
        let span = Span {
            text: text.to_string(),
            bold: self.bold > 0,
            italic: self.italic > 0,
            code,
            strike: self.strike > 0,
            link: self.links.last().cloned(),
        };
        match self.spans.last_mut() {
            Some(last)
                if (last.bold, last.italic, last.code, last.strike, &last.link)
                    == (span.bold, span.italic, span.code, span.strike, &span.link) =>
            {
                last.text.push_str(text)
            }
            _ => self.spans.push(span),
        }
    }

    /// Flushes pending inline text as `make(spans)`, if any.
    fn flush(&mut self, make: impl FnOnce(Vec<Span>) -> Block) {
        if self.spans.is_empty() {
            return;
        }
        let spans = std::mem::take(&mut self.spans);
        self.push_block(make(spans));
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => match &mut self.code {
                Some((_, code)) => code.push_str(&t),
                None => self.text(&t, false),
            },
            Event::Code(t) => self.text(&t, true),
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.text("\n", false),
            Event::Rule => self.push_block(Block::Rule),
            Event::TaskListMarker(done) => self.text(if done { "☑ " } else { "☐ " }, false),
            Event::Html(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_) => {}
        }
    }

    fn start(&mut self, tag: Tag) {
        // Inline text of a tight list item precedes any block nested in it.
        if matches!(
            tag,
            Tag::List(_) | Tag::BlockQuote(_) | Tag::CodeBlock(_) | Tag::Table(_)
        ) {
            self.flush(Block::Paragraph);
        }
        match tag {
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => self.links.push(dest_url.into_string()),
            Tag::Image { dest_url, .. } => {
                // Text before the image stays its own paragraph.
                self.flush(Block::Paragraph);
                self.image = Some((String::new(), dest_url.into_string()));
            }
            Tag::CodeBlock(kind) => {
                let lang = match kind {
                    CodeBlockKind::Fenced(lang) => lang
                        .split_whitespace()
                        .next()
                        .filter(|l| !l.is_empty())
                        .map(str::to_string),
                    CodeBlockKind::Indented => None,
                };
                self.code = Some((lang, String::new()));
            }
            Tag::BlockQuote(_) => self.stack.push(Frame::Quote(Vec::new())),
            Tag::List(first) => self.stack.push(Frame::List {
                first,
                items: Vec::new(),
            }),
            Tag::Item => self.stack.push(Frame::Item(Vec::new())),
            Tag::Table(_) => self.table = Some((Vec::new(), Vec::new())),
            Tag::TableHead => {
                self.in_head = true;
                self.row.clear();
            }
            Tag::TableRow => self.row.clear(),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => {
                if let Some((alt, uri)) = self.image.take() {
                    self.push_block(match tiles(&uri) {
                        Some(tiles) => Block::Tiles(tiles),
                        None => Block::Image { alt, uri },
                    });
                }
            }
            TagEnd::Paragraph => self.flush(Block::Paragraph),
            TagEnd::Heading(level) => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                self.flush(|spans| Block::Heading { level, spans });
            }
            TagEnd::CodeBlock => {
                if let Some((lang, text)) = self.code.take() {
                    self.push_block(Block::Code {
                        lang,
                        text: text.trim_end_matches('\n').to_string(),
                    });
                }
            }
            TagEnd::BlockQuote(_) => {
                if let Some(Frame::Quote(blocks)) = self.stack.pop() {
                    self.push_block(Block::Quote(blocks));
                }
            }
            TagEnd::Item => {
                // Tight list items have no paragraph around their text.
                self.flush(Block::Paragraph);
                if let Some(Frame::Item(blocks)) = self.stack.pop()
                    && let Some(Frame::List { items, .. }) = self.stack.last_mut()
                {
                    items.push(blocks);
                }
            }
            TagEnd::List(_) => {
                if let Some(Frame::List { first, items }) = self.stack.pop() {
                    self.push_block(Block::List { first, items });
                }
            }
            TagEnd::TableCell => {
                let cell = std::mem::take(&mut self.spans);
                self.row.push(cell);
            }
            TagEnd::TableHead => {
                self.in_head = false;
                if let Some((head, _)) = &mut self.table {
                    *head = std::mem::take(&mut self.row);
                }
            }
            TagEnd::TableRow => {
                if let Some((_, rows)) = &mut self.table {
                    rows.push(std::mem::take(&mut self.row));
                }
            }
            TagEnd::Table => {
                if let Some((head, rows)) = self.table.take() {
                    self.push_block(Block::Table { head, rows });
                }
            }
            _ => {}
        }
    }
}

/// Parses markdown (CommonMark plus tables and strikethrough).
pub fn parse(source: &str) -> Vec<Block> {
    let mut builder = Builder::default();
    for event in Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    ) {
        builder.event(event);
    }
    builder.flush(Block::Paragraph);
    builder.done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(spans: &[Span]) -> String {
        spans.iter().map(|s| s.text.as_str()).collect()
    }

    #[test]
    fn inline_styles_and_links() {
        let blocks = parse(
            "Discover **apps** you'll *love*, `code` and [GNOME Calculator](appstream://org.gnome.Calculator).",
        );
        let [Block::Paragraph(spans)] = blocks.as_slice() else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            plain(spans),
            "Discover apps you'll love, code and GNOME Calculator."
        );
        assert!(spans.iter().any(|s| s.bold && s.text == "apps"));
        assert!(spans.iter().any(|s| s.italic && s.text == "love"));
        assert!(spans.iter().any(|s| s.code && s.text == "code"));
        let link = spans.iter().find(|s| s.link.is_some()).unwrap();
        assert_eq!(
            (link.text.as_str(), link.link.as_deref()),
            ("GNOME Calculator", Some("appstream://org.gnome.Calculator"))
        );
    }

    #[test]
    fn headings_lists_code_rules_quotes() {
        let md = "# Title\n\n- one\n- two\n\n3. three\n4. four\n\n```rust\nlet x = 1;\n```\n\n---\n\n> quoted\n";
        let blocks = parse(md);
        assert!(
            matches!(&blocks[0], Block::Heading { level: 1, spans } if plain(spans) == "Title")
        );
        let Block::List { first: None, items } = &blocks[1] else {
            panic!("{blocks:?}")
        };
        assert_eq!(items.len(), 2);
        assert!(matches!(&items[1][0], Block::Paragraph(s) if plain(s) == "two"));
        assert!(matches!(&blocks[2], Block::List { first: Some(3), items } if items.len() == 2));
        assert_eq!(
            blocks[3],
            Block::Code {
                lang: Some("rust".into()),
                text: "let x = 1;".into()
            }
        );
        assert_eq!(blocks[4], Block::Rule);
        assert!(
            matches!(&blocks[5], Block::Quote(inner) if matches!(&inner[0], Block::Paragraph(s) if plain(s) == "quoted"))
        );
    }

    #[test]
    fn tables() {
        let blocks = parse("| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n");
        let [Block::Table { head, rows }] = blocks.as_slice() else {
            panic!("{blocks:?}")
        };
        assert_eq!(
            head.iter().map(|c| plain(c)).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(plain(&rows[1][1]), "4");
    }

    #[test]
    fn images_and_app_tiles() {
        let md = "Before ![shot](https://example.com/a.png) after\n\n![](appstream://org.gnome.Calculator,bazaar-hook://?id=neovim&title=Neovim&subtitle=Vim-fork%20focused%20on%20extensibility&icon=https://example.com/nvim.png)\n";
        let blocks = parse(md);
        assert_eq!(blocks.len(), 4, "{blocks:?}");
        assert!(matches!(&blocks[0], Block::Paragraph(s) if plain(s) == "Before "));
        assert_eq!(
            blocks[1],
            Block::Image {
                alt: "shot".into(),
                uri: "https://example.com/a.png".into()
            }
        );
        assert!(matches!(&blocks[2], Block::Paragraph(s) if plain(s) == " after"));
        assert_eq!(
            blocks[3],
            Block::Tiles(vec![
                Tile::App("org.gnome.Calculator".into()),
                Tile::Fake {
                    id: "neovim".into(),
                    title: "Neovim".into(),
                    subtitle: "Vim-fork focused on extensibility".into(),
                    icon: Some("https://example.com/nvim.png".into()),
                },
            ])
        );
    }

    #[test]
    fn raw_html_is_dropped() {
        let blocks = parse("text <b>bold</b> end\n\n<div>x</div>\n");
        assert!(
            matches!(blocks.as_slice(), [Block::Paragraph(s)] if plain(s) == "text bold end"),
            "{blocks:?}"
        );
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("a%20b%2Cc+d%zz%4"), "a b,c+d%zz%4");
        assert_eq!(percent_decode("%C3%A9"), "é");
    }

    #[test]
    fn percent_decode_needs_two_hex_digits() {
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("%+f"), "%+f");
    }
}
