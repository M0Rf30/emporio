//! Explore, category, collection and search pages, and the app card they share.
//!
//! Explore reads top to bottom as: the hero (Flathub's app of the day and apps of the week),
//! Top charts (ranked list), Trending now (screenshot shelf), New and updated (compact
//! list) and the category tiles. Every app is shown with its tag, which acts on it.

use std::{ops::Range, rc::Rc, sync::Arc};

use emporio_core::{
    App, Block, Icon, RefKey,
    appstream::{BEST_MATCH, Catalog},
    config::Distribution,
    flathub::{Collection, Hit},
};
use gpui::{
    AnyElement, Context, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels, Rgba,
    ScrollHandle, ScrollStrategy, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledImage, UniformListScrollHandle, Window, div, img, point, prelude::FluentBuilder, px,
    uniform_list,
};

use crate::{
    app::{CARD_H, Emporio, Page},
    settings::UserPrefs,
    store::{Load, Store},
    theme::{FiguresExt, Theme, WidthClass, metric, space, text, weight},
    widgets::{self, Kind, TagSize, TagState, Tone},
};

/// Apps in the Top charts: two columns of four.
const CHART_ROWS: usize = 8;
/// Apps in the Trending shelf.
const SHELF_CARDS: usize = 12;
/// Apps in New and updated: two columns of four.
const NEW_ROWS: usize = 8;
/// Tiles of Browse by category before "All categories".
const TILES: usize = 7;
/// Results the search page lists.
const SEARCH_LIMIT: usize = 500;
/// Apps in the hero's pager.
const HERO_PICKS: usize = 5;
/// Rows of a skeleton list.
const SKELETON_ROWS: usize = 8;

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
    fn from_hit(hit: &Hit, store: &Store) -> Self {
        let local = store.catalog.get(&hit.id);
        let icon = match local.and_then(|a| a.icon.clone()) {
            Some(local @ Icon::Local(_)) => Some(local),
            _ => hit.icon.clone().map(Icon::Remote),
        };
        let name = if hit.name.is_empty() {
            local.map_or_else(|| hit.id.clone(), |a| a.name.clone())
        } else {
            hit.name.clone()
        };
        Card {
            id: hit.id.clone(),
            name,
            summary: hit.summary.clone(),
            icon,
            verified: hit.verified,
        }
    }
}

/// Display name of a freedesktop main category.
pub fn category_label(category: &str) -> String {
    match category {
        "AudioVideo" => emporio_core::fl!("explore-category-audio-video"),
        "Audio" => emporio_core::fl!("explore-category-audio"),
        "Video" => emporio_core::fl!("explore-category-video"),
        "Development" => emporio_core::fl!("explore-category-development"),
        "Education" => emporio_core::fl!("explore-category-education"),
        "Game" => emporio_core::fl!("explore-category-game"),
        "Graphics" => emporio_core::fl!("explore-category-graphics"),
        "Network" => emporio_core::fl!("explore-category-network"),
        "Office" => emporio_core::fl!("explore-category-office"),
        "Science" => emporio_core::fl!("explore-category-science"),
        "Settings" => emporio_core::fl!("explore-category-settings"),
        "System" => emporio_core::fl!("explore-category-system"),
        "Utility" => emporio_core::fl!("explore-category-utility"),
        other => other.to_string(),
    }
}

/// Title of a Flathub collection.
fn collection_title(collection: Collection) -> String {
    match collection {
        Collection::Popular => emporio_core::fl!("explore-top-charts"),
        Collection::Trending => emporio_core::fl!("explore-trending-now"),
        Collection::RecentlyUpdated => emporio_core::fl!("explore-new-updated"),
        _ => emporio_core::fl!("explore-apps"),
    }
}

fn category_icon(category: &str) -> &'static str {
    match category {
        "AudioVideo" | "Audio" | "Video" => "play",
        "Development" => "code",
        "Education" => "book",
        "Game" => "gamepad",
        "Graphics" => "image",
        "Network" => "globe",
        "Office" => "briefcase",
        "Science" => "activity",
        "Settings" => "sliders",
        "System" => "package",
        _ => "wrench",
    }
}

/// `1,025`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let sep = emporio_core::fl!("explore-thousands-sep");
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(&sep);
        }
        out.push(c);
    }
    out
}

/// `8.2k`, `1.2M`.
fn compact_count(n: u64) -> String {
    let trim = |s: String| {
        s.replace(".0", "")
            .replace('.', &emporio_core::fl!("explore-decimal-sep"))
    };
    if n >= 999_950 {
        trim(format!("{:.1}M", n as f64 / 1e6))
    } else if n >= 1000 {
        trim(format!("{:.1}k", n as f64 / 1e3))
    } else {
        n.to_string()
    }
}

/// `1,025 apps`.
fn apps_count(n: usize) -> String {
    emporio_core::fl!(
        "explore-apps-count",
        count = (n as i64),
        shown = thousands(n)
    )
}

/// `(year, month, day)` of a `YYYY-MM-DD` date.
fn ymd(date: &str) -> Option<(i32, usize, u32)> {
    let mut parts = date.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    (1..=12).contains(&month).then_some((year, month, day))
}

/// `2 Dec`, with the year when it is not `now`'s.
pub(crate) fn short_date(unix: i64, now: i64) -> Option<String> {
    let (year, month, day) = ymd(&widgets::date(unix))?;
    let (this_year, ..) = ymd(&widgets::date(now))?;
    Some(if year == this_year {
        emporio_core::fl!(
            "explore-date-short",
            day = day,
            month = emporio_core::fl!("explore-month-short", month = (month as i64))
        )
    } else {
        emporio_core::fl!(
            "explore-date-short-year",
            day = day,
            month = emporio_core::fl!("explore-month-short", month = (month as i64)),
            year = year
        )
    })
}

