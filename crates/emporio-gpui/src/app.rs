//! The window: sidebar, navigation stack, key bindings. Pages live in their own modules and
//! are `impl Emporio` blocks that render into the main area.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    time::Duration,
};

use emporio_core::{
    config::curated::Location,
    flatpakref::{self, Source, Target},
    overrides,
    transaction::Op,
};
use gpui::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, ParentElement, PathPromptOptions, Pixels, Render,
    StatefulInteractiveElement, Styled, Subscription, Window, actions, div, px, uniform_list,
};

use crate::{
    explore::Card,
    input::{self, InputState, TextChanged},
    store::{JobState, Store},
    theme::Theme,
    widgets,
};

actions!(emporio, [Quit, FocusSearch, Back]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-f", FocusSearch, Some("Emporio")),
        KeyBinding::new("escape", Back, Some("Emporio")),
        KeyBinding::new("alt-left", Back, Some("Emporio")),
    ]);
}

#[derive(Clone, PartialEq)]
pub enum Page {
    Explore,
    Curated,
    /// A curated article: its title and markdown document.
    Article {
        title: String,
        uri: Location,
    },
    Installed,
    Updates,
    Queue,
    /// The user's Flathub bookmarks.
    Bookmarks,
    /// Sign-in, or the signed-in Flathub account.
    Account,
    /// The user's overrides of one installed app, or of every app.
    Permissions(overrides::Target),
    /// The configured remotes, with add, remove and switch on/off.
    Remotes,
    Category(String),
    Search,
    App(String),
}

pub const SIDEBAR_W: f32 = 248.0;
pub const PAGE_PAD: f32 = 28.0;
pub const GAP: f32 = 12.0;
pub const CARD_H: f32 = 88.0;
const MIN_CARD_W: f32 = 270.0;
const CAROUSEL_INTERVAL: Duration = Duration::from_secs(6);

pub struct Emporio {
    pub store: Entity<Store>,
    pub search: Entity<InputState>,
    /// The address pasted to finish a Flathub sign-in.
    pub signin_input: Entity<InputState>,
    /// The fields of the permissions page.
    pub perm_inputs: crate::perms::Inputs,
    /// The Repositories page's "Add a repository" fields and chosen installation.
    pub remote_source: Entity<InputState>,
    pub remote_name: Entity<InputState>,
    pub remote_scope: emporio_core::Scope,
    /// The remote whose removal (with what is installed from it) waits for a second click.
    pub remote_confirm: Option<(emporio_core::Scope, String)>,
    pub stack: Vec<Page>,
    pub focus: FocusHandle,
    /// Selected screenshot on the app page.
    pub shot: usize,
    pub show_runtimes: bool,
    /// Curated rows (by index) whose "Show more" was pressed.
    pub expanded: HashSet<usize>,
    /// Shown app of each featured carousel, by row index.
    pub carousel: HashMap<usize, usize>,
    _subscriptions: Vec<Subscription>,
}

