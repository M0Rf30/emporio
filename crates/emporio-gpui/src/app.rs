//! The window: sidebar, navigation stack, key bindings. Pages live in their own modules and
//! are `impl Emporio` blocks that render into the main area.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use emporio_core::{
    RefKey,
    config::curated::Location,
    flatpakref::{self, Source, Target},
    overrides,
    transaction::Op,
};
use gpui::{
    AnyElement, App, Context, Entity, ExternalPaths, FocusHandle, InteractiveElement, IntoElement,
    KeyBinding, ParentElement, PathPromptOptions, Pixels, Render, Styled, Subscription, Window,
    actions, div, px,
};

use crate::{
    input::{self, InputState, TextChanged},
    store::Store,
    system_look::SystemLook,
    theme::{Theme, WidthClass, metric, text, ui_font, weight},
    widgets,
};

actions!(
    emporio,
    [
        Quit,
        FocusSearch,
        Back,
        InstallFromFile,
        Refresh,
        FocusNext,
        FocusPrev
    ]
);

/// Go to the sidebar page at this index (`Ctrl+1` is 0).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = emporio, no_json)]
pub struct Jump(pub usize);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-f", FocusSearch, Some("Emporio")),
        KeyBinding::new("ctrl-o", InstallFromFile, Some("Emporio")),
        KeyBinding::new("ctrl-r", Refresh, Some("Emporio")),
        KeyBinding::new("escape", Back, Some("Emporio")),
        KeyBinding::new("alt-left", Back, Some("Emporio")),
        KeyBinding::new("tab", FocusNext, Some("Emporio")),
        KeyBinding::new("shift-tab", FocusPrev, Some("Emporio")),
    ]);
    cx.bind_keys(
        [
            "ctrl-1", "ctrl-2", "ctrl-3", "ctrl-4", "ctrl-5", "ctrl-6", "ctrl-7", "ctrl-8",
            "ctrl-9",
        ]
        .into_iter()
        .enumerate()
        .map(|(n, keys)| KeyBinding::new(keys, Jump(n), Some("Emporio"))),
    );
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
    /// The operating system, as systemd-sysupdate manages it.
    System,
    /// The firmware of the computer's devices, as fwupd manages it.
    Firmware,
    /// One device of the Firmware page, by fwupd's device id.
    FirmwareDevice(String),
    /// The user's Flathub bookmarks.
    Bookmarks,
    /// Sign-in, or the signed-in Flathub account.
    Account,
    /// The user's overrides of one installed app, or of every app.
    Permissions(overrides::Target),
    /// The configured remotes, with add, remove and switch on/off.
    Remotes,
    Category(String),
    /// A whole Flathub collection: "See all" of an Explore shelf.
    Collection(emporio_core::flathub::Collection),
    Search,
    App(String),
}

/// Keeps at most one `Search` entry in `stack`: results are shown while the query is not empty,
/// and typing again from a page opened out of the results returns to them instead of stacking a
/// second one (Back would then leave a dangling entry).
fn sync_search_page(stack: &mut Vec<Page>, searching: bool) {
    if !searching {
        stack.retain(|p| *p != Page::Search);
    } else if let Some(at) = stack.iter().position(|p| *p == Page::Search) {
        stack.truncate(at + 1);
    } else {
        stack.push(Page::Search);
    }
}

