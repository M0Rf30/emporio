//! The Curated page: the distributor's rows (banners, sections, a featured carousel, article
//! lists) from `emporio_core::config::curated`, and article pages.

use std::sync::Arc;

use emporio_core::{
    App, RefKey,
    config::curated::{
        Align, Articles, Background, Banner, FeaturedCarousel, Fit, Image, ListType, Location, Row,
        Section,
    },
    transaction::Op,
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    Rgba, StatefulInteractiveElement, Styled, StyledImage, Window, div, img, linear_color_stop,
    linear_gradient, px, relative,
};

use crate::{
    app::{CARD_H, Emporio, GAP, PAGE_PAD, Page},
    explore::Card,
    store::Load,
    theme::{Theme, metric, text},
    widgets::{self, Kind, TagSize, TagState, Tone},
};

const BANNER_RADIUS: f32 = 14.0;
const CAROUSEL_H: f32 = 176.0;

fn rgba_of(c: emporio_core::config::curated::Color) -> Rgba {
    gpui::rgba(u32::from(c.r) << 24 | u32::from(c.g) << 16 | u32::from(c.b) << 8 | u32::from(c.a))
}

/// A banner color as a gpui fill: gradients use their first and last stop (gpui draws two).
fn fill(background: &Background) -> gpui::Background {
    match background {
        Background::Solid(c) => rgba_of(*c).into(),
        Background::LinearGradient { angle, stops } => {
            let (first, last) = (stops[0], stops[stops.len() - 1]);
            linear_gradient(
                *angle,
                linear_color_stop(rgba_of(first.color), first.position.unwrap_or(0.0)),
                linear_color_stop(rgba_of(last.color), last.position.unwrap_or(1.0)),
            )
        }
    }
}

