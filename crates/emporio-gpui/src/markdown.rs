//! Renders `emporio_core::config::markdown` blocks: article pages and section subtitles.

use std::path::Path;

use emporio_core::config::{
    curated::Location,
    markdown::{Block, Span, Tile},
};
use gpui::{
    AnyElement, Context, FontStyle, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ObjectFit, ParentElement, SharedString, StrikethroughStyle, Styled, StyledImage, StyledText,
    UnderlineStyle, div, img, px,
};

use crate::{
    app::Emporio,
    explore::Card,
    store::Load,
    theme::{FONT_MONO, FiguresExt, Theme, metric, text, weight},
    widgets,
};

const TILE_W: f32 = 300.0;

impl Emporio {
    /// Opens a link from curated content: `appstream://<id>` shows the app, `http(s)` and
    /// `mailto` links go to the desktop's URL handler, anything else is ignored: the text can
    /// come from a remote document.
    pub fn open_link(&mut self, url: &str, cx: &mut Context<Self>) {
        match url.strip_prefix("appstream://") {
            Some(id) => self.open_app(id.trim_end_matches('/'), cx),
            None => open_external(url, cx),
        }
    }

    /// Styled, clickable inline text. `next` numbers the text elements of one document.
    fn rich_text(
        &mut self,
        spans: &[Span],
        next: &mut usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut text = String::new();
        let mut highlights = Vec::new();
        let mut mono = Vec::new();
        let mut links = Vec::new();
        let mut urls = Vec::new();
        for span in spans.iter().filter(|s| !s.text.is_empty()) {
            let range = text.len()..text.len() + span.text.len();
            text.push_str(&span.text);
            let mut style = HighlightStyle::default();
            if span.bold {
                style.font_weight = Some(FontWeight::BOLD);
            }
            if span.italic {
                style.font_style = Some(FontStyle::Italic);
            }
            if span.strike {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.0),
                    color: None,
                });
            }
            if span.code {
                style.background_color = Some(t.surface_2.into());
                mono.push((range.clone(), SharedString::from(FONT_MONO)));
            }
            if let Some(url) = &span.link {
                style.color = Some(t.accent_fg.into());
                style.underline = Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: None,
                    wavy: false,
                });
                links.push(range.clone());
                urls.push(url.clone());
            }
            if style != HighlightStyle::default() {
                highlights.push((range, style));
            }
        }
        *next += 1;
        let styled = StyledText::new(text)
            .with_highlights(highlights)
            .with_font_family_overrides(mono);
        if links.is_empty() {
            return styled.into_any_element();
        }
        let this = cx.entity();
        InteractiveText::new(("md-text", *next), styled)
            .on_click(links, move |ix, _, cx| {
                let url = urls[ix].clone();
                this.update(cx, |this, cx| this.open_link(&url, cx));
            })
            .into_any_element()
    }

    fn tile(
        &mut self,
        tile: &Tile,
        next: &mut usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        *next += 1;
        match tile {
            Tile::App(id) => {
                if !self.store.read(cx).visible(id) {
                    return None;
                }
                match self.store.update(cx, |s, cx| s.curated_app(id, cx)) {
                    Load::Ready(app) => Some(
                        self.card(("md-tile", *next), &Card::from(&*app), px(TILE_W), cx)
                            .into_any_element(),
                    ),
                    Load::Loading => Some(
                        div()
                            .flex_none()
                            .w(px(TILE_W))
                            .h(px(crate::app::CARD_H))
                            .rounded(px(metric::RADIUS_MD))
                            .bg(t.surface)
                            .opacity(0.5)
                            .into_any_element(),
                    ),
                    Load::Failed(_) => None,
                }
            }
            Tile::Fake {
                title,
                subtitle,
                icon,
                ..
            } => {
                let path = icon
                    .as_ref()
                    .and_then(|url| self.store.update(cx, |s, cx| s.image(url, cx)));
                Some(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_3()
                        .w(px(TILE_W))
                        .h(px(crate::app::CARD_H))
                        .p_3()
                        .rounded(px(metric::RADIUS_MD))
                        .bg(t.surface)
                        .border_1()
                        .border_color(t.border_soft)
                        .child(widgets::app_icon(path, title, metric::ICON_MD, t))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(text::SM))
                                        .font_weight(weight::STRONG)
                                        .text_color(t.fg)
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(text::XS))
                                        .line_clamp(2)
                                        .text_color(t.muted)
                                        .child(subtitle.clone()),
                                ),
                        )
                        .into_any_element(),
                )
            }
        }
    }

    /// Lays out `blocks`; relative image paths are relative to the document `doc`, when it is
    /// known. `next` must be shared by all markdown shown on one page so element
    /// ids stay unique.
    pub fn markdown(
        &mut self,
        blocks: &[Block],
        doc: Option<&Location>,
        next: &mut usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut column = div()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(text::BASE))
            .line_height(gpui::relative(1.6))
            .text_color(t.fg_2);
        for block in blocks {
            column = column.child(self.markdown_block(block, doc, next, t, cx));
        }
        column.into_any_element()
    }

    fn markdown_block(
        &mut self,
        block: &Block,
        doc: Option<&Location>,
        next: &mut usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match block {
            Block::Heading { level, spans } => {
                let size = match level {
                    1 => text::XL,
                    2 => text::LG,
                    3 => text::MD,
                    _ => text::BASE,
                };
                let heading = div()
                    .pt_2()
                    .text_size(px(size))
                    .line_height(gpui::relative(1.25))
                    .font_weight(weight::STRONG)
                    .text_color(t.fg);
                heading
                    .child(self.rich_text(spans, next, t, cx))
                    .into_any_element()
            }
            Block::Paragraph(spans) => div()
                .child(self.rich_text(spans, next, t, cx))
                .into_any_element(),
            Block::Quote(inner) => div()
                .pl_3()
                .border_l_2()
                .border_color(t.border_strong)
                .text_color(t.muted)
                .child(self.markdown(inner, doc, next, t, cx))
                .into_any_element(),
            Block::List { first, items } => {
                let mut list = div().flex().flex_col().gap_1().pl_2();
                for (i, item) in items.iter().enumerate() {
                    let marker = match first {
                        Some(n) => format!("{}.", n + i as u64),
                        None => "•".to_string(),
                    };
                    list = list.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_none().text_color(t.muted).child(marker))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.markdown(item, doc, next, t, cx)),
                            ),
                    );
                }
                list.into_any_element()
            }
            Block::Code { text, .. } => div()
                .p_3()
                .rounded(px(metric::RADIUS_SM))
                .bg(t.surface)
                .border_1()
                .border_color(t.border_soft)
                .mono()
                .text_size(px(text::SM))
                .line_height(gpui::relative(1.5))
                .overflow_x_hidden()
                .child(text.clone())
                .into_any_element(),
            Block::Rule => div()
                .h(px(1.0))
                .w_full()
                .bg(t.border_soft)
                .into_any_element(),
            Block::Table { head, rows } => {
                let mut table = div()
                    .flex()
                    .flex_col()
                    .rounded(px(metric::RADIUS_SM))
                    .border_1()
                    .border_color(t.border)
                    .overflow_hidden();
                let all = std::iter::once((true, head)).chain(rows.iter().map(|r| (false, r)));
                for (is_head, row) in all {
                    let mut line = div().flex().border_b_1().border_color(t.border_soft);
                    if is_head {
                        line = line
                            .bg(t.surface_2)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg);
                    }
                    for cell in row {
                        line = line.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .px_3()
                                .py_2()
                                .child(self.rich_text(cell, next, t, cx)),
                        );
                    }
                    table = table.child(line);
                }
                table.into_any_element()
            }
            Block::Image { alt, uri } => {
                let location = resolve_image(uri, doc);
                match self
                    .store
                    .update(cx, |s, cx| s.location_image(&location, cx))
                {
                    Some(path) => div()
                        .child(
                            img(path)
                                .w_full()
                                .max_w(px(720.0))
                                .rounded(px(metric::RADIUS_MD))
                                .object_fit(ObjectFit::Contain),
                        )
                        .into_any_element(),
                    None => widgets::note(
                        if alt.is_empty() {
                            emporio_core::fl!("shell-loading-image")
                        } else {
                            alt.clone()
                        },
                        t,
                    )
                    .into_any_element(),
                }
            }
            Block::Tiles(tiles) => {
                let items: Vec<AnyElement> = tiles
                    .iter()
                    .filter_map(|tile| self.tile(tile, next, t, cx))
                    .collect();
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .children(items)
                    .into_any_element()
            }
        }
    }
}