pub const PAGE_PAD: f32 = metric::PAGE_PAD;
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
    /// Filter, sort, selection and open menus of Installed, Updates and Activity.
    pub lists: crate::lists::Lists,
    /// Curated rows (by index) whose "Show more" was pressed.
    pub expanded: HashSet<usize>,
    /// Shown app of each featured carousel, by row index.
    pub carousel: HashMap<usize, usize>,
    /// The hero, the shelf and the category tiles of Explore.
    pub explore: crate::explore::ExploreState,
    /// The Compact layout's "More" sheet is open.
    pub more_open: bool,
    /// The System page's menus and the restart dialog.
    pub system_ui: crate::system::SystemUi,
    /// The Firmware pages' tab, menus and confirmations.
    pub firmware_ui: crate::firmware::FirmwareUi,
    /// The Reviews section's order and the "Write a review" fields.
    pub reviews_ui: crate::reviews::ReviewsUi,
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
        Theme::sync(window, cx);
        let subscriptions = vec![
            window.observe_window_appearance(|window, cx| Theme::sync(window, cx)),
            cx.observe(&store, |this, store, cx| {
                // The curated config may have gone away with a reload.
                if !store.read(cx).dist.has_curated() && matches!(this.stack[0], Page::Curated) {
                    this.stack = vec![Page::Explore];
                }
                // Bookmarks belong to a signed-in user.
                if store.read(cx).accounts.user.is_none() && this.stack.contains(&Page::Bookmarks) {
                    this.stack = vec![Page::Explore];
                }
                // The OS has no update system any more.
                // (Only once known: a page opened from a notification at startup waits for it.)
                if store.read(cx).system.absent() && this.stack.contains(&Page::System) {
                    this.stack = vec![Page::Explore];
                }
                // fwupd went away.
                if store.read(cx).firmware.absent()
                    && this
                        .stack
                        .iter()
                        .any(|p| matches!(p, Page::Firmware | Page::FirmwareDevice(_)))
                {
                    this.stack = vec![Page::Explore];
                }
                cx.notify();
            }),
            // The hero turns only while the window has the focus.
            cx.observe_window_activation(window, |this, window, _| {
                this.explore.set_active(window.is_window_active())
            }),
            cx.subscribe(&search, |this, _, _: &TextChanged, cx| {
                this.search_changed(cx)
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
                    .update(cx, |this, cx| {
                        this.rotate_carousels(cx);
                        this.rotate_hero(cx);
                    })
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
            lists: crate::lists::Lists::new(cx),
            expanded: HashSet::new(),
            carousel: HashMap::new(),
            explore: {
                let mut explore = crate::explore::ExploreState::default();
                explore.set_active(window.is_window_active());
                explore
            },
            more_open: false,
            system_ui: Default::default(),
            firmware_ui: Default::default(),
            reviews_ui: crate::reviews::ReviewsUi::new(cx),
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
        let searching = !self.query(cx).is_empty();
        sync_search_page(&mut self.stack, searching);
        cx.notify();
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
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
        self.more_open = false;
        self.clear_search(cx);
        cx.notify();
    }

    /// Checks flatpak, installed apps, updates and the catalog again (Ctrl+R).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.refresh(cx));
    }

    pub fn push(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stack.push(page);
        cx.notify();
    }

    /// Opens the page of app `id`, on its default source (the one its installed copy came
    /// from, else the best remote).
    pub fn open_app(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            s.reset_source(id);
            s.open_app(id, cx)
        });
        self.shot = 0;
        self.push(Page::App(id.to_string()), cx);
    }

    /// Opens the page of the app a ref names, on the source that copy came from, so a row of
    /// the user's own list shows what is installed there.
    pub fn open_app_of(&mut self, key: &RefKey, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            s.choose_source_of(key);
            s.open_app(&key.id, cx)
        });
        self.shot = 0;
        self.push(Page::App(key.id.clone()), cx);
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
            Target::Ref(source) => self.open_file(source, cx),
        }
    }

    /// Opens a file: a firmware `.cab` asks what to install it on, anything else is a
    /// flatpakref or bundle and shows its app page.
    fn open_file(&mut self, source: Source, cx: &mut Context<Self>) {
        match source {
            Source::Path(path) if crate::firmware::is_firmware_file(&path) => {
                self.store
                    .update(cx, |s, cx| s.inspect_firmware_file(path, cx));
            }
            source if crate::remotes::is_repo_file(&source) => self.open_repo_file(source, cx),
            source => self.open_flatpakref(source, cx),
        }
    }

    /// Asks for a `.flatpakref`, `.flatpak` bundle or firmware `.cab` and opens it.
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
                            s.notice = Some(emporio_core::fl!(
                                "shell-file-chooser-failed",
                                error = e.to_string()
                            ));
                            cx.notify();
                        })
                    })
                    .ok();
                    None
                }
                _ => None,
            };
            if let Some(path) = path {
                this.update(cx, |this, cx| this.open_file(Source::Path(path), cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Opens the first dropped `.flatpakref`, `.flatpakrepo`, `.flatpak` or firmware `.cab`
    /// file.
    fn open_dropped(&mut self, dropped: &ExternalPaths, cx: &mut Context<Self>) {
        let file = dropped.paths().iter().find(|p| {
            crate::firmware::is_firmware_file(p)
                || p.extension().is_some_and(|e| {
                    ["flatpakref", "flatpakrepo", "flatpak"]
                        .iter()
                        .any(|x| e.eq_ignore_ascii_case(x))
                })
        });
        match file {
            Some(path) => self.open_file(Source::Path(path.clone()), cx),
            None => self.store.update(cx, |s, cx| {
                s.notice = Some(emporio_core::fl!("shell-drop-file"));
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
        (s.ready && !s.flatpak).then(|| widgets::no_flatpak().into())
    }

    /// Card columns and card width for the current window width.
    pub fn columns(window: &Window) -> (usize, Pixels) {
        let avail = f32::from(window.viewport_size().width)
            - WidthClass::of(window).sidebar()
            - 2.0 * PAGE_PAD;
        let cols = (((avail + GAP) / (MIN_CARD_W + GAP)).floor() as usize).max(1);
        (cols, px((avail - GAP * (cols - 1) as f32) / cols as f32))
    }

    /// The title row of a page: title and page actions on the right (back is in the top bar).
    pub fn header(
        &self,
        title: &str,
        actions: Vec<AnyElement>,
        t: &Theme,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        // Wraps: beside its actions a long title was cut to "Permissions of…" on a narrow
        // window; the actions drop to a line of their own instead.
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_2()
            .min_h(px(64.0))
            .py_2()
            .px(px(PAGE_PAD))
            .child(
                div()
                    .flex_grow(1.0)
                    .min_w_0()
                    .truncate()
                    .text_size(text::XL)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(title.to_string()),
            )
            .children((!actions.is_empty()).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .ml_auto()
                    .children(actions)
            }))
            .into_any_element()
    }
}

impl Render for Emporio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::get(cx);
        // The system's text scale: every size in rems follows it.
        window.set_rem_size(px(text::REM * cx.global::<SystemLook>().text_scale));
        let page = match self.page().clone() {
            Page::Explore => self.render_explore(window, &t, cx),
            Page::Curated => self.render_curated(window, &t, cx),
            Page::Article { title, uri } => self.render_article(&title, &uri, &t, cx),
            Page::Category(c) => self.render_category(&c, window, &t, cx),
            Page::Collection(c) => self.render_collection(c, window, &t, cx),
            Page::Search => self.render_search(window, &t, cx),
            Page::App(id) => self.render_app_page(&id, window, &t, cx),
            Page::Installed => self.render_installed(window, &t, cx),
            Page::Updates => self.render_updates(window, &t, cx),
            Page::Queue => self.render_queue(window, &t, cx),
            Page::System => self.render_system(window, &t, cx),
            Page::Firmware => self.render_firmware(window, &t, cx),
            Page::FirmwareDevice(id) => self.render_firmware_device(&id, window, &t, cx),
            Page::Bookmarks => self.render_bookmarks(window, &t, cx),
            Page::Account => self.render_account(window, &t, cx),
            Page::Permissions(target) => self.render_permissions(&target, window, &t, cx),
            Page::Remotes => self.render_remotes(window, &t, cx),
        };
        let class = WidthClass::of(window);
        let shell = self.shell(class, page, window, &t, cx);
        div()
            .key_context("Emporio")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Back, _, cx| this.go_back(cx)))
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx))
            // A single-line field passes Tab up instead of inserting it.
            .on_action(|_: &input::Tab, window, cx| window.focus_next(cx))
            // Escape blurs a field and passes up; the window takes the focus, so that the
            // key bindings stay reachable.
            .on_action(
                cx.listener(|this, _: &input::Escape, window, cx| window.focus(&this.focus, cx)),
            )
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                input::focus(&this.search, window, cx)
            }))
            .on_action(cx.listener(|this, _: &InstallFromFile, _, cx| this.choose_file_to_open(cx)))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.refresh(cx)))
            .on_action(cx.listener(|this, jump: &Jump, _, cx| this.jump(jump.0, cx)))
            .on_key_down(cx.listener(|this, ev, window, cx| this.list_key(ev, window, cx)))
            .on_drop(
                cx.listener(|this, dropped: &ExternalPaths, _, cx| this.open_dropped(dropped, cx)),
            )
            .size_full()
            .bg(t.bg)
            .text_color(t.fg)
            .font_family(ui_font())
            .text_size(text::BASE)
            .child(shell)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_on_an_app_opened_from_search_returns_to_the_one_search_entry() {
        let mut stack = vec![Page::Explore, Page::Search, Page::App("a".into())];
        sync_search_page(&mut stack, true);
        assert!(stack == [Page::Explore, Page::Search]);
        sync_search_page(&mut stack, true);
        assert!(stack == [Page::Explore, Page::Search]);
        sync_search_page(&mut stack, false);
        assert!(stack == [Page::Explore]);
    }

    #[test]
    fn first_query_pushes_search() {
        let mut stack = vec![Page::Explore, Page::Installed];
        sync_search_page(&mut stack, true);
        assert!(stack == [Page::Explore, Page::Installed, Page::Search]);
    }
}