/// `9 December`.
fn long_day(date: &str) -> Option<String> {
    let (_, month, day) = ymd(date)?;
    Some(emporio_core::fl!(
        "explore-date-long",
        day = day,
        month = emporio_core::fl!("explore-month-long", month = (month as i64))
    ))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// What Explore remembers between frames.
#[derive(Default)]
pub struct ExploreState {
    /// Shown hero app, counted without bound; the pager takes it modulo its length.
    hero: usize,
    hero_hovered: bool,
    /// Whether the window had focus when it was last drawn: the hero only turns then.
    active: bool,
    shelf: ScrollHandle,
    all_categories: bool,
    /// What the catalog scans of the offline fallbacks found.
    newest: Newest,
    /// The search page's rows.
    search: Option<SearchCache>,
    search_scroll: UniformListScrollHandle,
    /// The category page's rows.
    category: Option<CategoryCache>,
}

impl ExploreState {
    /// The window gained or lost the focus.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }
}

/// What every cached list is built from: the catalog, the blocklist and the language of its
/// headings.
struct ListSource {
    catalog: Arc<Catalog>,
    dist: Arc<Distribution>,
    language: Option<String>,
}

impl ListSource {
    fn new(store: &Store, language: Option<&str>) -> Self {
        ListSource {
            catalog: store.catalog.clone(),
            dist: store.dist.clone(),
            language: language.map(str::to_string),
        }
    }

    fn is(&self, store: &Store, language: Option<&str>) -> bool {
        Arc::ptr_eq(&self.catalog, &store.catalog)
            && Arc::ptr_eq(&self.dist, &store.dist)
            && self.language.as_deref() == language
    }
}

/// The search rows of one query against one source and set of local apps; kept so that
/// repainting (the caret blinks, jobs progress) does not search again.
struct SearchCache {
    query: String,
    source: ListSource,
    local_rev: u64,
    /// How many apps `items` holds, its headings aside.
    total: usize,
    items: Rc<Vec<Item>>,
}

/// The rows of one category, for the same reason.
struct CategoryCache {
    category: String,
    source: ListSource,
    items: Rc<Vec<Item>>,
}

/// The newest releases of the catalog, found once per catalog, blocklist and day rather than
/// on every paint.
#[derive(Default)]
struct Newest {
    key: Option<(Arc<Catalog>, Arc<Distribution>, i64)>,
    /// The rows of New and updated while Flathub is unreachable.
    rows: Option<Vec<NewRow>>,
    /// The newest release with screenshots: the hero when Flathub said nothing.
    hero: Option<Option<String>>,
}

impl Newest {
    fn fresh(&mut self, store: &Store, now: i64) {
        let day = now.div_euclid(86_400);
        let current = self.key.as_ref().is_some_and(|(catalog, dist, d)| {
            Arc::ptr_eq(catalog, &store.catalog) && Arc::ptr_eq(dist, &store.dist) && *d == day
        });
        if !current {
            *self = Newest {
                key: Some((store.catalog.clone(), store.dist.clone(), day)),
                ..Newest::default()
            };
        }
    }

    /// The catalog's newest releases: what New and updated shows while Flathub is
    /// unreachable.
    fn rows(&mut self, store: &Store, n: usize, now: i64) -> Vec<NewRow> {
        self.fresh(store, now);
        self.rows
            .get_or_insert_with(|| {
                let mut apps: Vec<(i64, &App)> = store
                    .catalog
                    .apps()
                    .iter()
                    .filter(|a| store.visible(&a.id))
                    .filter_map(|a| Some((a.releases.first()?.timestamp?, a)))
                    .collect();
                apps.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
                apps.into_iter()
                    .take(n)
                    .map(|(_, app)| {
                        let (version, date) = latest_release(store, &app.id, now);
                        NewRow {
                            card: Card::from(app),
                            version,
                            date,
                        }
                    })
                    .collect()
            })
            .clone()
    }

    /// The id of the newest release the catalog has screenshots of.
    fn hero(&mut self, store: &Store, now: i64) -> Option<String> {
        self.fresh(store, now);
        self.hero
            .get_or_insert_with(|| {
                store
                    .catalog
                    .apps()
                    .iter()
                    .filter(|a| store.visible(&a.id) && !a.screenshots.is_empty())
                    .filter_map(|a| Some((a.releases.first()?.timestamp?, a)))
                    .max_by_key(|(ts, _)| *ts)
                    .map(|(_, app)| app.id.clone())
            })
            .clone()
    }
}

/// How a row of [`Emporio::app_row`] looks.
#[derive(Clone, Default)]
struct RowStyle {
    rank: Option<usize>,
    icon: f32,
    height: f32,
    summary: bool,
    version: Option<String>,
    date: Option<String>,
}

impl RowStyle {
    /// Icon 48, name and summary: charts, categories, search.
    fn app(rank: Option<usize>) -> Self {
        RowStyle {
            rank,
            icon: metric::ICON_MD,
            height: metric::H_ROW_APP,
            summary: true,
            ..Default::default()
        }
    }

    /// Icon 28, name, version and date: the densest list.
    fn compact(version: Option<String>, date: Option<String>) -> Self {
        RowStyle {
            icon: metric::ICON_XS,
            height: metric::H_ROW_COMPACT,
            version,
            date,
            ..Default::default()
        }
    }
}

/// One thing in a list that mixes group headings with apps.
enum Item {
    Heading(String),
    App(Card, Option<usize>),
}

/// A Trending card: the hit with what the catalog adds.
struct ShelfCard {
    card: Card,
    shot: Option<String>,
    category: Option<String>,
    installs: Option<u64>,
}

/// A New and updated row.
#[derive(Clone)]
struct NewRow {
    card: Card,
    version: Option<String>,
    date: Option<String>,
}

/// Splits `items` into `cols` columns, filling the first column first.
fn by_column<T>(items: Vec<T>, cols: usize) -> Vec<Vec<T>> {
    let per = items.len().div_ceil(cols.max(1)).max(1);
    let mut columns: Vec<Vec<T>> = Vec::new();
    let mut it = items.into_iter();
    for _ in 0..cols {
        columns.push(it.by_ref().take(per).collect());
    }
    columns
}

/// The hits of `collection` that may be offered, as cards.
fn collection_cards(store: &Store, collection: Collection) -> Load<Vec<(Card, Hit)>> {
    let Some(section) = store.sections.iter().find(|s| s.collection == collection) else {
        return Load::Failed(String::new());
    };
    match &section.hits {
        Load::Loading => Load::Loading,
        Load::Failed(e) => Load::Failed(e.clone()),
        Load::Ready(hits) => Load::Ready(
            hits.iter()
                .filter(|h| store.visible(&h.id))
                .map(|h| (Card::from_hit(h, store), h.clone()))
                .collect(),
        ),
    }
}

/// Latest release of a catalog app, as a version and a date.
fn latest_release(store: &Store, id: &str, now: i64) -> (Option<String>, Option<String>) {
    let Some(release) = store.known_app(id).and_then(|a| a.releases.first()) else {
        return (None, None);
    };
    (
        Some(release.version.clone()).filter(|v| !v.is_empty()),
        release.timestamp.and_then(|t| short_date(t, now)),
    )
}

impl Emporio {
    /// The tag of app `id`: its state on this machine, acting on it when pressed.
    #[allow(clippy::too_many_arguments)]
    fn id_tag(
        &mut self,
        key: impl Into<ElementId>,
        id: &str,
        size: TagSize,
        behind: Rgba,
        solid: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let which = RefKey::any(id);
        let (mut state, name, no_remote) = {
            let store = self.store.read(cx);
            // A card stands for the app as a whole, whichever source it is in.
            let state = store.tag_state(&which);
            (
                state,
                store.name_of(id),
                matches!(state, TagState::Get { .. }) && store.install_op(&which).is_none(),
            )
        };
        if let TagState::Get { solid: s } | TagState::Update { solid: s } = &mut state {
            *s = solid;
        }
        let running = matches!(
            state,
            TagState::Installing { .. } | TagState::Removing | TagState::Queued { .. }
        );
        let disabled = if running {
            None
        } else if let Some(reason) = self.blocked(cx) {
            Some(reason)
        } else if no_remote {
            Some(SharedString::from(emporio_core::fl!(
                "explore-flathub-missing"
            )))
        } else {
            None
        };
        let tag = widgets::tag(key, state, size, behind, disabled.clone(), t);
        if disabled.is_some() {
            return tag.into_any_element();
        }
        let tip = match state {
            TagState::Get { .. } => emporio_core::fl!("explore-tip-install", name = name),
            TagState::Open => emporio_core::fl!("explore-tip-open", name = name),
            TagState::Update { .. } => emporio_core::fl!("explore-tip-update", name = name),
            TagState::Failed => emporio_core::fl!("explore-tip-retry", name = name),
            _ => emporio_core::fl!("explore-tip-progress"),
        };
        widgets::with_tooltip(tag, tip)
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.store.update(cx, |s, cx| s.press_tag(&which, cx)) {
                    this.navigate(Page::Queue, cx);
                }
            }))
            .into_any_element()
    }

    /// A list row: icon first, then name and summary, the tag at the right edge.
    fn app_row(
        &mut self,
        group: &'static str,
        ix: usize,
        c: &Card,
        style: RowStyle,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = self.store.update(cx, |s, cx| s.icon(c.icon.as_ref(), cx));
        let app_id = c.id.clone();
        let hover = t.surface;
        let tip = if c.summary.is_empty() {
            c.name.clone()
        } else {
            format!("{} · {}", c.name, c.summary)
        };
        let hint = self.store.read(cx).sources_hint(&c.id);
        let title = widgets::app_title(
            &c.name,
            c.verified,
            hint,
            if style.summary {
                weight::STRONG
            } else {
                weight::MEDIUM
            },
            t,
        );
        let mut text_col = div()
            .id((ElementId::from((group, ix)), "text"))
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(title);
        if style.summary && !c.summary.is_empty() {
            text_col = text_col.child(
                div()
                    .truncate()
                    .text_size(text::SM)
                    .text_color(t.muted)
                    .child(c.summary.clone()),
            );
        }
        let mut row = div()
            .id((group, ix))
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .w_full()
            .h(px(style.height))
            .px_2()
            .rounded(px(metric::RADIUS_SM))
            .border_b_1()
            .border_color(t.border_soft)
            .cursor_pointer()
            .hover(move |s| s.bg(hover));
        if let Some(rank) = style.rank {
            row = row.child(
                div()
                    .flex_none()
                    .w(px(24.))
                    .text_size(text::MD)
                    .font_weight(weight::STRONG)
                    .text_color(t.meta)
                    .mono()
                    .child(rank.to_string()),
            );
        }
        row = row
            .child(widgets::app_icon(path, &c.name, style.icon, t))
            .child(widgets::with_tooltip(text_col, tip));
        if let Some(version) = style.version {
            row = row.child(
                div()
                    .flex_none()
                    .max_w(px(96.))
                    .truncate()
                    .text_size(text::XS)
                    .text_color(t.muted)
                    .mono()
                    .child(version),
            );
        }
        if let Some(date) = style.date {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(text::XS)
                    .text_color(t.meta)
                    .num()
                    .child(date),
            );
        }
        let tag = self.id_tag(
            (ElementId::from((group, ix)), "tag"),
            &c.id,
            TagSize::Sm,
            t.panel,
            false,
            t,
            cx,
        );
        widgets::focusable(row, t)
            .on_click(cx.listener(move |this, _, _, cx| this.open_app(&app_id, cx)))
            .child(tag)
            .into_any_element()
    }

    /// The card shared by the other pages (Curated, Bookmarks): icon, name, summary and tag.
    pub fn card(
        &mut self,
        id: impl Into<ElementId>,
        c: &Card,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let t = Theme::get(cx);
        let id: ElementId = id.into();
        let path = self.store.update(cx, |s, cx| s.icon(c.icon.as_ref(), cx));
        let app_id = c.id.clone();
        let hover = t.surface_2;
        let hint = self.store.read(cx).sources_hint(&c.id);
        let title = widgets::app_title(&c.name, c.verified, hint, weight::STRONG, &t);
        let tag = self.id_tag(
            (id.clone(), "tag"),
            &c.id,
            TagSize::Sm,
            t.surface,
            false,
            &t,
            cx,
        );
        widgets::focusable(
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .w(width)
                .h(px(CARD_H))
                .p_3()
                .rounded(px(metric::RADIUS_MD))
                .bg(t.surface)
                .border_1()
                .border_color(t.border_soft)
                .cursor_pointer()
                .hover(move |s| s.bg(hover)),
            &t,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.open_app(&app_id, cx)))
        .child(widgets::app_icon(path, &c.name, metric::ICON_LG, &t))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(title)
                .child(
                    div()
                        .text_size(text::SM)
                        .text_ellipsis()
                        .line_clamp(2)
                        .text_color(t.muted)
                        .child(c.summary.clone()),
                ),
        )
        .child(tag)
    }

    // ───────────────────────────── Explore ─────────────────────────────

    /// Advances the hero while Explore is on screen, the window has focus and the pointer is
    /// not on it.
    pub fn rotate_hero(&mut self, cx: &mut Context<Self>) {
        let on_explore = *self.page() == Page::Explore;
        let state = &mut self.explore;
        if on_explore && state.active && !state.hero_hovered {
            state.hero = state.hero.wrapping_add(1);
            cx.notify();
        }
    }

    /// "Couldn't reach Flathub", with Retry.
    fn offline_banner(&mut self, pad: f32, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let retry = widgets::button(
            "explore-retry",
            &emporio_core::fl!("explore-retry"),
            Kind::Default,
            None,
            t,
        )
        .on_click(
            cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.reload_explore(cx))),
        );
        widgets::banner(
            Tone::Warn,
            &emporio_core::fl!("explore-offline-title"),
            &emporio_core::fl!("explore-offline-body"),
            vec![retry.into_any_element()],
            pad,
            t,
        )
        .into_any_element()
    }

    pub fn render_explore(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let pad = class.page_pad();
        let offline = self
            .store
            .read(cx)
            .sections
            .iter()
            .any(|s| matches!(s.hits, Load::Failed(_)));

        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(space::S6))
            .w_full()
            .max_w(px(metric::CONTENT_MAX + 2. * pad))
            .px(px(pad))
            .pt(px(space::S4))
            .pb(px(pad));
        body = body.children(self.explore_hero(class, t, cx));
        body = body.children(self.explore_charts(class, t, cx));
        body = body.children(self.explore_shelf(class, pad, t, cx));
        body = body.children(self.explore_new(class, t, cx));
        body = body.children(self.explore_tiles(class, t, cx));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(offline.then(|| self.offline_banner(pad, t, cx)))
            .child(
                div()
                    .id("explore")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().flex().justify_center().child(body)),
            )
            .into_any_element()
    }

    /// The hero's skeleton: the card, title lines and a tag-shaped block.
    fn hero_skeleton(class: WidthClass, t: &Theme) -> AnyElement {
        let stacked = class != WidthClass::Expanded;
        let text = div()
            .flex()
            .flex_col()
            .gap(px(space::S3))
            .p(px(space::S6))
            .when(!stacked, |d| d.w(px(400.)).flex_none())
            .child(widgets::skeleton("hero-sk-over", px(160.), 12., 4., t))
            .child(widgets::skeleton("hero-sk-name", px(240.), 36., 6., t))
            .child(widgets::skeleton("hero-sk-sum", px(300.), 14., 4., t))
            .child(widgets::skeleton("hero-sk-d1", px(320.), 10., 4., t))
            .child(widgets::skeleton("hero-sk-d2", px(280.), 10., 4., t))
            .child(widgets::skeleton_tag(
                "hero-sk-tag",
                TagSize::Lg,
                t.surface,
                t,
            ));
        let media = div().flex_1().min_w_0().h_full().bg(t.art);
        let root = div()
            .flex()
            .w_full()
            .h(px(hero_height(class)))
            .rounded(px(metric::RADIUS_LG))
            .overflow_hidden()
            .bg(t.surface);
        if stacked {
            root.flex_col()
                .child(media.h(px(hero_media_height(class))).flex_none())
                .child(text)
                .into_any_element()
        } else {
            root.child(text).child(media).into_any_element()
        }
    }

    /// The hero: Flathub's app of the day and apps of the week, one at a time; else the first
    /// trending app with a screenshot.
    fn explore_hero(
        &mut self,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (ids, day, date, loading, kicker) = {
            let store = self.store.read(cx);
            let mut kicker: Option<String> = None;
            let (mut ids, day, date): (Vec<String>, Option<String>, String) = match &store.picks {
                Load::Ready(picks) => (
                    picks
                        .ids()
                        .into_iter()
                        .filter(|id| store.visible(id))
                        .take(HERO_PICKS)
                        .map(str::to_string)
                        .collect(),
                    picks.day.clone(),
                    picks.date.clone(),
                ),
                _ => (Vec::new(), None, String::new()),
            };
            let loading = matches!(store.picks, Load::Loading);
            if ids.is_empty() && !loading {
                // The first trending (else popular) app the catalog has a screenshot for.
                let fallback = [Collection::Trending, Collection::Popular]
                    .into_iter()
                    .filter_map(|c| match collection_cards(store, c) {
                        Load::Ready(cards) => Some(cards),
                        _ => None,
                    })
                    .flatten()
                    .find(|(card, _)| {
                        store
                            .known_app(&card.id)
                            .is_some_and(|a| !a.screenshots.is_empty())
                    });
                if let Some((card, _)) = fallback {
                    ids.push(card.id);
                    kicker = Some(emporio_core::fl!("explore-trending-now"));
                } else if !store
                    .sections
                    .iter()
                    .any(|s| matches!(s.hits, Load::Loading))
                {
                    // Flathub said nothing: the newest release the catalog has screenshots of.
                    if let Some(id) = self.explore.newest.hero(store, now()) {
                        ids.push(id);
                        kicker = Some(emporio_core::fl!("explore-latest-release"));
                    }
                }
            }
            let sections_loading = store
                .sections
                .iter()
                .any(|s| matches!(s.hits, Load::Loading));
            let waiting = loading || (sections_loading && ids.is_empty());
            (ids, day, date, waiting, kicker)
        };

        let mut apps: Vec<Arc<App>> = Vec::new();
        let mut waiting = loading;
        for id in &ids {
            match self.store.update(cx, |s, cx| s.curated_app(id, cx)) {
                Load::Ready(app) => apps.push(app),
                Load::Loading => waiting = true,
                Load::Failed(_) => {}
            }
        }
        if apps.is_empty() {
            return waiting.then(|| Self::hero_skeleton(class, t));
        }
        let n = apps.len();
        let ix = self.explore.hero % n;
        let app = apps[ix].clone();

        let overline = if let Some(kicker) = kicker {
            kicker
        } else if day.as_deref() == Some(app.id.as_str()) {
            match long_day(&date) {
                Some(day) => emporio_core::fl!("explore-app-of-day-dated", day = day),
                None => emporio_core::fl!("explore-app-of-day"),
            }
        } else {
            emporio_core::fl!("explore-app-of-week")
        };

        // Where it comes from and what it costs in disk, when Flathub says so.
        let size = match self.store.update(cx, |s, cx| s.app_info(&app, cx)) {
            Some(Load::Ready(info)) => info.download_size,
            _ => None,
        };
        let facts = [app.license.clone(), size.map(widgets::bytes)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");

        let stacked = class != WidthClass::Expanded;
        let compact = class == WidthClass::Compact;

        // The screenshot, or the icon on the placeholder.
        let shot = app.screenshots.first().map(|s| s.full.clone());
        let shot_path = shot.and_then(|url| self.store.update(cx, |s, cx| s.image(&url, cx)));
        let media = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .min_w_0()
            .bg(t.art)
            .overflow_hidden();
        let media = match shot_path {
            Some(path) => media.child(
                img(path)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .when(stacked, |i| i.rounded_t(px(metric::RADIUS_LG)))
                    .when(!stacked, |i| {
                        i.rounded_tr(px(metric::RADIUS_LG))
                            .rounded_br(px(metric::RADIUS_LG))
                    }),
            ),
            None => {
                let icon = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));
                media.child(widgets::app_icon(icon, &app.name, 128., t))
            }
        };
        let media = if stacked {
            media.w_full().flex_none().h(px(hero_media_height(class)))
        } else {
            media.flex_1().h_full()
        };

        // The text panel.
        let name_size = if app.name.chars().count() > 14 {
            text::XXL
        } else {
            text::XXXL
        };
        let mut top = div()
            .flex()
            .flex_col()
            .gap(px(space::S2))
            .min_w_0()
            .child(
                div()
                    .text_size(text::XS)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.muted)
                    .child(overline),
            )
            .child(
                div()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_size(if compact { text::XL } else { name_size })
                    .font_weight(weight::BOLD)
                    .text_color(t.fg)
                    .child(app.name.clone()),
            );
        if !app.summary.is_empty() {
            top = top.child(
                div()
                    .text_ellipsis()
                    .line_clamp(2)
                    .text_size(text::MD)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.fg)
                    .child(app.summary.clone()),
            );
        }
        let blurb = app.description.iter().find_map(|b| match b {
            Block::Paragraph(p) if !p.is_empty() => Some(p.clone()),
            _ => None,
        });
        if let (Some(blurb), false) = (blurb, compact) {
            top = top.child(
                div()
                    .pt(px(space::S1))
                    .w_full()
                    .text_ellipsis()
                    .line_clamp(3)
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .child(blurb),
            );
        }

        let tag = self.id_tag("hero-tag", &app.id, TagSize::Lg, t.surface, true, t, cx);
        let mut info = div().flex().flex_col().min_w_0().text_size(text::XS);
        if !facts.is_empty() {
            info = info.child(div().truncate().text_color(t.muted).child(facts));
        }
        if let Some(developer) = &app.developer {
            info = info.child(
                div()
                    .truncate()
                    .text_color(t.muted)
                    .child(developer.clone()),
            );
        }
        if let Some(hint) = self.store.read(cx).sources_hint(&app.id) {
            info = info.child(div().truncate().text_color(t.muted).child(hint));
        }
        let mut bottom = div()
            .flex()
            .flex_col()
            .gap(px(space::S4))
            .child(div().flex().items_center().gap_3().child(tag).child(info));
        if n > 1 {
            let mut pager = div().flex().items_center().gap(px(4.));
            for i in 0..n {
                pager = pager.child(
                    div()
                        .id(("hero-mark", i))
                        .flex()
                        .items_center()
                        .h(px(16.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.explore.hero = i;
                            cx.notify();
                        }))
                        .child(div().w(px(16.)).h(px(3.)).rounded_full().bg(if i == ix {
                            t.fg
                        } else {
                            t.surface_3
                        })),
                );
            }
            bottom = bottom.child(pager);
        }
        let panel = div()
            .flex()
            .flex_col()
            .justify_between()
            .gap(px(space::S4))
            .p(px(if compact { space::S4 } else { space::S6 }))
            .child(top)
            .child(bottom);
        let panel = if stacked {
            panel.w_full().flex_1().min_h_0()
        } else {
            panel.w(px(400.)).flex_none().h_full()
        };

        let mut root = div()
            .id("hero")
            .relative()
            .flex()
            .flex_none()
            .w_full()
            .rounded(px(metric::RADIUS_LG))
            .overflow_hidden()
            .bg(t.surface)
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.explore.hero_hovered = *hovered;
                cx.notify();
            }));
        root = if stacked {
            root.flex_col()
                .min_h(px(hero_height(class)))
                .child(media)
                .child(panel)
        } else {
            root.h(px(hero_height(class))).child(panel).child(media)
        };
        if n > 1 {
            let arrow = |id: &'static str, icon: &'static str, step: usize| {
                widgets::focusable(
                    div()
                        .id(id)
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(metric::H_CONTROL))
                        .rounded_full()
                        .bg(t.media_ctrl)
                        .cursor_pointer()
                        .child(widgets::icon(icon, 16., t.media_ctrl_fg)),
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.explore.hero = (ix + step) % n;
                    cx.notify();
                }))
            };
            root = root.child(
                div()
                    .absolute()
                    .right(px(space::S4))
                    .top(px(if stacked {
                        hero_media_height(class) - 32. - space::S4
                    } else {
                        hero_height(class) - 32. - space::S4
                    }))
                    .flex()
                    .gap_2()
                    .child(arrow("hero-prev", "chevron-left", n - 1))
                    .child(arrow("hero-next", "chevron-right", 1)),
            );
        }
        Some(root.into_any_element())
    }

    /// A section title with its "See all" link to the whole collection.
    fn section_head(
        &mut self,
        title: &str,
        collection: Collection,
        leading: Vec<AnyElement>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let see_all = widgets::see_all(("see-all", collection as usize), t).on_click(
            cx.listener(move |this, _, _, cx| this.push(Page::Collection(collection), cx)),
        );
        let trailing = div()
            .flex()
            .items_center()
            .gap_1()
            .children(leading)
            .child(see_all)
            .into_any_element();
        widgets::section_header(title, Some(trailing), t).into_any_element()
    }

    /// Top charts: a ranked list in two columns.
    fn explore_charts(
        &mut self,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let cards = match collection_cards(self.store.read(cx), Collection::Popular) {
            Load::Failed(_) => return None,
            Load::Loading => None,
            Load::Ready(cards) if cards.is_empty() => return None,
            Load::Ready(cards) => Some(cards),
        };
        let cols = if class == WidthClass::Expanded { 2 } else { 1 };
        let mut columns = div().flex().gap(px(space::S6));
        match cards {
            None => {
                let rows: Vec<usize> = (0..CHART_ROWS).collect();
                for col in by_column(rows, cols) {
                    columns = columns.child(
                        div().flex().flex_col().flex_1().min_w_0().children(
                            col.into_iter()
                                .map(|ix| widgets::skeleton_row(ix, t.panel, t)),
                        ),
                    );
                }
            }
            Some(cards) => {
                let ranked: Vec<(usize, Card)> = cards
                    .into_iter()
                    .take(CHART_ROWS)
                    .enumerate()
                    .map(|(i, (card, _))| (i, card))
                    .collect();
                for col in by_column(ranked, cols) {
                    let rows: Vec<AnyElement> = col
                        .iter()
                        .map(|(i, card)| {
                            self.app_row("chart", *i, card, RowStyle::app(Some(i + 1)), t, cx)
                        })
                        .collect();
                    columns =
                        columns.child(div().flex().flex_col().flex_1().min_w_0().children(rows));
                }
            }
        }
        let head = self.section_head(
            &collection_title(Collection::Popular),
            Collection::Popular,
            Vec::new(),
            t,
            cx,
        );
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S4))
                .child(head)
                .child(columns)
                .into_any_element(),
        )
    }

    /// Trending now: a horizontal shelf of screenshot cards, bleeding to the window edge.
    fn explore_shelf(
        &mut self,
        class: WidthClass,
        pad: f32,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card_w = if class == WidthClass::Compact {
            160.
        } else {
            metric::W_SHELF_CARD
        };
        let media_h = (card_w * 9. / 16.).round();
        let now = now();
        let cards: Option<Vec<ShelfCard>> = {
            let store = self.store.read(cx);
            match collection_cards(store, Collection::Trending) {
                Load::Failed(_) => return None,
                Load::Loading => None,
                Load::Ready(cards) if cards.is_empty() => return None,
                Load::Ready(cards) => Some(
                    cards
                        .into_iter()
                        .take(SHELF_CARDS)
                        .map(|(card, hit)| {
                            let app = store.catalog.get(&card.id);
                            ShelfCard {
                                shot: app
                                    .and_then(|a| a.screenshots.first())
                                    .map(|s| s.thumbnail.clone().unwrap_or_else(|| s.full.clone())),
                                category: app.and_then(|a| {
                                    a.categories
                                        .iter()
                                        .find(|c| store.categories.iter().any(|(n, _)| n == *c))
                                        .map(|c| category_label(c).to_string())
                                }),
                                installs: hit.installs_last_month,
                                card,
                            }
                        })
                        .collect(),
                ),
            }
        };
        let _ = now;

        let mut shelf = div()
            .id("shelf")
            .flex()
            .gap(px(space::S3))
            .pr(px(pad))
            .overflow_x_scroll()
            .track_scroll(&self.explore.shelf);
        match cards {
            None => {
                for i in 0..4usize {
                    shelf = shelf.child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .w(px(card_w))
                            .rounded(px(metric::RADIUS_MD))
                            .overflow_hidden()
                            .bg(t.surface)
                            .child(widgets::skeleton(
                                ("shelf-sk-media", i),
                                px(card_w),
                                media_h,
                                0.,
                                t,
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S3))
                                    .p_3()
                                    .child(widgets::skeleton(
                                        ("shelf-sk-name", i),
                                        px(card_w * 0.6),
                                        12.,
                                        4.,
                                        t,
                                    ))
                                    .child(widgets::skeleton(
                                        ("shelf-sk-cat", i),
                                        px(card_w * 0.35),
                                        10.,
                                        4.,
                                        t,
                                    ))
                                    .child(widgets::skeleton_tag(
                                        ("shelf-sk-tag", i),
                                        TagSize::Sm,
                                        t.surface,
                                        t,
                                    )),
                            ),
                    );
                }
            }
            Some(cards) => {
                for (i, c) in cards.into_iter().enumerate() {
                    shelf = shelf.child(self.shelf_card(i, c, card_w, media_h, t, cx));
                }
            }
        }

        let handle = self.explore.shelf.clone();
        let step = (card_w + space::S3) * 2.;
        let scroll = |id: &'static str, icon: &'static str, tip: String, dir: f32| {
            let handle = handle.clone();
            widgets::icon_button(id, icon, &tip, None, t).on_click(cx.listener(
                move |_, _, _, cx| {
                    let offset = handle.offset();
                    let max = f32::from(handle.max_offset().x);
                    let x = (f32::from(offset.x) + dir * step).clamp(-max, 0.);
                    handle.set_offset(point(px(x), offset.y));
                    cx.notify();
                },
            ))
        };
        let arrows = vec![
            scroll(
                "shelf-prev",
                "chevron-left",
                emporio_core::fl!("explore-scroll-left"),
                1.,
            )
            .into_any_element(),
            scroll(
                "shelf-next",
                "chevron-right",
                emporio_core::fl!("explore-scroll-right"),
                -1.,
            )
            .into_any_element(),
        ];
        let head = self.section_head(
            &collection_title(Collection::Trending),
            Collection::Trending,
            arrows,
            t,
            cx,
        );
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S4))
                .child(head)
                // The cards run on to the window's edge, which says there are more.
                .child(div().mr(px(-pad)).child(shelf))
                .into_any_element(),
        )
    }

    fn shelf_card(
        &mut self,
        ix: usize,
        c: ShelfCard,
        width: f32,
        media_h: f32,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = c.card.id.clone();
        let icon = self
            .store
            .update(cx, |s, cx| s.icon(c.card.icon.as_ref(), cx));
        let shot = c
            .shot
            .and_then(|url| self.store.update(cx, |s, cx| s.image(&url, cx)));
        let media = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(width))
            .h(px(media_h))
            .bg(t.art);
        let media = match shot {
            Some(path) => media.child(
                img(path)
                    .size_full()
                    .object_fit(gpui::ObjectFit::Cover)
                    .rounded_t(px(metric::RADIUS_MD)),
            ),
            None => media.child(widgets::app_icon(
                icon.clone(),
                &c.card.name,
                metric::ICON_LG,
                t,
            )),
        };
        let title = widgets::app_title(&c.card.name, c.card.verified, None, weight::STRONG, t);
        let mut names = div().flex().flex_col().flex_1().min_w_0().child(title);
        // The hint shares the category's line: a card's height stays the same with or without it.
        let hint = self.store.read(cx).sources_hint(&id);
        if c.category.is_some() || hint.is_some() {
            let separated = c.category.is_some();
            names = names.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1))
                    .text_size(text::XS)
                    .text_color(t.muted)
                    .children(
                        c.category
                            .map(|category| div().min_w_0().truncate().child(category)),
                    )
                    .children(hint.map(|hint| {
                        widgets::sources_label(
                            if separated {
                                format!("· {hint}")
                            } else {
                                hint
                            },
                            t,
                        )
                    })),
            );
        }
        let tag = self.id_tag(("shelf-tag", ix), &id, TagSize::Sm, t.surface, false, t, cx);
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(text::XS)
                    .text_color(t.meta)
                    .num()
                    .child(
                        c.installs
                            .map(|n| {
                                emporio_core::fl!(
                                    "explore-installs-month",
                                    count = compact_count(n)
                                )
                            })
                            .unwrap_or_default(),
                    ),
            )
            .child(tag);
        let hover = t.surface_2;
        widgets::focusable(
            div()
                .id(("shelf-card", ix))
                .flex()
                .flex_col()
                .flex_none()
                .w(px(width))
                .rounded(px(metric::RADIUS_MD))
                .overflow_hidden()
                .bg(t.surface)
                .cursor_pointer()
                .hover(move |s| s.bg(hover)),
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| this.open_app(&id, cx)))
        .child(media)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S3))
                .p_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(widgets::app_icon(
                            icon,
                            &c.card.name,
                            metric::ICON_XS + 4.,
                            t,
                        ))
                        .child(names),
                )
                .child(footer),
        )
        .into_any_element()
    }

    /// New and updated: a dense list with version and date. While Flathub is unreachable
    /// it lists the catalog's newest releases instead.
    fn explore_new(
        &mut self,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let now = now();
        let (rows, offline): (Option<Vec<NewRow>>, bool) = {
            let store = self.store.read(cx);
            match collection_cards(store, Collection::RecentlyUpdated) {
                Load::Loading => (None, false),
                Load::Failed(_) => (Some(self.explore.newest.rows(store, NEW_ROWS, now)), true),
                Load::Ready(cards) => (
                    Some(
                        cards
                            .into_iter()
                            .take(NEW_ROWS)
                            .map(|(card, _)| {
                                let (version, date) = latest_release(store, &card.id, now);
                                NewRow {
                                    card,
                                    version,
                                    date,
                                }
                            })
                            .collect(),
                    ),
                    false,
                ),
            }
        };
        if rows.as_ref().is_some_and(Vec::is_empty) {
            return None;
        }
        let cols = if class == WidthClass::Compact { 1 } else { 2 };
        let mut columns = div().flex().gap(px(space::S6));
        match rows {
            None => {
                let rows: Vec<usize> = (0..NEW_ROWS).collect();
                for col in by_column(rows, cols) {
                    columns = columns.child(
                        div().flex().flex_col().flex_1().min_w_0().children(
                            col.into_iter()
                                .map(|ix| widgets::skeleton_row(100 + ix, t.panel, t)),
                        ),
                    );
                }
            }
            Some(rows) => {
                let indexed: Vec<(usize, NewRow)> = rows.into_iter().enumerate().collect();
                for col in by_column(indexed, cols) {
                    let built: Vec<AnyElement> = col
                        .into_iter()
                        .map(|(i, r)| {
                            self.app_row(
                                "new",
                                i,
                                &r.card,
                                RowStyle::compact(r.version, r.date),
                                t,
                                cx,
                            )
                        })
                        .collect();
                    columns =
                        columns.child(div().flex().flex_col().flex_1().min_w_0().children(built));
                }
            }
        }
        let head = if offline {
            widgets::section_header(&collection_title(Collection::RecentlyUpdated), None, t)
                .into_any_element()
        } else {
            self.section_head(
                &collection_title(Collection::RecentlyUpdated),
                Collection::RecentlyUpdated,
                Vec::new(),
                t,
                cx,
            )
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S4))
                .child(head)
                .child(columns)
                .into_any_element(),
        )
    }

    /// Browse by category: tiles, the last one opening the rest.
    fn explore_tiles(
        &mut self,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (categories, loading) = {
            let store = self.store.read(cx);
            (store.categories.clone(), store.catalog_loading)
        };
        let cols = match class {
            WidthClass::Expanded => 4,
            WidthClass::Medium => 3,
            WidthClass::Compact => 2,
        };
        if !loading && categories.is_empty() {
            return None;
        }
        let mut tiles: Vec<AnyElement> = Vec::new();
        if loading {
            for i in 0..cols * 2 {
                tiles.push(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(widgets::skeleton(
                            ("tile-sk", i),
                            gpui::relative(1.),
                            72.,
                            metric::RADIUS_MD,
                            t,
                        ))
                        .into_any_element(),
                );
            }
        } else {
            let expanded = self.explore.all_categories;
            let total = categories.len();
            let shown = if expanded || total <= TILES + 1 {
                total
            } else {
                TILES
            };
            for (ix, (name, count)) in categories.into_iter().take(shown).enumerate() {
                let target = name.clone();
                tiles.push(
                    tile(
                        ("category", ix),
                        category_icon(&name),
                        category_label(&name).to_string(),
                        apps_count(count),
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.push(Page::Category(target.clone()), cx)
                    }))
                    .into_any_element(),
                );
            }
            if total > TILES + 1 {
                let (label, sub) = if expanded {
                    (emporio_core::fl!("explore-fewer-categories"), String::new())
                } else {
                    (
                        emporio_core::fl!("explore-all-categories"),
                        emporio_core::fl!("explore-categories-count", count = (total as i64)),
                    )
                };
                tiles.push(
                    tile("category-all", "grid", label, sub, t)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.explore.all_categories = !this.explore.all_categories;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }
        let mut grid = div().flex().flex_col().gap(px(space::S3));
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            let mut row = div().flex().gap(px(space::S3));
            let mut filled = 0;
            for tile in tiles.by_ref().take(cols) {
                row = row.child(div().flex_1().min_w_0().child(tile));
                filled += 1;
            }
            // Short last row: keep the tile width of the rows above.
            for _ in filled..cols {
                row = row.child(div().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(space::S4))
                .child(widgets::section_header(
                    &emporio_core::fl!("explore-browse-by-category"),
                    None,
                    t,
                ))
                .child(grid)
                .into_any_element(),
        )
    }

    // ───────────────────────────── list pages ─────────────────────────────

    /// The title row of a list page: the title and what it counts.
    fn list_title(&self, title: &str, count: Option<String>, pad: f32, t: &Theme) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_baseline()
            .gap_3()
            .h(px(metric::H_TOPBAR + 8.))
            .pt(px(space::S4))
            .px(px(pad))
            .w_full()
            .max_w(px(metric::CONTENT_MAX + 2. * pad))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(text::XL)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(title.to_string()),
            )
            .children(count.map(|count| {
                div()
                    .flex_none()
                    .text_size(text::BASE)
                    .text_color(t.muted)
                    .num()
                    .child(count)
            }))
            .into_any_element()
    }

    /// A page of a title and a scrolling list, centred at the content's maximum width.
    fn list_page(title: AnyElement, banner: Option<AnyElement>, body: AnyElement) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(banner)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .child(title)
                    .child(body),
            )
            .into_any_element()
    }

    /// A virtualised list of fixed-height rows.
    fn rows_list(
        &mut self,
        id: &'static str,
        items: Rc<Vec<Item>>,
        pad: f32,
        scroll: Option<UniformListScrollHandle>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = items.len();
        let mut list = uniform_list(
            id,
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let t = Theme::get(cx);
                range
                    .map(|ix| match &items[ix] {
                        Item::Heading(label) => heading(label.clone(), &t).into_any_element(),
                        Item::App(card, rank) => {
                            this.app_row(id, ix, card, RowStyle::app(*rank), &t, cx)
                        }
                    })
                    .collect()
            }),
        )
        .flex_1()
        .size_full();
        if let Some(scroll) = &scroll {
            list = list.track_scroll(scroll);
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .max_w(px(metric::CONTENT_MAX + 2. * pad))
            .px(px(pad))
            .child(list)
            .into_any_element()
    }

    /// Placeholder rows while a list loads.
    fn skeleton_rows(pad: f32, t: &Theme) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .w_full()
            .max_w(px(metric::CONTENT_MAX + 2. * pad))
            .px(px(pad))
            .children((0..SKELETON_ROWS + 2).map(|ix| widgets::skeleton_row(ix, t.panel, t)))
            .into_any_element()
    }

    pub fn render_category(
        &mut self,
        category: &str,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pad = WidthClass::of(window).page_pad();
        let (items, loading) = {
            let store = self.store.read(cx);
            let language = cx.global::<UserPrefs>().0.language.as_deref();
            let cached = self
                .explore
                .category
                .take()
                .filter(|c| c.category == category && c.source.is(store, language));
            let cached = self.explore.category.insert(cached.unwrap_or_else(|| {
                CategoryCache {
                    category: category.to_string(),
                    source: ListSource::new(store, language),
                    items: Rc::new(
                        store
                            .catalog
                            .in_category(category)
                            .into_iter()
                            .filter(|a| store.visible(&a.id))
                            .map(|a| Item::App(Card::from(a), None))
                            .collect(),
                    ),
                }
            }));
            (cached.items.clone(), store.catalog_loading)
        };
        let title = self.list_title(
            &category_label(category),
            (!loading).then(|| apps_count(items.len())),
            pad,
            t,
        );
        let body = if loading {
            Self::skeleton_rows(pad, t)
        } else if items.is_empty() {
            widgets::empty_state(
                "grid",
                &emporio_core::fl!("explore-category-empty-title"),
                &emporio_core::fl!("explore-category-empty-body"),
                Some(self.explore_button(
                    "category-back",
                    &emporio_core::fl!("explore-browse-categories"),
                    t,
                    cx,
                )),
                t,
            )
            .into_any_element()
        } else {
            self.rows_list("category", items, pad, None, cx)
        };
        Self::list_page(title, None, body)
    }

    /// A default button that goes back to Explore.
    fn explore_button(
        &mut self,
        id: &'static str,
        label: &str,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        widgets::button(id, label, Kind::Default, None, t)
            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Explore, cx)))
            .into_any_element()
    }

    /// "See all" of an Explore shelf: every app Flathub returned for the collection.
    pub fn render_collection(
        &mut self,
        collection: Collection,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pad = WidthClass::of(window).page_pad();
        let (title, cards) = {
            let store = self.store.read(cx);
            (
                collection_title(collection),
                collection_cards(store, collection),
            )
        };
        let ranked = collection == Collection::Popular;
        match cards {
            Load::Loading => {
                let title = self.list_title(&title, None, pad, t);
                Self::list_page(title, None, Self::skeleton_rows(pad, t))
            }
            Load::Failed(_) => {
                let title = self.list_title(&title, None, pad, t);
                let retry =
                    widgets::button(
                        "collection-retry",
                        &emporio_core::fl!("explore-retry"),
                        Kind::Default,
                        None,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.reload_explore(cx))
                    }))
                    .into_any_element();
                let body = widgets::empty_state(
                    "globe",
                    &emporio_core::fl!("explore-collection-offline-title"),
                    &emporio_core::fl!("explore-collection-offline-body"),
                    Some(retry),
                    t,
                )
                .into_any_element();
                Self::list_page(title, None, body)
            }
            Load::Ready(cards) => {
                let title = self.list_title(&title, Some(apps_count(cards.len())), pad, t);
                let items: Vec<Item> = cards
                    .into_iter()
                    .enumerate()
                    .map(|(i, (card, _))| Item::App(card, ranked.then_some(i + 1)))
                    .collect();
                let body = if items.is_empty() {
                    widgets::empty_state(
                        "grid",
                        &emporio_core::fl!("explore-collection-empty-title"),
                        &emporio_core::fl!("explore-collection-empty-body"),
                        Some(self.explore_button(
                            "collection-back",
                            &emporio_core::fl!("explore-back-to-explore"),
                            t,
                            cx,
                        )),
                        t,
                    )
                    .into_any_element()
                } else {
                    self.rows_list("collection", Rc::new(items), pad, None, cx)
                };
                Self::list_page(title, None, body)
            }
        }
    }

    /// The best match among the results shown for the current query.
    pub fn top_search_hit(&self, cx: &gpui::App) -> Option<String> {
        let query = self.query(cx);
        self.explore
            .search
            .as_ref()
            .filter(|c| c.query == query)
            .and_then(|c| {
                c.items.iter().find_map(|item| match item {
                    Item::App(card, _) => Some(card.id.clone()),
                    Item::Heading(_) => None,
                })
            })
    }

    pub fn render_search(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pad = WidthClass::of(window).page_pad();
        let query = self.query(cx);
        let (items, total, loading) = {
            let store = self.store.read(cx);
            let language = cx.global::<UserPrefs>().0.language.as_deref();
            let current = self.explore.search.as_ref().is_some_and(|c| {
                c.query == query && c.source.is(store, language) && c.local_rev == store.lists_rev
            });
            if !current {
                // A new query starts at its best match; a refresh leaves the list alone.
                if self
                    .explore
                    .search
                    .as_ref()
                    .is_none_or(|c| c.query != query)
                {
                    self.explore
                        .search_scroll
                        .scroll_to_item(0, ScrollStrategy::Top);
                }
                let hits: Vec<(u32, Card)> = store
                    .search(&query, SEARCH_LIMIT)
                    .into_iter()
                    .filter(|(_, a)| store.visible(&a.id))
                    .map(|(score, a)| (score, Card::from(a)))
                    .collect();
                self.explore.search = Some(SearchCache {
                    query: query.clone(),
                    source: ListSource::new(store, language),
                    local_rev: store.lists_rev,
                    total: hits.len(),
                    items: Rc::new(search_items(hits)),
                });
            }
            let cached = self.explore.search.as_ref().expect("filled just above");
            (cached.items.clone(), cached.total, store.catalog_loading)
        };
        let title = emporio_core::fl!("explore-results-for", query = query.clone());
        if total == 0 {
            let count = (!loading).then(|| apps_count(0));
            let title = self.list_title(&title, count, pad, t);
            let body = if loading {
                Self::skeleton_rows(pad, t)
            } else {
                let clear = self.explore_button(
                    "search-explore",
                    &emporio_core::fl!("explore-browse-categories"),
                    t,
                    cx,
                );
                widgets::empty_state(
                    "search",
                    &emporio_core::fl!("explore-no-match-title", query = query),
                    &emporio_core::fl!("explore-no-match-body"),
                    Some(clear),
                    t,
                )
                .into_any_element()
            };
            return Self::list_page(title, None, body);
        }
        let count = if total >= SEARCH_LIMIT {
            emporio_core::fl!("explore-apps-count-more", shown = thousands(SEARCH_LIMIT))
        } else {
            apps_count(total)
        };
        let title = self.list_title(&title, Some(count), pad, t);
        let scroll = Some(self.explore.search_scroll.clone());
        let list = self.rows_list("search", items, pad, scroll, cx);
        Self::list_page(title, None, list)
    }
}