/// Hands `url` to the desktop's URL handler if it is `http`, `https` or `mailto`; any other
/// scheme is dropped, since remote metadata (appstream, fwupd, os-release) supplies these.
pub(crate) fn open_external(url: &str, cx: &mut gpui::App) {
    if is_external_link(url) {
        cx.open_url(url);
    } else {
        log::warn!("ignoring a link that is not http, https or mailto: {url}");
    }
}

/// Whether the desktop may open `url`: `http`, `https` or `mailto`.
pub(crate) fn is_external_link(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "mailto"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
    })
}

/// Where the image `uri` of the document `doc` is: a relative path is next to the document,
/// whether that is a file or a URL.
fn resolve_image(uri: &str, doc: Option<&Location>) -> Location {
    match doc {
        Some(Location::Path(file)) => Location::parse(uri, file.parent().unwrap_or(Path::new(""))),
        Some(Location::Url(base)) if !uri.contains("://") => {
            let base = base.split(['?', '#']).next().unwrap_or(base);
            let origin_end = base.find("://").map_or(0, |at| {
                base[at + 3..]
                    .find('/')
                    .map_or(base.len(), |slash| at + 3 + slash)
            });
            if let Some(absolute) = uri.strip_prefix('/') {
                Location::Url(format!("{}/{absolute}", &base[..origin_end]))
            } else {
                let dir = base[origin_end..]
                    .rfind('/')
                    .map_or(origin_end, |slash| origin_end + slash);
                Location::Url(format!("{}/{uri}", &base[..dir]))
            }
        }
        _ => Location::parse(uri, Path::new("")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn only_web_and_mail_links_are_opened() {
        assert!(is_external_link("https://flathub.org/"));
        assert!(is_external_link("HTTP://example.org"));
        assert!(is_external_link("mailto:a@b.c"));
        assert!(!is_external_link("file:///etc/passwd"));
        assert!(!is_external_link("smb://host/share"));
        assert!(!is_external_link("javascript:alert(1)"));
        assert!(!is_external_link("relative/path"));
    }

    #[test]
    fn images_are_relative_to_their_document() {
        let file = Location::Path(PathBuf::from("/etc/emporio/curated/article.md"));
        assert!(matches!(
            resolve_image("img/a.png", Some(&file)),
            Location::Path(p) if p == Path::new("/etc/emporio/curated/img/a.png")
        ));
        assert!(matches!(
            resolve_image("/srv/a.png", Some(&file)),
            Location::Path(p) if p == Path::new("/srv/a.png")
        ));
        let url = Location::Url("https://example.org/news/post.md?v=2".into());
        assert!(matches!(
            resolve_image("img/a.png", Some(&url)),
            Location::Url(u) if u == "https://example.org/news/img/a.png"
        ));
        assert!(matches!(
            resolve_image("/a.png", Some(&url)),
            Location::Url(u) if u == "https://example.org/a.png"
        ));
        assert!(matches!(
            resolve_image("https://cdn.example/a.png", Some(&url)),
            Location::Url(u) if u == "https://cdn.example/a.png"
        ));
    }
}