impl Emporio {
    pub fn render_curated(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let dist = self.store.read(cx).dist.clone();
        let (cols, width) = Self::columns(window);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .px(px(PAGE_PAD))
            .pt(px(4.0))
            .pb(px(PAGE_PAD));
        let mut any = false;
        for (ix, row) in dist.curated.rows.iter().enumerate() {
            let element = match row {
                Row::Banner(b) => Some(self.curated_banner(ix, b, window, t, cx)),
                Row::Section(s) => self.curated_section(ix, s, cols, width, t, cx),
                Row::FeaturedCarousel(c) => self.curated_carousel(ix, c, t, cx),
                Row::Articles(a) => self.curated_articles(ix, a, width, t, cx),
            };
            any |= element.is_some();
            body = body.children(element);
        }
        if !any && dist.curated.errors.is_empty() {
            body = body.child(widgets::empty_state(
                "curated",
                &emporio_core::fl!("system-curated-empty"),
                &emporio_core::fl!("system-curated-empty-hint"),
                None,
                t,
            ));
        }
        let errors = dist.curated.errors.iter().map(|(path, error)| {
            widgets::banner(
                Tone::Warn,
                &emporio_core::fl!(
                    "system-curated-read-failed",
                    path = path.display().to_string()
                ),
                error,
                Vec::new(),
                PAGE_PAD,
                t,
            )
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(
                &emporio_core::fl!("system-curated-title"),
                Vec::new(),
                t,
                cx,
            ))
            .children(errors)
            .child(
                div()
                    .id("curated")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    /// Advances every auto-rotating carousel while the Curated page is on screen.
    pub fn rotate_carousels(&mut self, cx: &mut Context<Self>) {
        if *self.page() != Page::Curated {
            return;
        }
        let dist = self.store.read(cx).dist.clone();
        for (ix, row) in dist.curated.rows.iter().enumerate() {
            if matches!(row, Row::FeaturedCarousel(c) if !c.disable_auto_rotate) {
                *self.carousel.entry(ix).or_default() += 1;
            }
        }
        cx.notify();
    }

    fn image_box(
        &mut self,
        image: &Image,
        cx: &mut Context<Self>,
        t: &Theme,
    ) -> Option<AnyElement> {
        let location = image.pick(t.dark)?.clone();
        let path = self
            .store
            .update(cx, |s, cx| s.location_image(&location, cx))?;
        let fit = match image.fit {
            Fit::Fill => ObjectFit::Fill,
            Fit::Contain => ObjectFit::Contain,
            Fit::Cover => ObjectFit::Cover,
            // Smaller images are not scaled up; contain is the closest in a fixed box.
            Fit::ScaleDown => ObjectFit::Contain,
        };
        let holder = div().flex().size_full().overflow_hidden();
        let holder = match image.halign {
            Align::Start => holder.justify_start(),
            Align::End => holder.justify_end(),
            Align::Center | Align::Fill => holder.justify_center(),
        };
        // Cover and fill need the whole box; otherwise the image keeps its proportions at the box height.
        let stretch = matches!(image.fit, Fit::Cover | Fit::Fill) || image.halign == Align::Fill;
        let picture = if stretch {
            img(path).size_full()
        } else {
            img(path).h_full()
        };
        Some(holder.child(picture.object_fit(fit)).into_any_element())
    }

    fn curated_banner(
        &mut self,
        ix: usize,
        banner: &Banner,
        _window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let background = if t.dark {
            banner.dark_color.as_ref().or(banner.light_color.as_ref())
        } else {
            banner.light_color.as_ref().or(banner.dark_color.as_ref())
        };
        let mut el = div()
            .id(("banner", ix))
            .w_full()
            .h(px(banner.height as f32))
            .flex_none()
            .rounded(px(BANNER_RADIUS))
            .overflow_hidden();
        el = match background {
            Some(b) => el.bg(fill(b)),
            None => el.bg(t.surface).border_1().border_color(t.border),
        };
        let content = banner
            .image
            .as_ref()
            .and_then(|image| self.image_box(image, cx, t));
        el.children(content).into_any_element()
    }

    /// Resolves `ids` to apps, hiding blocked and unavailable ones. `None` entries are still loading.
    fn curated_apps(&mut self, ids: &[String], cx: &mut Context<Self>) -> Vec<Option<Arc<App>>> {
        let mut apps = Vec::new();
        for id in ids {
            if !self.store.read(cx).visible(id) {
                continue;
            }
            match self.store.update(cx, |s, cx| s.curated_app(id, cx)) {
                Load::Ready(app) => apps.push(Some(app)),
                Load::Loading => apps.push(None),
                Load::Failed(_) => {}
            }
        }
        apps
    }

    /// The tag of `app` for its state on this machine (Get, Open, Update, progress), with
    /// the action a click runs; `None` when the app cannot be installed from any remote.
    pub(crate) fn app_tag(
        &mut self,
        key: impl Into<gpui::ElementId>,
        app: &Arc<App>,
        size: TagSize,
        behind: Rgba,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        // A curated card stands for the app as a whole, whichever source it is in.
        let which = RefKey::any(&app.id);
        let state = store.tag_state(&which);
        let id = app.id.clone();
        match state {
            TagState::Get { .. } => {
                let op = store.install_op(&which)?;
                let title = emporio_core::fl!("system-curated-installing", name = app.name.clone());
                Some(
                    widgets::tag(key, state, size, behind, blocked, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.enqueue(op.clone(), title.clone(), cx)
                        }))
                        .into_any_element(),
                )
            }
            TagState::Open => {
                let scope = store.installed_app(&which)?.scope;
                Some(
                    widgets::tag(key, state, size, behind, blocked, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.launch(&id, scope, cx))
                        }))
                        .into_any_element(),
                )
            }
            TagState::Update { .. } => {
                let update = store.update_for(&which)?;
                let op = Op::update_ref(&id, &update.branch, update.scope);
                let title = emporio_core::fl!("system-curated-updating", name = app.name.clone());
                Some(
                    widgets::tag(key, state, size, behind, blocked, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.enqueue(op.clone(), title.clone(), cx)
                        }))
                        .into_any_element(),
                )
            }
            // A running, queued or failed job belongs to Activity.
            _ => Some(
                widgets::tag(key, state, size, behind, None, t)
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Queue, cx)))
                    .into_any_element(),
            ),
        }
    }

    /// A card with the primary action on its right.
    fn rich_card(
        &mut self,
        key: usize,
        app: &Arc<App>,
        width: gpui::Pixels,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let card = Card::from(&**app);
        let path = self
            .store
            .update(cx, |s, cx| s.icon(card.icon.as_ref(), cx));
        let id = app.id.clone();
        let hover = t.surface_2;
        let hint = self.store.read(cx).sources_hint(&app.id);
        let info = div()
            .id(("rich", key))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_app(&id, cx)))
            .child(widgets::app_icon(path, &card.name, 56.0, t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.fg)
                                    .child(card.name.clone()),
                            )
                            .children(hint.map(|hint| widgets::sources_label(hint, t))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .line_clamp(2)
                            .text_color(t.muted)
                            .child(card.summary.clone()),
                    ),
            );
        let info = widgets::focusable(info, t);
        div()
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
            .hover(move |s| s.bg(hover))
            .child(info)
            .children(self.app_tag(("tile-tag", key), app, TagSize::Sm, t.surface, t, cx))
            .into_any_element()
    }

    fn curated_section(
        &mut self,
        ix: usize,
        section: &Section,
        cols: usize,
        width: gpui::Pixels,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let apps = self.curated_apps(&section.app_ids, cx);
        if apps.is_empty() {
            return None;
        }
        let expanded = self.expanded.contains(&ix);
        let shown = if expanded {
            apps.len()
        } else {
            section.visible_count().min(apps.len())
        };
        let more = !expanded && !section.enable_bulk_install && apps.len() > shown;

        let mut bulk = None;
        if section.enable_bulk_install {
            let targets: Vec<Arc<App>> = apps.iter().take(shown).flatten().cloned().collect();
            let blocked = self.blocked(cx);
            bulk = Some(
                widgets::button(
                    ("bulk", ix),
                    &emporio_core::fl!("system-curated-install-all"),
                    Kind::Default,
                    blocked,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    for app in &targets {
                        let which = RefKey::any(&app.id);
                        let op = {
                            let s = this.store.read(cx);
                            match s.installed_app(&which) {
                                None => s.install_op(&which),
                                Some(_) => None,
                            }
                        };
                        if let Some(op) = op {
                            let title = emporio_core::fl!(
                                "system-curated-installing",
                                name = app.name.clone()
                            );
                            this.enqueue(op, title, cx);
                        }
                    }
                }))
                .into_any_element(),
            );
        }
        let mut column = div().flex().flex_col().gap_3();
        // Without a title the section is just its apps.
        if section.title.is_some() || section.enable_bulk_install {
            column = column.child(widgets::section_header(
                section.title.as_deref().unwrap_or(""),
                bulk,
                t,
            ));
        }
        if let Some(subtitle) = &section.subtitle {
            let blocks = emporio_core::config::markdown::parse(subtitle);
            let mut next = ix * 1000;
            column = column.child(
                div()
                    .text_sm()
                    .text_color(t.muted)
                    .child(self.markdown(&blocks, None, &mut next, t, cx)),
            );
        }

        let mut rows = div().flex().flex_col().gap(px(GAP));
        for (r, chunk) in apps[..shown].chunks(cols).enumerate() {
            let mut line = div().flex().gap(px(GAP));
            for (i, app) in chunk.iter().enumerate() {
                let key = ix * 1000 + r * cols + i;
                line = line.child(match app {
                    None => div()
                        .flex_none()
                        .child(widgets::skeleton(
                            ("sk-curated", key),
                            width,
                            CARD_H,
                            metric::RADIUS_MD,
                            t,
                        ))
                        .into_any_element(),
                    Some(app) if section.list_type == ListType::Rich => {
                        self.rich_card(key, app, width, t, cx)
                    }
                    Some(app) => self
                        .card(("curated-card", key), &Card::from(&**app), width, cx)
                        .into_any_element(),
                });
            }
            rows = rows.child(line);
        }
        column = column.child(rows);
        if more {
            let hidden: usize = apps.len() - shown;
            let label = emporio_core::fl!("system-curated-show-more", count = hidden);
            column = column.child(div().flex().child(
                widgets::chip(("more", ix), &label, None, false, t).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.expanded.insert(ix);
                        cx.notify();
                    },
                )),
            ));
        }
        Some(column.into_any_element())
    }

    fn curated_carousel(
        &mut self,
        ix: usize,
        carousel: &FeaturedCarousel,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let apps: Vec<Arc<App>> = self
            .curated_apps(&carousel.app_ids, cx)
            .into_iter()
            .flatten()
            .collect();
        if apps.is_empty() {
            return None;
        }
        let current = self.carousel.get(&ix).copied().unwrap_or(0) % apps.len();
        let app = &apps[current];
        let path = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));
        let id = app.id.clone();
        let hover = t.surface_2;
        let hint = self.store.read(cx).sources_hint(&app.id);
        let card = div()
            .id(("carousel", ix))
            .flex()
            .items_center()
            .gap_6()
            .w_full()
            .h(px(CAROUSEL_H))
            .px_6()
            .rounded(px(BANNER_RADIUS))
            .bg(linear_gradient(
                135.0,
                linear_color_stop(t.accent_tint, 0.0),
                linear_color_stop(t.surface, 1.0),
            ))
            .border_1()
            .border_color(t.border)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.open_app(&id, cx)))
            .child(widgets::app_icon(path, &app.name, 112.0, t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        div()
                            .text_size(gpui::rems(26.0 / text::REM))
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.fg)
                            .truncate()
                            .child(app.name.clone()),
                    )
                    .children(match (&app.developer, hint) {
                        (None, None) => None,
                        (developer, hint) => Some(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .text_color(t.muted)
                                .children(
                                    developer
                                        .clone()
                                        .map(|d| div().min_w_0().truncate().child(d)),
                                )
                                .children(hint.map(|hint| widgets::sources_label(hint, t))),
                        ),
                    })
                    .child(
                        div()
                            .pt_1()
                            .line_clamp(3)
                            .text_color(t.fg_2)
                            .child(app.summary.clone()),
                    ),
            );
        let mut column = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::focusable(card, t));
        if apps.len() > 1 {
            let dots = (0..apps.len()).map(|i| {
                widgets::focusable(
                    div()
                        .id(("dot", ix * 1000 + i))
                        .size(px(8.0))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(if i == current {
                            t.accent
                        } else {
                            t.control_edge
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.carousel.insert(ix, i);
                            cx.notify();
                        })),
                    t,
                )
            });
            column = column.child(div().flex().justify_center().gap_2().children(dots));
        }
        Some(column.into_any_element())
    }

    fn curated_articles(
        &mut self,
        ix: usize,
        articles: &Articles,
        width: gpui::Pixels,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The feed wins when it can be read; its own list is the fallback.
        let list: Arc<Vec<emporio_core::config::curated::Article>> = match &articles.feed {
            Some(feed) => match self.store.update(cx, |s, cx| s.feed(feed, cx)) {
                Load::Ready(list) => list,
                Load::Loading => return None,
                Load::Failed(_) => Arc::new(articles.list.clone()),
            },
            None => Arc::new(articles.list.clone()),
        };
        if list.is_empty() {
            return None;
        }
        let tile_w = f32::from(width).min(320.0);
        let image_h = tile_w / articles.aspect_ratio;
        let mut line = div().flex().flex_wrap().gap(px(GAP));
        for (i, article) in list.iter().enumerate() {
            let thumb = article
                .image
                .clone()
                .and_then(|loc| self.store.update(cx, |s, cx| s.location_image(&loc, cx)));
            let hover = t.surface_2;
            let mut tile =
                div()
                    .id(("article", ix * 1000 + i))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(tile_w))
                    .rounded_lg()
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border)
                    .overflow_hidden()
                    .child(
                        div().w_full().h(px(image_h)).bg(t.surface_2).children(
                            thumb.map(|p| img(p).size_full().object_fit(ObjectFit::Cover)),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .p_3()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.fg)
                                    .line_clamp(2)
                                    .child(article.title.clone()),
                            )
                            .children(
                                article
                                    .subtitle
                                    .clone()
                                    .map(|s| div().text_xs().text_color(t.muted).child(s)),
                            ),
                    );
            if let Some(uri) = article.uri.clone() {
                let title = article.title.clone();
                tile = widgets::focusable(
                    tile.cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.push(
                                Page::Article {
                                    title: title.clone(),
                                    uri: uri.clone(),
                                },
                                cx,
                            )
                        })),
                    t,
                );
            }
            line = line.child(tile);
        }
        Some(line.into_any_element())
    }

    pub fn render_article(
        &mut self,
        title: &str,
        uri: &Location,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = match self.store.update(cx, |s, cx| s.article(uri, cx)) {
            Load::Loading => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(widgets::skeleton("sk-article-h", relative(0.5), 20., 4., t))
                .child(widgets::skeleton("sk-article-1", relative(1.0), 12., 4., t))
                .child(widgets::skeleton("sk-article-2", relative(0.9), 12., 4., t))
                .child(widgets::skeleton("sk-article-3", relative(0.7), 12., 4., t))
                .into_any_element(),
            Load::Failed(e) => widgets::banner(
                Tone::Danger,
                &emporio_core::fl!("system-curated-article-failed"),
                &e,
                Vec::new(),
                16.0,
                t,
            )
            .rounded(px(metric::RADIUS_MD))
            .into_any_element(),
            Load::Ready(blocks) => {
                let mut next = 0;
                self.markdown(&blocks, Some(uri), &mut next, t, cx)
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(title, Vec::new(), t, cx))
            .child(
                div()
                    .id("article")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .max_w(px(760.0))
                            .px(px(PAGE_PAD))
                            .pb(px(40.0))
                            .child(body),
                    ),
            )
            .into_any_element()
    }
}