/// The search rows: the best matches under their own heading, when others follow them.
fn search_items(hits: Vec<(u32, Card)>) -> Vec<Item> {
    let total = hits.len();
    let best = hits.iter().take_while(|(s, _)| *s >= BEST_MATCH).count();
    // The groups only mean something when both exist.
    let grouped = best > 0 && best < total;
    let mut items: Vec<Item> = Vec::with_capacity(total + 2);
    for (i, (_, card)) in hits.into_iter().enumerate() {
        if grouped && i == 0 {
            items.push(Item::Heading(emporio_core::fl!("explore-best-match")));
        }
        if grouped && i == best {
            items.push(Item::Heading(emporio_core::fl!("explore-apps")));
        }
        items.push(Item::App(card, None));
    }
    items
}

/// A heading between groups of a list, in a row of the list's height.
fn heading(label: String, t: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .items_end()
        .w_full()
        .h(px(metric::H_ROW_APP))
        .px_2()
        .pb(px(space::S2))
        .text_size(text::XS)
        .font_weight(weight::STRONG)
        .text_color(t.muted)
        .child(label)
}

/// A category tile: icon in a square, name, count, chevron.
fn tile(
    id: impl Into<ElementId>,
    icon: &'static str,
    title: String,
    sub: String,
    t: &Theme,
) -> Stateful<gpui::Div> {
    let hover = t.border_strong;
    let mut names = div().flex().flex_col().flex_1().min_w_0().child(
        div()
            .truncate()
            .text_size(text::BASE)
            .font_weight(weight::STRONG)
            .text_color(t.fg)
            .child(title),
    );
    if !sub.is_empty() {
        names = names.child(
            div()
                .truncate()
                .text_size(text::XS)
                .text_color(t.muted)
                .num()
                .child(sub),
        );
    }
    widgets::focusable(
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_3()
            .h(px(72.))
            .px_4()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_soft)
            .cursor_pointer()
            .hover(move |s| s.border_color(hover)),
        t,
    )
    .child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(metric::ICON_SM))
            .rounded(px(metric::RADIUS_TAG))
            .bg(t.surface_2)
            .child(widgets::icon(icon, 20., t.fg_2)),
    )
    .child(names)
    .child(widgets::icon("chevron-right", 16., t.muted))
}