impl Emporio {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        store.update(cx, |s, cx| s.ensure_sections(cx));
        let search = input::new_state(cx);
        let signin_input = input::new_state(cx);
        let perm_inputs = crate::perms::Inputs::new(cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let search_focus = input::focus_handle(&search, cx);
        let subscriptions = vec![
            cx.observe(&store, |this, store, cx| {
                // The curated config may have gone away with a reload.
                if !store.read(cx).dist.has_curated() && matches!(this.stack[0], Page::Curated) {
                    this.stack = vec![Page::Explore];
                }
                // Bookmarks belong to a signed-in user.
                if store.read(cx).accounts.user.is_none() && this.stack.contains(&Page::Bookmarks) {
                    this.stack = vec![Page::Explore];
                }
                cx.notify();
            }),
            cx.subscribe(&search, |this, _, _: &TextChanged, cx| {
                this.search_changed(cx)
            }),
            // Escape blurs the field; keep the key bindings reachable.
            cx.on_focus_out(&search_focus, window, |this, _, window, cx| {
                window.focus(&this.focus, cx)
            }),
        ];
        let dist = store.read(cx).dist.clone();
        let first = if dist.has_curated() && dist.config.start_on_curated {
            Page::Curated
        } else {
            Page::Explore
        };
        // Featured carousels turn by themselves while they are on screen.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CAROUSEL_INTERVAL).await;
                if this
                    .update(cx, |this, cx| this.rotate_carousels(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            store,
            search,
            signin_input,
            perm_inputs,
            remote_source: input::new_state(cx),
            remote_name: input::new_state(cx),
            remote_scope: emporio_core::Scope::User,
            remote_confirm: None,
            stack: vec![first],
            focus,
            shot: 0,
            show_runtimes: false,
            expanded: HashSet::new(),
            carousel: HashMap::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn page(&self) -> &Page {
        self.stack
            .last()
            .expect("the navigation stack is never empty")
    }

    pub fn query(&self, cx: &App) -> String {
        self.search.read(cx).as_str().trim().to_string()
    }

    fn search_changed(&mut self, cx: &mut Context<Self>) {
        if self.query(cx).is_empty() {
            self.stack.retain(|p| *p != Page::Search);
        } else if *self.page() != Page::Search {
            self.stack.push(Page::Search);
        }
        cx.notify();
    }

    fn clear_search(&mut self, cx: &mut Context<Self>) {
        if !self.search.read(cx).as_str().is_empty() {
            self.search.update(cx, |s, cx| s.emplace("", cx));
        }
    }

    /// Replaces the whole stack (sidebar navigation).
    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if let Page::Permissions(target) = &page {
            // Another tool may have changed the file since it was read.
            self.store.update(cx, |s, _| s.reload_permissions(target));
        }
        if page == Page::Bookmarks {
            // Bookmarks may have changed on flathub.org since they were last read.
            self.store.update(cx, |s, cx| s.reload_favorites(cx));
        }
        self.stack = vec![page];
        self.clear_search(cx);
        cx.notify();
    }

    pub fn push(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stack.push(page);
        cx.notify();
    }

    pub fn open_app(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.open_app(id, cx));
        self.shot = 0;
        self.push(Page::App(id.to_string()), cx);
    }

    /// Shows the app page for something named from outside the window: the search
    /// provider, the command line, a file manager. Starts from the page the window is on.
    pub fn open_external(&mut self, id: &str, cx: &mut Context<Self>) {
        self.clear_search(cx);
        self.stack.truncate(1);
        self.open_app(id, cx);
    }

    /// Opens a canonical reference (see [`flatpakref::normalize`]): an `appstream:` id or a
    /// flatpakref, whose app page offers installing from the file.
    pub fn open_reference(&mut self, reference: &str, cx: &mut Context<Self>) {
        match flatpakref::parse_target(reference) {
            Target::App(id) => self.open_external(&id, cx),
            Target::Ref(source) => self.open_flatpakref(source, cx),
        }
    }

    /// Asks for a `.flatpakref` or `.flatpak` bundle and opens its app page.
    pub fn choose_file_to_open(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let path = match picked.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(e)) => {
                    this.update(cx, |this, cx| {
                        this.store.update(cx, |s, cx| {
                            s.notice = Some(format!("Could not open the file chooser: {e}"));
                            cx.notify();
                        })
                    })
                    .ok();
                    None
                }
                _ => None,
            };
            if let Some(path) = path {
                this.update(cx, |this, cx| this.open_flatpakref(Source::Path(path), cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Opens the first dropped `.flatpakref` or `.flatpak` file.
    fn open_dropped(&mut self, dropped: &ExternalPaths, cx: &mut Context<Self>) {
        let file = dropped.paths().iter().find(|p| {
            p.extension().is_some_and(|e| {
                e.eq_ignore_ascii_case("flatpakref") || e.eq_ignore_ascii_case("flatpak")
            })
        });
        match file {
            Some(path) => self.open_flatpakref(Source::Path(path.clone()), cx),
            None => self.store.update(cx, |s, cx| {
                s.notice = Some("Drop a .flatpakref or .flatpak file to install it.".into());
                cx.notify();
            }),
        }
    }

    fn open_flatpakref(&mut self, source: Source, cx: &mut Context<Self>) {
        let task = self.store.update(cx, |s, cx| s.open_ref(source, cx));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| match result {
                Ok(id) => this.open_external(&id, cx),
                Err(message) => this.store.update(cx, |s, cx| {
                    s.notice = Some(message);
                    cx.notify();
                }),
            })
            .ok();
        })
        .detach();
    }

