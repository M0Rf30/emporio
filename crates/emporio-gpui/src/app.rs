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
    AnyElement, App, ClickEvent, Context, Div, Entity, ExternalPaths, FocusHandle,
    InteractiveElement, IntoElement, KeyBinding, MouseButton, NavigationDirection, ParentElement,
    PathPromptOptions, Pixels, Render, Stateful, StatefulInteractiveElement, Styled, Subscription,
    Window, actions, div, px,
};

use crate::{
    input::{self, InputState, TextChanged},
    store::Store,
    theme::{Theme, WidthClass, metric, text, ui_font, weight},
    widgets,
};

actions!(
    emporio,
    [
        Quit,
        CloseWindow,
        FocusSearch,
        /// Escape: closes the dialog or menu on top, else goes back.
        Cancel,
        Back,
        Forward,
        /// The first sidebar page.
        Home,
        PrevPage,
        NextPage,
        InstallFromFile,
        Refresh,
        FocusNext,
        FocusPrev,
        ShowShortcuts,
        OpenSettings,
        TextBigger,
        TextSmaller,
        TextReset
    ]
);

/// Go to the sidebar page at this index (`Ctrl+1` is 0).
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = emporio, no_json)]
pub struct Jump(pub usize);

/// Keys of the window. The labels shown for them (tooltips, the shortcuts dialog) are in
/// [`crate::shortcuts::keys`]; change both together.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some("Emporio");
    // Printable keys only act while no field is focused, where they type instead.
    let outside_fields = Some("Emporio && !InputState");
    cx.bind_keys([
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("ctrl-w", CloseWindow, ctx),
        KeyBinding::new("ctrl-f", FocusSearch, ctx),
        KeyBinding::new("/", FocusSearch, outside_fields),
        KeyBinding::new("ctrl-o", InstallFromFile, ctx),
        KeyBinding::new("ctrl-r", Refresh, ctx),
        KeyBinding::new("f5", Refresh, ctx),
        KeyBinding::new("escape", Cancel, ctx),
        KeyBinding::new("alt-left", Back, ctx),
        KeyBinding::new("alt-right", Forward, ctx),
        KeyBinding::new("alt-home", Home, ctx),
        KeyBinding::new("alt-up", PrevPage, ctx),
        KeyBinding::new("alt-down", NextPage, ctx),
        KeyBinding::new("ctrl-pageup", PrevPage, ctx),
        KeyBinding::new("ctrl-pagedown", NextPage, ctx),
        KeyBinding::new("tab", FocusNext, ctx),
        KeyBinding::new("shift-tab", FocusPrev, ctx),
        KeyBinding::new("ctrl-?", ShowShortcuts, ctx),
        KeyBinding::new("ctrl-shift-/", ShowShortcuts, ctx),
        KeyBinding::new("f1", ShowShortcuts, ctx),
        KeyBinding::new("ctrl-,", OpenSettings, ctx),
        KeyBinding::new("ctrl-=", TextBigger, ctx),
        KeyBinding::new("ctrl-+", TextBigger, ctx),
        KeyBinding::new("ctrl-shift-=", TextBigger, ctx),
        KeyBinding::new("ctrl--", TextSmaller, ctx),
        KeyBinding::new("ctrl-0", TextReset, ctx),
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
    /// The operating system, as systemd-sysupdate or rpm-ostree manages it.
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
    /// The user's own settings: look, text size, language, background.
    Settings,
    Category(String),
    /// A whole Flathub collection: "See all" of an Explore shelf.
    Collection(emporio_core::flathub::Collection),
    Search,
    App(String),
    /// The app page of an opened `.flatpakref` or bundle file, by app id: only here does
    /// the file decide what gets installed.
    File(String),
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
    /// Pages Back left, the next one last, for Forward. A `Search` entry keeps its query.
    forward: Vec<(Page, Option<String>)>,
    /// The query a navigation step just put into the search field: its `TextChanged` is not
    /// the user typing, which would start a new history.
    expect_query: Option<String>,
    /// The keyboard shortcuts dialog is open.
    pub shortcuts_open: bool,
    /// The uninstall that waits for its confirmation.
    pub uninstall: Option<crate::uninstall::Ask>,
    pub focus: FocusHandle,
    /// Tracked by the scrim of the dialog on top, which keeps the keyboard inside it.
    dialog_focus: FocusHandle,
    /// While a dialog is on screen, what had the focus before it opened.
    dialog_return: Option<Option<FocusHandle>>,
    /// A dialog was drawn in this frame.
    dialog_shown: bool,
    /// The press that is about to click a menu's trigger found that menu open.
    pressed_open: bool,
    /// The app page's screenshot strip.
    pub shots: gpui::ScrollHandle,
    /// The screenshot shown full size over the app page.
    pub zoom: Option<usize>,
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
                let s = store.read(cx);
                let gone = |p: &Page| match p {
                    // The curated config may have gone away with a reload.
                    Page::Curated => !s.dist.has_curated(),
                    // Bookmarks belong to a signed-in user.
                    Page::Bookmarks => s.accounts.user.is_none(),
                    // The OS has no update system any more. (Only once known: a page
                    // opened from a notification at startup waits for it.)
                    Page::System => s.system.absent(),
                    // fwupd went away.
                    Page::Firmware | Page::FirmwareDevice(_) => s.firmware.absent(),
                    _ => false,
                };
                if this.stack.iter().any(gone) {
                    this.stack = vec![Page::Explore];
                    this.forward.clear();
                } else if this.forward.iter().any(|(p, _)| gone(p)) {
                    this.forward.clear();
                }
                cx.notify();
            }),
            // A focused control that went away with its page leaves nothing focused, and
            // the window's keys only reach the views on the focus path.
            cx.on_focus_lost(window, |this, window, cx| {
                let home = if this.dialog_return.is_some() {
                    &this.dialog_focus
                } else {
                    &this.focus
                };
                window.focus(home, cx)
            }),
            // The hero turns only while the window has the focus.
            cx.observe_window_activation(window, |this, window, cx| {
                let active = window.is_window_active();
                this.explore.set_active(active);
                if active {
                    this.back_from_browser(cx);
                }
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
            forward: Vec::new(),
            expect_query: None,
            shortcuts_open: false,
            uninstall: None,
            focus,
            dialog_focus: cx.focus_handle(),
            dialog_return: None,
            dialog_shown: false,
            pressed_open: false,
            shots: gpui::ScrollHandle::new(),
            zoom: None,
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
        let expected = self.expect_query.take();
        if expected.as_deref() != Some(self.search.read(cx).as_str()) {
            // A new query: the pages Back left belonged to the old one.
            self.forward.clear();
        }
        let searching = !self.query(cx).is_empty();
        sync_search_page(&mut self.stack, searching);
        cx.notify();
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
        if !self.search.read(cx).as_str().is_empty() {
            self.search.update(cx, |s, cx| s.emplace("", cx));
        }
    }

    /// Puts `query` into the search field as a step of the history, not as typing.
    fn restore_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.search.read(cx).as_str() != query {
            self.expect_query = Some(query.to_string());
            self.search.update(cx, |s, cx| s.emplace(query, cx));
        }
    }

    /// What showing `page` again needs: files that may have changed, the app loaded.
    fn entering(&mut self, page: &Page, cx: &mut Context<Self>) {
        match page {
            // Another tool may have changed the file since it was read.
            Page::Permissions(target) => self.store.update(cx, |s, _| s.reload_permissions(target)),
            // Bookmarks may have changed on flathub.org since they were last read.
            Page::Bookmarks => self.store.update(cx, |s, cx| s.reload_favorites(cx)),
            Page::App(id) => {
                self.store.update(cx, |s, cx| s.open_app(id, cx));
                self.reset_shots();
            }
            // The render puts the file in effect, which loads its app.
            Page::File(_) => self.reset_shots(),
            _ => {}
        }
    }

    /// Replaces the whole stack (sidebar navigation).
    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.entering(&page, cx);
        self.close_popovers(cx);
        self.stack = vec![page];
        self.forward.clear();
        self.clear_search(cx);
        cx.notify();
    }

    /// Checks flatpak, installed apps, updates and the catalog again (Ctrl+R).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| s.refresh(cx));
    }

    /// Opens `page` over the current one; Forward has nowhere to go after a new step.
    pub fn push(&mut self, page: Page, cx: &mut Context<Self>) {
        self.close_popovers(cx);
        self.stack.push(page);
        self.forward.clear();
        cx.notify();
    }

    /// Opens the page of app `id`, on its default source (the one its installed copy came
    /// from, else the best remote).
    pub fn open_app(&mut self, id: &str, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            s.reset_source(id);
            s.open_app(id, cx)
        });
        self.reset_shots();
        self.push(Page::App(id.to_string()), cx);
    }

    /// Opens the page of the app a ref names, on the source that copy came from, so a row of
    /// the user's own list shows what is installed there.
    pub fn open_app_of(&mut self, key: &RefKey, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            s.choose_source_of(key);
            s.open_app(&key.id, cx)
        });
        self.reset_shots();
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
                Ok(id) => {
                    this.clear_search(cx);
                    this.stack.truncate(1);
                    this.reset_shots();
                    this.push(Page::File(id), cx);
                }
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

    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }

    /// Leaves the page for the one it was opened from; Forward returns to it.
    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if self.stack.len() < 2 {
            return;
        }
        let page = self.stack.pop().expect("checked above");
        let query = (page == Page::Search).then(|| self.search.read(cx).as_str().to_string());
        if query.is_some() {
            self.restore_query("", cx);
        }
        self.forward.push((page, query));
        self.close_popovers(cx);
        if let Some(page) = self.stack.last().cloned() {
            self.entering(&page, cx);
        }
        cx.notify();
    }

    /// Opens again the page Back left.
    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        let Some((page, query)) = self.forward.pop() else {
            return;
        };
        if let Some(query) = query {
            self.restore_query(&query, cx);
        }
        self.entering(&page, cx);
        self.close_popovers(cx);
        self.stack.push(page);
        cx.notify();
    }

    /// Closes the menus and popovers, and the More sheet; says whether one was open.
    pub fn close_popovers(&mut self, cx: &mut Context<Self>) -> bool {
        let mut closed = self.lists.close_menu();
        closed |= self.system_ui.close_menus();
        closed |= self.firmware_ui.close_menu();
        closed |= std::mem::take(&mut self.more_open);
        closed |= self.remote_confirm.take().is_some();
        closed |= self.store.update(cx, |s, _| s.details.close_popovers());
        if closed {
            cx.notify();
        }
        closed
    }

    /// Whether a dialog is up. Keys that would leave the page wait for it to close, as the
    /// mouse does behind its scrim.
    pub fn dialog_open(&self, cx: &App) -> bool {
        self.shortcuts_open
            || self.system_ui.restart_confirm
            || self.firmware_dialog_open(cx)
            || self.uninstall.is_some()
            || match self.page() {
                Page::App(id) | Page::File(id) => {
                    self.zoom.is_some() || self.review_dialog_open(id, cx)
                }
                _ => false,
            }
    }

    /// Closes the dialog on top as a click beside it does; says whether one was open.
    pub fn close_dialog(&mut self, cx: &mut Context<Self>) -> bool {
        let closed = if std::mem::take(&mut self.shortcuts_open) {
            true
        } else if self.firmware_dialog_open(cx) {
            self.close_firmware_dialog(cx);
            true
        } else if self.system_ui.restart_confirm {
            self.system_ui.restart_confirm = false;
            true
        } else if self.uninstall.take().is_some() {
            true
        } else if let Page::App(id) | Page::File(id) = self.page().clone() {
            if self.zoom.take().is_some() {
                true
            } else if self.review_dialog_open(&id, cx) {
                self.close_review_dialog(cx);
                true
            } else {
                false
            }
        } else {
            false
        };
        if closed {
            cx.notify();
        }
        closed
    }

    /// The scrim of a dialog: it holds the keyboard while it is up.
    pub fn modal_scrim(&mut self, id: &'static str, window: &Window, t: &Theme) -> Stateful<Div> {
        self.dialog_shown = true;
        widgets::dialog_scrim(id, window, t).track_focus(&self.dialog_focus)
    }

    /// Moves the focus into a dialog that was drawn, and back once it is gone.
    fn follow_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dialog_shown) {
            if self.dialog_return.is_none() {
                self.dialog_return = Some(window.focused(cx));
                window.focus(&self.dialog_focus, cx);
            } else if self.dialog_focus.is_rendered(window)
                && !self.dialog_focus.contains_focused(window, cx)
            {
                // Another dialog came up over the one that had it.
                window.focus(&self.dialog_focus, cx);
            }
        } else if let Some(back) = self.dialog_return.take() {
            // Gone with its page or control, `on_focus_lost` falls back to the window.
            window.focus(back.as_ref().unwrap_or(&self.focus), cx);
        }
    }

    /// Tab and Shift+Tab; while a dialog is up, they cycle through its controls only.
    fn step_focus(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        let dialog = &self.dialog_focus;
        // The scrim itself is not a stop: Shift+Tab from the first control leaves it.
        if self.dialog_return.is_none() || dialog.contains_focused(window, cx) {
            return;
        }
        window.focus(dialog, cx);
        window.focus_next(cx);
        if forward || !dialog.contains_focused(window, cx) {
            return;
        }
        // Wrap to the last control: the one before the order leaves the dialog or starts
        // over.
        let first = window.focused(cx);
        let mut last = first.clone();
        loop {
            window.focus_next(cx);
            let next = window.focused(cx);
            if next == first || !dialog.contains_focused(window, cx) {
                break;
            }
            last = next;
        }
        if let Some(last) = last {
            window.focus(&last, cx);
        }
    }

    /// Makes `trigger` open and close a menu that also closes on a press outside it. A press
    /// on the trigger is one: the menu is gone before the click arrives, so what counts is
    /// whether it was `open` when the button went down.
    pub fn menu_trigger(
        trigger: Stateful<Div>,
        open: bool,
        cx: &mut Context<Self>,
        set: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        trigger
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, _| this.pressed_open = open),
            )
            .on_click(cx.listener(move |this, click: &ClickEvent, _, cx| {
                cx.stop_propagation();
                let was_open = match click {
                    ClickEvent::Mouse(_) => this.pressed_open,
                    _ => open,
                };
                set(this, !was_open, cx);
                cx.notify();
            }))
    }

    /// Escape: the dialog, else a menu, else the page.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.close_dialog(cx) && !self.close_popovers(cx) {
            self.go_back(cx);
        }
    }

    /// Runs a key's step unless a dialog holds the window.
    fn unless_dialog(
        &mut self,
        cx: &mut Context<Self>,
        step: impl FnOnce(&mut Self, &mut Context<Self>),
    ) {
        if !self.dialog_open(cx) {
            step(self, cx);
        }
    }

    pub fn show_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.close_popovers(cx);
        self.shortcuts_open = true;
        cx.notify();
    }

    /// Enter in the search field opens the best match.
    fn open_top_hit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if *self.page() != Page::Search {
            return;
        }
        if let Some(id) = self.top_search_hit(cx) {
            window.focus(&self.focus, cx);
            self.open_app(&id, cx);
        }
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
        // The text scale, the user's or else the system's: every size in rems follows it.
        window.set_rem_size(px(text::REM * crate::settings::text_scale(cx)));
        let file = match self.page() {
            Page::File(id) => Some(id.clone()),
            _ => None,
        };
        self.store
            .update(cx, |s, cx| s.show_file(file.as_deref(), cx));
        let page = match self.page().clone() {
            Page::Explore => self.render_explore(window, &t, cx),
            Page::Curated => self.render_curated(window, &t, cx),
            Page::Article { title, uri } => self.render_article(&title, &uri, &t, cx),
            Page::Category(c) => self.render_category(&c, window, &t, cx),
            Page::Collection(c) => self.render_collection(c, window, &t, cx),
            Page::Search => self.render_search(window, &t, cx),
            Page::App(id) | Page::File(id) => self.render_app_page(&id, window, &t, cx),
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
            Page::Settings => self.render_settings(window, &t, cx),
        };
        let class = WidthClass::of(window);
        let shell = self.shell(class, page, window, &t, cx);
        self.follow_dialog(window, cx);
        div()
            .key_context("Emporio")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Cancel, _, cx| this.cancel(cx)))
            .on_action(cx.listener(|this, _: &Back, _, cx| this.unless_dialog(cx, Self::go_back)))
            .on_action(
                cx.listener(|this, _: &Forward, _, cx| this.unless_dialog(cx, Self::go_forward)),
            )
            .on_action(cx.listener(|this, _: &Home, _, cx| {
                this.unless_dialog(cx, |this, cx| this.jump(0, cx))
            }))
            .on_action(cx.listener(|this, _: &PrevPage, _, cx| {
                this.unless_dialog(cx, |this, cx| this.cycle_page(-1, cx))
            }))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| {
                this.unless_dialog(cx, |this, cx| this.cycle_page(1, cx))
            }))
            .on_action(cx.listener(|this, jump: &Jump, _, cx| {
                this.unless_dialog(cx, |this, cx| this.jump(jump.0, cx))
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                this.unless_dialog(cx, |this, cx| this.navigate(Page::Settings, cx))
            }))
            // The mouse's back and forward buttons.
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| this.unless_dialog(cx, Self::go_back)),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| this.unless_dialog(cx, Self::go_forward)),
            )
            .on_action(
                cx.listener(|this, _: &FocusNext, window, cx| this.step_focus(true, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FocusPrev, window, cx| this.step_focus(false, window, cx)),
            )
            // A single-line field passes Tab up instead of inserting it.
            .on_action(
                cx.listener(|this, _: &input::Tab, window, cx| this.step_focus(true, window, cx)),
            )
            // Escape blurs a field and passes up; the window takes the focus, so that the
            // key bindings stay reachable. In a dialog's field it closes the dialog too.
            .on_action(cx.listener(|this, _: &input::Escape, window, cx| {
                this.close_dialog(cx);
                // A review being sent keeps its dialog up.
                let home = if this.dialog_open(cx) {
                    &this.dialog_focus
                } else {
                    &this.focus
                };
                window.focus(home, cx)
            }))
            .on_action(cx.listener(|this, _: &input::Enter, window, cx| {
                if input::is_focused(&this.search, window, cx) {
                    this.open_top_hit(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.dialog_open(cx) {
                    this.close_popovers(cx);
                    input::focus(&this.search, window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &InstallFromFile, _, cx| {
                this.unless_dialog(cx, Self::choose_file_to_open)
            }))
            .on_action(cx.listener(|this, _: &Refresh, _, cx| this.refresh(cx)))
            .on_action(cx.listener(|this, _: &ShowShortcuts, _, cx| {
                if this.shortcuts_open {
                    this.close_dialog(cx);
                } else {
                    this.unless_dialog(cx, Self::show_shortcuts);
                }
            }))
            .on_action(cx.listener(|this, _: &TextBigger, _, cx| this.step_text_size(1, cx)))
            .on_action(cx.listener(|this, _: &TextSmaller, _, cx| this.step_text_size(-1, cx)))
            .on_action(cx.listener(|this, _: &TextReset, _, cx| this.reset_text_size(cx)))
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if !this.dialog_open(cx) {
                    this.list_key(ev, window, cx);
                    this.shot_key(ev, window, cx);
                } else if this.zoom.is_some() {
                    this.shot_key(ev, window, cx);
                }
            }))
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