/// Height of the hero card (Expanded), or of its text part's minimum (stacked).
fn hero_height(class: WidthClass) -> f32 {
    match class {
        WidthClass::Expanded => metric::H_HERO,
        WidthClass::Medium => hero_media_height(class) + 220.,
        WidthClass::Compact => hero_media_height(class) + 180.,
    }
}

/// Height of the hero's screenshot when it sits above the text.
fn hero_media_height(class: WidthClass) -> f32 {
    match class {
        WidthClass::Expanded => metric::H_HERO,
        WidthClass::Medium => 200.,
        WidthClass::Compact => 140.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_at_a_glance() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1025), "1,025");
        assert_eq!(thousands(1_234_567), "1,234,567");
        assert_eq!(compact_count(950), "950");
        assert_eq!(compact_count(8200), "8.2k");
        assert_eq!(compact_count(12_000), "12k");
        assert_eq!(compact_count(999_999), "1M");
        assert_eq!(compact_count(1_250_000), "1.2M");
    }

    #[test]
    fn dates_name_the_year_only_when_it_differs() {
        let now = 1_796_774_400; // 2026-12-09
        assert_eq!(short_date(now - 86_400 * 7, now).as_deref(), Some("2 Dec"));
        assert_eq!(
            short_date(now - 86_400 * 400, now).as_deref(),
            Some("4 Nov 2025")
        );
        assert_eq!(long_day("2026-12-09").as_deref(), Some("9 December"));
        assert_eq!(long_day("garbage"), None);
    }

    #[test]
    fn columns_fill_from_the_left() {
        assert_eq!(
            by_column((1..=8).collect(), 2),
            vec![vec![1, 2, 3, 4], vec![5, 6, 7, 8]]
        );
        assert_eq!(
            by_column((1..=5).collect(), 2),
            vec![vec![1, 2, 3], vec![4, 5]]
        );
        assert_eq!(by_column((1..=3).collect(), 1), vec![vec![1, 2, 3]]);
        assert_eq!(
            by_column(Vec::<u8>::new(), 2),
            vec![Vec::<u8>::new(), Vec::<u8>::new()]
        );
    }
}