    /// Shows the results for `query`, as if it was typed into the search field.
    pub fn search_for(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.stack.truncate(1);
        self.search.update(cx, |s, cx| s.emplace(query, cx));
        self.search_changed(cx);
        window.focus(&self.focus, cx);
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.stack.len() > 1 && self.stack.pop() == Some(Page::Search) {
            self.clear_search(cx);
        }
        cx.notify();
    }

    pub fn enqueue(&mut self, op: Op, title: String, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.enqueue(op, title, cx));
    }

    /// Why actions are unavailable, if they are.
    pub fn blocked(&self, cx: &App) -> Option<gpui::SharedString> {
        let s = self.store.read(cx);
        (s.ready && !s.flatpak).then(|| widgets::NO_FLATPAK.into())
    }

    /// Card columns and card width for the current window width.
    pub fn columns(window: &Window) -> (usize, Pixels) {
        let avail = f32::from(window.viewport_size().width) - SIDEBAR_W - 2.0 * PAGE_PAD;
        let cols = (((avail + GAP) / (MIN_CARD_W + GAP)).floor() as usize).max(1);
        (cols, px((avail - GAP * (cols - 1) as f32) / cols as f32))
    }

    /// A virtualized grid of cards: one list row per `cols` cards.
    pub fn grid_list(
        &mut self,
        id: &'static str,
        cards: Vec<Card>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (cols, width) = Self::columns(window);
        let rows = cards.len().div_ceil(cols);
        let cards = Rc::new(cards);
        uniform_list(
            id,
            rows,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|row| {
                        let first = row * cols;
                        let chunk = &cards[first..(first + cols).min(cards.len())];
                        div()
                            .flex()
                            .gap(px(GAP))
                            .px(px(PAGE_PAD))
                            .h(px(CARD_H + GAP))
                            .children(
                                chunk
                                    .iter()
                                    .enumerate()
                                    .map(|(i, c)| this.card((id, first + i), c, width, cx)),
                            )
                    })
                    .collect()
            }),
        )
        .flex_1()
        .w_full()
        .into_any_element()
    }

    /// The title row of a page: back button, title, page actions on the right.
    pub fn header(
        &self,
        title: &str,
        actions: Vec<AnyElement>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let back = (self.stack.len() > 1).then(|| {
            let hover = t.surface_2;
            div()
                .id("back")
                .flex()
                .items_center()
                .justify_center()
                .size(px(32.0))
                .rounded_md()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(widgets::icon("back", 18.0, t.fg_2))
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .h(px(64.0))
            .px(px(PAGE_PAD))
            .children(back)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.fg)
                    .child(title.to_string()),
            )
            .children(actions)
            .into_any_element()
    }

    fn nav_item(
        &self,
        icon: &'static str,
        label: &str,
        page: Page,
        extra: Option<AnyElement>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.stack[0] == page;
        let hover = t.surface_2;
        div()
            .id(icon)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px_3()
            .py(px(8.0))
            .rounded_md()
            .cursor_pointer()
            .bg(if selected {
                t.accent_tint
            } else {
                gpui::rgba(0)
            })
            .text_color(if selected { t.fg } else { t.fg_2 })
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(page.clone(), cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(widgets::icon(
                        icon,
                        18.0,
                        if selected { t.fg } else { t.muted },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(label.to_string()),
                    )
                    .children(extra),
            )
    }

    fn sidebar(&mut self, window: &Window, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let updates = store.updates.len();
        let active = store.jobs.iter().filter(|j| j.active()).count();
        let running = store.jobs.iter().find_map(|j| match &j.state {
            JobState::Running { percent, .. } => Some(*percent),
            _ => None,
        });
        let has_curated = store.dist.has_curated();
        let signed_in = store.accounts.user.is_some();
        let hint = (store.ready && !store.flatpak)
            .then_some("flatpak not found: install, update and remove are disabled");

        let focused = input::is_focused(&self.search, window, cx);
        let search = div()
            .flex()
            .items_center()
            .gap_2()
            .h(px(36.0))
            .px_3()
            .rounded_md()
            .bg(t.surface)
            .border_1()
            .border_color(if focused { t.accent } else { t.border })
            .child(widgets::icon("search", 16.0, t.muted))
            .child(div().flex_1().min_w_0().child(input::field(
                "search",
                &self.search,
                "Search apps",
                t,
            )));

        let queue_extra = (active > 0).then(|| widgets::badge(active, t).into_any_element());
        let mut queue = self
            .nav_item("queue", "Queue", Page::Queue, queue_extra, t, cx)
            .into_any_element();
        if let Some(percent) = running {
            queue = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(queue)
                .child(div().px_3().child(widgets::progress(percent, t)))
                .into_any_element();
        }
        let updates_extra = (updates > 0).then(|| widgets::badge(updates, t).into_any_element());

        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .w(px(SIDEBAR_W))
            .h_full()
            .p_3()
            .bg(t.bg)
            .border_r_1()
            .border_color(t.border)
            .child(div().pb_3().child(search))
            .child(self.nav_item("explore", "Explore", Page::Explore, None, t, cx))
            .children(
                has_curated
                    .then(|| self.nav_item("curated", "Curated", Page::Curated, None, t, cx)),
            )
            .children(
                signed_in
                    .then(|| self.nav_item("bookmark", "Bookmarks", Page::Bookmarks, None, t, cx)),
            )
            .child(self.nav_item("installed", "Installed", Page::Installed, None, t, cx))
            .child(self.nav_item("updates", "Updates", Page::Updates, updates_extra, t, cx))
            .child(self.nav_item(
                "shield-check",
                "Permissions",
                Page::Permissions(overrides::Target::Global),
                None,
                t,
                cx,
            ))
            .child(self.nav_item("package", "Repositories", Page::Remotes, None, t, cx))
            .child(queue)
            .child(div().flex_1())
            .child(self.account_entry(t, cx))
            .children(hint.map(|h| div().p_2().text_xs().text_color(t.warning).child(h)))
    }

    fn notice(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let message = self.store.read(cx).notice.clone()?;
        let hover = t.border;
        Some(
            div()
                .id("notice")
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .px(px(PAGE_PAD))
                .py_2()
                .bg(t.surface_2)
                .border_t_1()
                .border_color(t.border)
                .text_sm()
                .text_color(t.error)
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(div().flex_1().child(message))
                .child(widgets::icon("close", 14.0, t.muted))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.notice = None;
                        cx.notify();
                    });
                })),
        )
    }
}

