//! Explore, category and search pages, and the app card they share.

use emporio_core::{App, Icon, flathub::Hit};
use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::{
    app::{CARD_H, Emporio, GAP, PAGE_PAD, Page},
    store::Load,
    theme::Theme,
    widgets,
};

/// What a card shows: an app from the catalog or a Flathub hit.
#[derive(Clone)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon: Option<Icon>,
    pub verified: bool,
}

impl From<&App> for Card {
    fn from(a: &App) -> Self {
        Card {
            id: a.id.clone(),
            name: a.name.clone(),
            summary: a.summary.clone(),
            icon: a.icon.clone(),
            verified: a.verified,
        }
    }
}

impl Card {
    /// Hits that are in the local catalog use its cached icon instead of downloading one.
    fn from_hit(hit: &Hit, catalog: &emporio_core::appstream::Catalog) -> Self {
        let icon = match catalog.get(&hit.id).and_then(|a| a.icon.clone()) {
            Some(local @ Icon::Local(_)) => Some(local),
            _ => hit.icon.clone().map(Icon::Remote),
        };
        Card {
            id: hit.id.clone(),
            name: hit.name.clone(),
            summary: hit.summary.clone(),
            icon,
            verified: hit.verified,
        }
    }
}

/// Display name of a freedesktop main category.
pub fn category_label(category: &str) -> &str {
    match category {
        "AudioVideo" => "Audio & Video",
        "Audio" => "Audio",
        "Video" => "Video",
        "Game" => "Games",
        "Network" => "Internet",
        "Utility" => "Utilities",
        other => other,
    }
}

impl Emporio {
    pub fn card(
        &mut self,
        id: impl Into<ElementId>,
        c: &Card,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = Theme::get(cx);
        let path = self.store.update(cx, |s, cx| s.icon(c.icon.as_ref(), cx));
        let app_id = c.id.clone();
        let hover = t.surface_2;
        let mut title = div().flex().items_center().gap(px(6.0)).child(
            div()
                .min_w_0()
                .truncate()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.fg)
                .child(c.name.clone()),
        );
        if c.verified {
            title = title.child(widgets::icon("verified", 14.0, t.accent));
        }
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .w(width)
            .h(px(CARD_H))
            .p_3()
            .rounded_lg()
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.open_app(&app_id, cx)))
            .child(widgets::app_icon(path, &c.name, 56.0, &t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(title)
                    .child(
                        div()
                            .text_xs()
                            .line_clamp(2)
                            .text_color(t.muted)
                            .child(c.summary.clone()),
                    ),
            )
    }

    /// A card-shaped placeholder while a section loads.
    fn skeleton(width: Pixels, t: &Theme) -> impl IntoElement {
        div()
            .flex_none()
            .w(width)
            .h(px(CARD_H))
            .rounded_lg()
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .opacity(0.5)
    }

    fn section(
        &mut self,
        ix: usize,
        cols: usize,
        width: Pixels,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let title = store.sections[ix].title;
        let cards: Option<Vec<Card>> = match &store.sections[ix].hits {
            Load::Loading => None,
            Load::Failed(_) => return None,
            Load::Ready(hits) => {
                let cards: Vec<Card> = hits
                    .iter()
                    .filter(|h| store.visible(&h.id))
                    .take(cols * 2)
                    .map(|h| Card::from_hit(h, &store.catalog))
                    .collect();
                if cards.is_empty() {
                    return None;
                }
                Some(cards)
            }
        };
        let body = match cards {
            None => div()
                .flex()
                .gap(px(GAP))
                .children((0..cols).map(|_| Self::skeleton(width, t)))
                .into_any_element(),
            Some(cards) => {
                let rows: Vec<AnyElement> = cards
                    .chunks(cols)
                    .enumerate()
                    .map(|(r, chunk)| {
                        div()
                            .flex()
                            .gap(px(GAP))
                            .children(chunk.iter().enumerate().map(|(i, c)| {
                                self.card(("explore", ix * 100 + r * cols + i), c, width, cx)
                            }))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .children(rows)
                    .into_any_element()
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(widgets::section_title(title, t))
                .child(body)
                .into_any_element(),
        )
    }

    pub fn render_explore(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (cols, width) = Self::columns(window);
        let store = self.store.read(cx);
        let all_failed = store
            .sections
            .iter()
            .all(|s| matches!(s.hits, Load::Failed(_)));
        let loading_catalog = store.catalog_loading;
        let categories = store.categories.clone();

        let mut chips = div().flex().flex_wrap().gap_2();
        for (ix, (name, count)) in categories.into_iter().enumerate() {
            let target = name.clone();
            chips =
                chips.child(
                    widgets::chip(
                        ("category", ix),
                        category_label(&name),
                        Some(count),
                        false,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.push(Page::Category(target.clone()), cx)
                    })),
                );
        }

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .px(px(PAGE_PAD))
            .pb(px(PAGE_PAD));
        if all_failed {
            body = body.child(widgets::note(
                "Flathub is unreachable. Showing your local catalog.",
                t,
            ));
        }
        if loading_catalog {
            body = body.child(widgets::note("Loading the local catalog…", t));
        } else {
            body = body.child(chips);
        }
        for ix in 0..4 {
            body = body.children(self.section(ix, cols, width, t, cx));
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header("Explore", Vec::new(), t, cx))
            .child(
                div()
                    .id("explore")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    pub fn render_category(
        &mut self,
        category: &str,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.read(cx);
        let cards: Vec<Card> = store
            .catalog
            .in_category(category)
            .into_iter()
            .filter(|a| store.visible(&a.id))
            .map(Card::from)
            .collect();
        let title = format!("{} · {} apps", category_label(category), cards.len());
        let list = self.grid_list("category-grid", cards, window, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(&title, Vec::new(), t, cx))
            .child(list)
            .into_any_element()
    }

    pub fn render_search(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let query = self.query(cx);
        let store = self.store.read(cx);
        let cards: Vec<Card> = store
            .catalog
            .search(&query, 200)
            .into_iter()
            .filter(|a| store.visible(&a.id))
            .map(Card::from)
            .collect();
        let title = format!("Results for “{query}”");
        let body = if cards.is_empty() {
            let message = if store.catalog_loading {
                "Loading the local catalog…"
            } else {
                "No apps match your search."
            };
            div()
                .px(px(PAGE_PAD))
                .child(widgets::note(message, t))
                .into_any_element()
        } else {
            self.grid_list("search-grid", cards, window, cx)
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(&title, Vec::new(), t, cx))
            .child(body)
            .into_any_element()
    }
}