impl Render for Emporio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx);
        let page = match self.page().clone() {
            Page::Explore => self.render_explore(window, &t, cx),
            Page::Curated => self.render_curated(window, &t, cx),
            Page::Article { title, uri } => self.render_article(&title, &uri, &t, cx),
            Page::Category(c) => self.render_category(&c, window, &t, cx),
            Page::Search => self.render_search(window, &t, cx),
            Page::App(id) => self.render_app_page(&id, window, &t, cx),
            Page::Installed => self.render_installed(&t, cx),
            Page::Updates => self.render_updates(&t, cx),
            Page::Queue => self.render_queue(&t, cx),
            Page::Bookmarks => self.render_bookmarks(window, &t, cx),
            Page::Account => self.render_account(&t, cx),
            Page::Permissions(target) => self.render_permissions(&target, &t, cx),
            Page::Remotes => self.render_remotes(&t, cx),
        };
        div()
            .key_context("Emporio")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Back, _, cx| this.go_back(cx)))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                input::focus(&this.search, window, cx)
            }))
            .on_drop(
                cx.listener(|this, dropped: &ExternalPaths, _, cx| this.open_dropped(dropped, cx)),
            )
            .flex()
            .size_full()
            .bg(t.panel)
            .text_color(t.fg)
            .text_size(px(14.0))
            .child(self.sidebar(window, &t, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(page)
                    .children(self.notice(&t, cx)),
            )
    }
}
