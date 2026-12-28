//! Installed, Updates and Activity: the table pages of the design system.
//!
//! Installed and Updates are virtualised `list`s under a fixed column header; their
//! sort/filter result is cached in [`Lists`] and only rebuilt when [`Store::lists_rev`], the
//! filter or the sort changes. Activity is a short, session-long page and scrolls as a whole.

mod system;

use std::{cmp::Ordering, collections::HashSet, sync::LazyLock};

use emporio_core::{
    App, Block, InstalledRef, RefKey, RefKind, Scope, Update, fwupd,
    install::Origin,
    overrides::Target,
    sysupdate::State,
    transaction::{Op, split_update_id},
};
use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, Entity, InteractiveElement, IntoElement,
    KeyDownEvent, ListAlignment, ListState, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, anchored, deferred, div, list, px,
};

use crate::{
    app::{Emporio, PAGE_PAD, Page},
    input::{self, InputState, TextChanged},
    store::{Finished, Job, JobState, Outcome, Store, is_system_op, unix_now},
    theme::{FiguresExt, Theme, WidthClass, metric, text, weight},
    widgets::{self, Kind, TagSize, TagState, Tone},
};

/// Extra inset of a row's content from the page padding, so a selected row's tint has room.
const ROW_IN: f32 = 8.;
const ROW_H: f32 = 64.;
const GAP: f32 = 12.;
const W_VERSION: f32 = 150.;
const W_SIZE: f32 = 84.;
const W_SOURCE: f32 = 150.;
const W_TAG: f32 = 96.;
const W_MORE: f32 = 32.;
const W_STATUS: f32 = 120.;
const W_TIME: f32 = 56.;

// ───────────────────────────── state ─────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SortKey {
    Name,
    Version,
    Size,
    Source,
}

/// One line of the installed list: a letter header or a ref (index into `Store::installed`),
/// then the header of the apps included with the system and those apps (their position in
/// `Store::system_apps`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Group(char),
    Row(usize),
    SystemGroup,
    System(usize),
}

/// Identity of an installed ref across reloads.
#[derive(Clone, PartialEq, Eq, Hash)]
struct RefId {
    scope: Scope,
    id: String,
    branch: String,
}

impl RefId {
    fn of(r: &InstalledRef) -> Self {
        Self {
            scope: r.scope,
            id: r.id.clone(),
            branch: r.branch.clone(),
        }
    }

    fn of_update(u: &Update) -> Self {
        Self {
            scope: u.scope,
            id: u.id.clone(),
            branch: u.branch.clone(),
        }
    }

    fn is(&self, r: &InstalledRef) -> bool {
        self.scope == r.scope && self.id == r.id && self.branch == r.branch
    }

    /// The ref this row is about, for the lookups that tell its state apart from the other
    /// copies of the same app.
    fn key(&self) -> RefKey {
        RefKey::new(self.scope, &self.id, &self.branch)
    }
}

type InstalledSig = (u64, String, SortKey, bool, bool);

/// Page-local state of the three list pages.
pub struct Lists {
    pub filter: Entity<InputState>,
    sort: SortKey,
    ascending: bool,
    installed_sig: Option<InstalledSig>,
    entries: Vec<Entry>,
    /// Count and size of the refs of the shown kind, before filtering.
    kind_count: usize,
    kind_size: u64,
    /// Every ref of the shown kind has a computed size.
    kind_size_known: bool,
    installed_state: ListState,
    selected: Option<RefId>,
    /// The selected app included with the system, by id (at most one of the two is set).
    selected_system: Option<String>,
    /// Apps included with the system, before filtering.
    system_count: usize,
    menu: Option<RefId>,
    cols: Cols,
    update_sig: Option<u64>,
    /// Indices into `Store::updates`, by app name.
    update_rows: Vec<usize>,
    updates_state: ListState,
    selected_update: Option<RefId>,
    notes: HashSet<RefId>,
    _subscriptions: Vec<Subscription>,
}

/// Which optional columns fit.
#[derive(Clone, Copy)]
struct Cols {
    version: bool,
    size: bool,
    source: bool,
}

impl Lists {
    /// Closes the row menu; says whether one was open.
    pub fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    pub fn new(cx: &mut Context<Emporio>) -> Self {
        let filter = input::new_state(cx);
        let subscriptions = vec![cx.subscribe(&filter, |_, _, _: &TextChanged, cx| cx.notify())];
        let state = || ListState::new(0, ListAlignment::Top, px(600.));
        Self {
            filter,
            sort: SortKey::Name,
            ascending: true,
            installed_sig: None,
            entries: Vec::new(),
            kind_count: 0,
            kind_size: 0,
            kind_size_known: true,
            installed_state: state(),
            selected: None,
            selected_system: None,
            system_count: 0,
            menu: None,
            cols: Cols {
                version: true,
                size: true,
                source: true,
            },
            update_sig: None,
            update_rows: Vec::new(),
            updates_state: state(),
            selected_update: None,
            notes: HashSet::new(),
            _subscriptions: subscriptions,
        }
    }

    fn rebuild_installed(&mut self, s: &Store, query: &str, runtimes: bool) {
        struct Key {
            ix: usize,
            name: String,
            version: String,
            size: u64,
            source: String,
        }
        let mut count = 0;
        let mut size = 0;
        let mut known = true;
        let mut rows: Vec<Key> = Vec::new();
        for (ix, r) in s.installed.iter().enumerate() {
            if (r.kind == RefKind::Runtime) != runtimes {
                continue;
            }
            count += 1;
            let meta = s.ref_meta.get(&r.commit);
            match meta {
                Some(m) => size += m.size,
                None => known = false,
            }
            let name = s.name_of(&r.id);
            if !query.is_empty() {
                let app = s.known_app(&r.id);
                let hit = name.to_lowercase().contains(query)
                    || r.id.to_lowercase().contains(query)
                    || app.is_some_and(|a| {
                        a.summary.to_lowercase().contains(query)
                            || a.developer
                                .as_deref()
                                .is_some_and(|d| d.to_lowercase().contains(query))
                    });
                if !hit {
                    continue;
                }
            }
            rows.push(Key {
                ix,
                name: name.to_lowercase(),
                version: version_of(r, meta.and_then(|m| m.version.as_deref())),
                size: meta.map_or(0, |m| m.size),
                source: source_text(s, r),
            });
        }
        let by_name = |a: &Key, b: &Key| a.name.cmp(&b.name).then(a.ix.cmp(&b.ix));
        rows.sort_by(|a, b| {
            let ord = match self.sort {
                SortKey::Name => a.name.cmp(&b.name),
                SortKey::Version => natural_cmp(&a.version, &b.version),
                SortKey::Size => a.size.cmp(&b.size),
                SortKey::Source => a.source.cmp(&b.source),
            };
            let ord = if self.ascending { ord } else { ord.reverse() };
            ord.then_with(|| by_name(a, b))
        });
        let mut entries = Vec::with_capacity(rows.len() + 32);
        let mut letter = None;
        for row in &rows {
            if self.sort == SortKey::Name {
                let l = row
                    .name
                    .chars()
                    .next()
                    .filter(|c| c.is_alphabetic())
                    .map_or('#', |c| c.to_uppercase().next().unwrap_or(c));
                if letter != Some(l) {
                    entries.push(Entry::Group(l));
                    letter = Some(l);
                }
            }
            entries.push(Entry::Row(row.ix));
        }
        self.push_system(s, query, runtimes, &mut entries);
        self.kind_count = count;
        self.kind_size = size;
        self.kind_size_known = known;
        if entries != self.entries {
            let state = &self.installed_state;
            if entries.len() == self.entries.len() {
                state.remeasure();
            } else {
                // Keep the scroll position across a filter keystroke or a reload.
                let top = state.logical_scroll_top();
                state.reset(entries.len());
                state.scroll_to(gpui::ListOffset {
                    item_ix: top.item_ix.min(entries.len().saturating_sub(1)),
                    offset_in_item: top.offset_in_item,
                });
            }
            self.entries = entries;
        }
    }

    fn sort_by(&mut self, key: SortKey) {
        if self.sort == key {
            self.ascending = !self.ascending;
        } else {
            self.sort = key;
            self.ascending = key != SortKey::Size;
        }
    }
}

// ───────────────────────────── helpers ─────────────────────────────

fn scope_label(scope: Scope) -> String {
    match scope {
        Scope::User => emporio_core::fl!("lists-scope-user"),
        Scope::System => emporio_core::fl!("lists-scope-system"),
    }
}

/// The version to show: what the deploy says, else a runtime's branch.
fn version_of(r: &InstalledRef, shipped: Option<&str>) -> String {
    match (shipped, r.kind) {
        (Some(v), _) => v.to_string(),
        (None, RefKind::Runtime) => r.branch.clone(),
        (None, RefKind::App) => String::new(),
    }
}

/// `Flathub · System`; a ref installed from a file has no remote worth naming.
fn source_text(s: &Store, r: &InstalledRef) -> String {
    match s.origin_of(r) {
        Origin::File => emporio_core::fl!("lists-from-file"),
        _ => {
            let remote = s
                .remotes
                .iter()
                .find(|x| x.scope == r.scope && x.name == r.origin)
                .and_then(|x| x.title.clone())
                .unwrap_or_else(|| r.origin.clone());
            if remote.is_empty() {
                scope_label(r.scope)
            } else {
                format!("{remote} · {}", scope_label(r.scope))
            }
        }
    }
}

/// Numbers inside strings compare by value: `1.9` < `1.10`.
fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> impl Iterator<Item = (bool, &str)> {
        let mut rest = s;
        std::iter::from_fn(move || {
            let first = rest.chars().next()?;
            let digit = first.is_ascii_digit();
            let end = rest
                .find(|c: char| c.is_ascii_digit() != digit)
                .unwrap_or(rest.len());
            let (head, tail) = rest.split_at(end);
            rest = tail;
            Some((digit, head))
        })
    }
    let (mut x, mut y) = (chunks(a), chunks(b));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some((true, p)), Some((true, q))) => {
                let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                let ord = p.len().cmp(&q.len()).then_with(|| p.cmp(q));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some((_, p)), Some((_, q))) => {
                let ord = p.cmp(q);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

/// `developer · summary` of a catalog entry; never the app id.
fn subtitle(app: Option<&App>) -> String {
    let Some(app) = app else {
        return String::new();
    };
    [app.developer.as_deref().unwrap_or(""), app.summary.as_str()]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Seconds `zone`'s clock is ahead of UTC at the instant `unix`.
fn offset_in(zone: &jiff::tz::TimeZone, unix: i64) -> i64 {
    jiff::Timestamp::from_second(unix).map_or(0, |at| i64::from(zone.to_offset(at).seconds()))
}

/// `unix` as seconds on the local clock, with the offset in force at that instant.
pub(crate) fn local(unix: i64) -> i64 {
    static ZONE: LazyLock<jiff::tz::TimeZone> = LazyLock::new(jiff::tz::TimeZone::system);
    unix + offset_in(&ZONE, unix)
}

/// `14:32` in local time.
pub(crate) fn clock(unix: i64) -> String {
    let day_secs = local(unix).rem_euclid(86_400);
    format!("{:02}:{:02}", day_secs / 3600, day_secs % 3600 / 60)
}

/// Whole local days between `unix` and `now`.
pub(crate) fn days_ago(unix: i64, now: i64) -> i64 {
    local(now).div_euclid(86_400) - local(unix).div_euclid(86_400)
}

/// `Today`, `Yesterday`, else the date.
fn day_label(unix: i64, now: i64) -> String {
    match days_ago(unix, now) {
        0 => emporio_core::fl!("lists-today"),
        1 => emporio_core::fl!("lists-yesterday"),
        _ => widgets::date(local(unix)),
    }
}

/// The app an operation is about, when it is about exactly one.
fn op_id(op: &Op) -> Option<&str> {
    match op {
        Op::Install { id, .. }
        | Op::InstallRef { id, .. }
        | Op::InstallBundle { id, .. }
        | Op::Reinstall { id, .. }
        | Op::InstallRuntime { id, .. }
        | Op::Uninstall { id, .. } => Some(id),
        Op::Update { ids, .. } if ids.len() == 1 => Some(split_update_id(&ids[0]).0),
        _ => None,
    }
}

fn op_scope(op: &Op) -> Scope {
    match op {
        Op::Install { scope, .. }
        | Op::Update { scope, .. }
        | Op::Uninstall { scope, .. }
        | Op::InstallRef { scope, .. }
        | Op::InstallBundle { scope, .. }
        | Op::Reinstall { scope, .. }
        | Op::InstallRuntime { scope, .. }
        | Op::RemoteAdd { scope, .. }
        | Op::RemoteDelete { scope, .. }
        | Op::RemoteEnable { scope, .. } => *scope,
        // The OS belongs to the system, whatever the installation.
        Op::SystemUpdate { .. }
        | Op::SystemVacuum { .. }
        | Op::SystemFollow
        | Op::SystemFeature { .. }
        | Op::RpmOstreeUpgrade => Scope::System,
        // The distributor's apps go into the system installation.
        Op::Preinstall { .. } => Scope::System,
        // So is the firmware.
        Op::FirmwareInstall { .. }
        | Op::FirmwareVerify { .. }
        | Op::FirmwareActivate { .. }
        | Op::FirmwareUnlock { .. }
        | Op::FirmwareRemoteEnable { .. }
        | Op::FirmwareRefresh { .. }
        | Op::FirmwareClearResults { .. } => Scope::System,
    }
}

/// Past and progressive verb of an operation.
fn op_verbs(op: &Op) -> (String, String) {
    match op {
        Op::Update { .. } | Op::SystemUpdate { .. } | Op::SystemFollow | Op::RpmOstreeUpgrade => (
            emporio_core::fl!("lists-verb-updated"),
            emporio_core::fl!("lists-verb-updating"),
        ),
        Op::Uninstall { .. } | Op::RemoteDelete { .. } | Op::SystemVacuum { .. } => (
            emporio_core::fl!("lists-verb-removed"),
            emporio_core::fl!("lists-verb-removing"),
        ),
        Op::RemoteAdd { .. } => (
            emporio_core::fl!("lists-verb-added"),
            emporio_core::fl!("lists-verb-adding"),
        ),
        Op::RemoteEnable { .. }
        | Op::SystemFeature { .. }
        | Op::FirmwareRemoteEnable { .. }
        | Op::FirmwareActivate { .. }
        | Op::FirmwareUnlock { .. }
        | Op::FirmwareClearResults { .. } => (
            emporio_core::fl!("lists-verb-changed"),
            emporio_core::fl!("lists-verb-changing"),
        ),
        Op::FirmwareInstall { .. } => (
            emporio_core::fl!("lists-verb-updated"),
            emporio_core::fl!("lists-verb-updating"),
        ),
        Op::FirmwareVerify { .. } => (
            emporio_core::fl!("lists-verb-verified"),
            emporio_core::fl!("lists-verb-verifying"),
        ),
        Op::FirmwareRefresh { .. } => (
            emporio_core::fl!("lists-verb-refreshed"),
            emporio_core::fl!("lists-verb-refreshing"),
        ),
        _ => (
            emporio_core::fl!("lists-verb-installed"),
            emporio_core::fl!("lists-verb-installing"),
        ),
    }
}

/// A failure in plain words when it is one we know, else what `flatpak` said.
fn plain_error(raw: &str) -> String {
    let low = raw.to_lowercase();
    let known = if low.contains("no space left") || low.contains("not enough disk space") {
        Some(emporio_core::fl!("lists-err-disk"))
    } else if low.contains("not authorized")
        || low.contains("authorization")
        || low.contains("dismissed")
        || low.contains("polkit")
    {
        Some(emporio_core::fl!("lists-err-auth"))
    } else if low.contains("could not resolve host")
        || low.contains("network is unreachable")
        || low.contains("temporary failure in name resolution")
    {
        Some(emporio_core::fl!("lists-err-network"))
    } else if low.contains("checksum") {
        Some(emporio_core::fl!("lists-err-checksum"))
    } else if low.contains("failed to connect") || low.contains("connection refused") {
        Some(emporio_core::fl!("lists-err-repo"))
    } else {
        None
    };
    known.unwrap_or_else(|| raw.trim().to_string())
}

fn cols_for(window: &Window) -> Cols {
    let avail =
        f32::from(window.viewport_size().width) - WidthClass::of(window).sidebar() - 2. * PAGE_PAD;
    Cols {
        version: avail >= 560.,
        size: avail >= 700.,
        source: avail >= 860.,
    }
}

/// Title, muted count line, and page actions on the right.
fn title_row(
    title: String,
    count: Option<String>,
    actions: Vec<AnyElement>,
    t: &Theme,
) -> impl IntoElement {
    // Wraps rather than squeezes: with the actions beside them, the count shrank to an
    // ellipsis on a narrow window. The actions move to a line of their own instead.
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap_x_3()
        .gap_y_2()
        .min_h(px(72.))
        .py_2()
        .px(px(PAGE_PAD))
        .child(
            div()
                .flex()
                .flex_grow(1.0)
                .min_w_0()
                .items_baseline()
                .gap_3()
                .child(
                    div()
                        .flex_none()
                        .text_size(text::XL)
                        .font_weight(weight::STRONG)
                        .text_color(t.fg)
                        .child(title.to_string()),
                )
                .children(count.map(|c| {
                    div()
                        .truncate()
                        .text_size(text::BASE)
                        .text_color(t.muted)
                        .child(c)
                })),
        )
        .children((!actions.is_empty()).then(|| {
            div()
                .flex()
                .items_center()
                .gap_3()
                .ml_auto()
                .children(actions)
        }))
}

/// The skeleton of a list that is still loading.
fn skeleton_rows(t: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .px(px(PAGE_PAD + ROW_IN))
        .children((0..8).map(|ix| widgets::skeleton_row(ix, t.panel, t)))
        .into_any_element()
}

fn column_header(
    cells: Vec<AnyElement>,
    show: &[bool],
    trailing: f32,
    t: &Theme,
) -> impl IntoElement {
    let _ = show;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(GAP))
        .h(px(28.))
        .mx(px(PAGE_PAD))
        .px(px(ROW_IN))
        .border_b_1()
        .border_color(t.border_soft)
        .child(div().flex_none().w(px(metric::ICON_SM)))
        .children(cells)
        .child(div().flex_none().w(px(trailing)))
}

fn header_label(label: &str, t: &Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(text::MICRO)
        .font_weight(weight::STRONG)
        .text_color(t.muted)
        .child(label.to_string())
}

/// A sortable column header; the arrow shows on the active one.
fn sort_header(
    label: &str,
    key: SortKey,
    lists: &Lists,
    right: bool,
    t: &Theme,
    cx: &mut Context<Emporio>,
) -> gpui::Stateful<gpui::Div> {
    let active = lists.sort == key;
    let mut el = header_label(label, t);
    if right {
        el = el.justify_end();
    }
    if active {
        el = el.text_color(t.fg).child(widgets::icon(
            if lists.ascending {
                "arrow-up"
            } else {
                "chevron-down"
            },
            11.,
            t.fg,
        ));
    }
    let hover = t.fg;
    widgets::focusable(
        el.id(("sort", key as usize))
            .cursor_pointer()
            .hover(move |s| s.text_color(hover)),
        t,
    )
    .on_click(cx.listener(move |this, _, _, cx| {
        this.lists.sort_by(key);
        cx.notify();
    }))
}

fn fixed(w: f32) -> gpui::Div {
    div().flex_none().w(px(w))
}

/// The cell of a row's tag. Grows with a long label ("Riavvio necessario") instead of letting
/// it run over the column before.
fn tag_cell() -> gpui::Div {
    div().flex().flex_none().justify_end().min_w(px(W_TAG))
}

impl Emporio {
    fn ref_icon(
        &mut self,
        id: &str,
        name: &str,
        size: f32,
        cx: &mut Context<Self>,
        t: &Theme,
    ) -> AnyElement {
        let path = self.store.update(cx, |s, cx| {
            let icon = s.known_app(id).and_then(|a| a.icon.clone());
            s.icon(icon.as_ref(), cx)
        });
        widgets::app_icon(path, name, size, t)
    }

    // ───────────────────────────── Installed ─────────────────────────────

    pub fn render_installed(
        &mut self,
        window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.blocked(cx);
        let runtimes = self.show_runtimes;
        let query = self.lists.filter.read(cx).as_str().trim().to_lowercase();
        self.lists.cols = cols_for(window);
        let store = self.store.clone();
        let (ready, busy) = {
            let s = store.read(cx);
            let sig = (
                s.lists_rev,
                query.clone(),
                self.lists.sort,
                self.lists.ascending,
                runtimes,
            );
            if self.lists.installed_sig.as_ref() != Some(&sig) {
                self.lists.rebuild_installed(s, &query, runtimes);
                self.lists.installed_sig = Some(sig);
            }
            (s.ready, s.ref_meta_busy)
        };
        let lists = &self.lists;
        let count = if !ready {
            None
        } else {
            let shown = lists
                .entries
                .iter()
                .filter(|e| matches!(e, Entry::Row(_) | Entry::System(_)))
                .count();
            let n = lists.kind_count + lists.system_count;
            let mut text = match (query.is_empty(), runtimes) {
                (true, false) => emporio_core::fl!("lists-apps-count", count = n),
                (true, true) => emporio_core::fl!("lists-runtimes-count", count = n),
                (false, false) => {
                    emporio_core::fl!("lists-apps-count-of", shown = shown, count = n)
                }
                (false, true) => {
                    emporio_core::fl!("lists-runtimes-count-of", shown = shown, count = n)
                }
            };
            if n > 0 && lists.kind_size_known && !busy {
                text.push_str(&format!(
                    " · {}",
                    emporio_core::fl!("lists-on-disk", size = widgets::bytes(lists.kind_size))
                ));
            }
            Some(text)
        };

        let focused = input::is_focused(&lists.filter, window, cx);
        let filter = widgets::field_frame(focused, metric::H_CONTROL, t)
            .w(px(240.))
            .min_w(px(140.))
            .child(widgets::icon("search", 16., t.muted))
            .child(div().flex_1().min_w_0().child(input::field(
                "installed-filter",
                &lists.filter,
                &if runtimes {
                    emporio_core::fl!("lists-filter-runtimes")
                } else {
                    emporio_core::fl!("lists-filter-apps")
                },
                t,
            )))
            .into_any_element();
        let kinds = widgets::segmented(
            "installed-kind",
            &[
                &emporio_core::fl!("lists-tab-apps"),
                &emporio_core::fl!("lists-tab-runtimes"),
            ],
            usize::from(runtimes),
            t,
            {
                let this = cx.entity();
                move |ix, _, cx| {
                    this.update(cx, |this, cx| {
                        this.show_runtimes = ix == 1;
                        cx.notify();
                    })
                }
            },
        )
        .into_any_element();
        let title = title_row(
            emporio_core::fl!("lists-installed"),
            count,
            vec![filter, kinds],
            t,
        );

        let body: AnyElement = if !ready {
            skeleton_rows(t)
        } else if lists.kind_count + lists.system_count == 0 {
            let (icon, title, hint) = if runtimes {
                (
                    "package",
                    emporio_core::fl!("lists-empty-runtimes-title"),
                    emporio_core::fl!("lists-empty-runtimes-hint"),
                )
            } else {
                (
                    "installed",
                    emporio_core::fl!("lists-empty-apps-title"),
                    emporio_core::fl!("lists-empty-apps-hint"),
                )
            };
            let action = (!runtimes).then(|| {
                widgets::button(
                    "browse",
                    &emporio_core::fl!("lists-browse"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Explore, cx)))
                .into_any_element()
            });
            widgets::empty_state(icon, &title, &hint, action, t).into_any_element()
        } else if lists.entries.is_empty() {
            let action =
                widgets::button(
                    "clear-filter",
                    &emporio_core::fl!("lists-clear-filter"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.lists.filter.update(cx, |f, cx| f.emplace("", cx))
                }))
                .into_any_element();
            widgets::empty_state(
                "search",
                &if runtimes {
                    emporio_core::fl!("lists-no-match-runtimes", query = query.clone())
                } else {
                    emporio_core::fl!("lists-no-match-apps", query = query.clone())
                },
                "",
                Some(action),
                t,
            )
            .into_any_element()
        } else {
            list(
                lists.installed_state.clone(),
                cx.processor(|this, ix, window, cx| this.installed_item(ix, window, cx)),
            )
            .flex_1()
            .w_full()
            .into_any_element()
        };

        let header = (ready && lists.kind_count + lists.system_count > 0).then(|| {
            let mut cells: Vec<AnyElement> = vec![
                sort_header(
                    &emporio_core::fl!("lists-col-name"),
                    SortKey::Name,
                    lists,
                    false,
                    t,
                    cx,
                )
                .flex_1()
                .min_w_0()
                .into_any_element(),
            ];
            let c = lists.cols;
            if c.version {
                cells.push(
                    sort_header(
                        &emporio_core::fl!("lists-col-version"),
                        SortKey::Version,
                        lists,
                        false,
                        t,
                        cx,
                    )
                    .w(px(W_VERSION))
                    .flex_none()
                    .into_any_element(),
                );
            }
            if c.size {
                cells.push(
                    sort_header(
                        &emporio_core::fl!("lists-col-size"),
                        SortKey::Size,
                        lists,
                        true,
                        t,
                        cx,
                    )
                    .w(px(W_SIZE))
                    .flex_none()
                    .into_any_element(),
                );
            }
            if c.source {
                cells.push(
                    sort_header(
                        &emporio_core::fl!("lists-col-source"),
                        SortKey::Source,
                        lists,
                        false,
                        t,
                        cx,
                    )
                    .w(px(W_SOURCE))
                    .flex_none()
                    .into_any_element(),
                );
            }
            column_header(cells, &[], W_TAG + W_MORE + GAP, t)
        });
        // The system's recommendations sit above the column header, so they show on an empty
        // list too.
        let header = match (self.preinstall_card(t, cx), header) {
            (None, header) => header.map(IntoElement::into_any_element),
            (card, header) => Some(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .children(card)
                    .children(header)
                    .into_any_element(),
            ),
        };
        let _ = blocked;
        page(title, header, body)
    }

    fn installed_item(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = window;
        let t = Theme::get(cx);
        match self.lists.entries.get(ix).copied() {
            Some(Entry::Group(letter)) => div()
                .flex()
                .items_end()
                .h(px(32.))
                .pb(px(4.))
                .px(px(PAGE_PAD + ROW_IN))
                .text_size(text::XS)
                .font_weight(weight::STRONG)
                .text_color(t.muted)
                .child(letter.to_string())
                .into_any_element(),
            Some(Entry::Row(i)) => self.installed_row(ix, i, &t, cx),
            Some(Entry::SystemGroup) => self.system_group(&t),
            Some(Entry::System(i)) => self.system_row(i, ix, &t, cx),
            None => div().into_any_element(),
        }
    }

    fn installed_row(
        &mut self,
        ix: usize,
        i: usize,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.blocked(cx);
        let store = self.store.clone();
        let (
            r,
            name,
            sub,
            shipped,
            new_version,
            state,
            in_catalog,
            size,
            source,
            from_file,
            failed_op,
        ) = {
            let s = store.read(cx);
            let Some(r) = s.installed.get(i).cloned() else {
                return div().h(px(ROW_H)).into_any_element();
            };
            let key = RefId::of(&r).key();
            let app = s.known_app_of(&key);
            let sub = match r.kind {
                RefKind::App => subtitle(app),
                RefKind::Runtime => emporio_core::fl!("lists-runtime-sub", arch = r.arch.clone()),
            };
            let meta = s.ref_meta.get(&r.commit);
            let shipped = meta.and_then(|m| m.version.clone());
            let new_version = s.update_for(&key).and_then(|_| {
                app.and_then(|a| a.releases.first())
                    .map(|rel| rel.version.clone())
            });
            let state = s.tag_state(&key);
            let failed_op = (state == TagState::Failed)
                .then(|| {
                    s.history
                        .iter()
                        .rev()
                        .find(|f| matches!(f.outcome, Outcome::Failed(_)) && f.op.touches(&key))
                        .map(|f| (f.op.clone(), f.title.clone()))
                })
                .flatten();
            (
                r.clone(),
                s.name_of(&r.id),
                sub,
                shipped,
                new_version,
                state,
                s.known_app_of(&key).is_some(),
                meta.map(|m| m.size),
                source_text(s, &r),
                s.origin_of(&r) == Origin::File,
                failed_op,
            )
        };
        let cols = self.lists.cols;
        let rid = RefId::of(&r);
        let selected = self.lists.selected.as_ref() == Some(&rid);
        let menu_open = self.lists.menu.as_ref() == Some(&rid);
        let is_app = r.kind == RefKind::App;
        let has_page = is_app && in_catalog;
        let icon = self.ref_icon(&r.id, &name, metric::ICON_SM, cx, t);

        // Version: `5.2 → 5.3` when an update brings a different one.
        let installed_v = version_of(&r, shipped.as_deref());
        let version = match new_version.filter(|n| *n != installed_v && !installed_v.is_empty()) {
            Some(new) => div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().text_color(t.muted).child(installed_v))
                .child(widgets::icon("chevron-right", 11., t.meta))
                .child(div().text_color(t.fg).child(new)),
            None => div().text_color(t.fg_2).child(installed_v),
        };

        let behind = if selected { t.accent_tint } else { t.panel };
        let tag = if is_app || state != TagState::Open {
            let (id, scope, branch, title_name) =
                (r.id.clone(), r.scope, r.branch.clone(), name.clone());
            let tag = widgets::tag(
                ("itag", ix),
                state,
                TagSize::Sm,
                behind,
                blocked
                    .clone()
                    .filter(|_| matches!(state, TagState::Update { .. } | TagState::Failed)),
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                match state {
                    TagState::Open => this.store.update(cx, |s, cx| s.launch(&id, scope, cx)),
                    TagState::Update { .. } => this.enqueue(
                        Op::update_ref(&id, &branch, scope),
                        emporio_core::fl!("lists-updating-title", name = title_name.clone()),
                        cx,
                    ),
                    TagState::Failed => {
                        if let Some((op, title)) = failed_op.clone() {
                            this.enqueue(op, title, cx);
                        }
                    }
                    _ => {}
                }
            }));
            Some(tag.into_any_element())
        } else {
            None
        };

        let more = self.row_menu(ix, &r, &name, has_page, menu_open, blocked, t, cx);

        let mut inner = div()
            .id(("inst", ix))
            .relative()
            .flex()
            .items_center()
            .gap(px(GAP))
            .h_full()
            .px(px(ROW_IN))
            .rounded(px(metric::RADIUS_TAG))
            .border_1()
            .border_color(if selected {
                t.accent
            } else {
                crate::theme::clear()
            })
            .when_bg(selected, t.accent_tint)
            .child(icon)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BASE)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(sub),
                    ),
            );
        if cols.version {
            inner = inner.child(
                fixed(W_VERSION)
                    .truncate()
                    .text_size(text::XS)
                    .mono()
                    .child(version),
            );
        }
        if cols.size {
            inner = inner.child(
                fixed(W_SIZE)
                    .flex()
                    .justify_end()
                    .text_size(text::XS)
                    .mono()
                    .text_color(t.muted)
                    .children(size.map(widgets::bytes)),
            );
        }
        if cols.source {
            inner = inner.child(fixed(W_SOURCE).flex().items_center().child(if from_file {
                widgets::status_badge(
                    Some("file-plus"),
                    &emporio_core::fl!("lists-from-file"),
                    Tone::Info,
                    t,
                )
                .into_any_element()
            } else {
                div()
                    .truncate()
                    .text_size(text::SM)
                    .text_color(t.muted)
                    .child(source)
                    .into_any_element()
            }));
        }
        inner = inner.child(tag_cell().children(tag)).child(more);
        if !selected {
            inner = inner.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(ROW_IN))
                    .right(px(ROW_IN))
                    .h(px(1.))
                    .bg(t.border_soft),
            );
            let hover = t.surface_2;
            inner = inner.hover(move |s| s.bg(hover));
        }
        let inner = inner.on_click(cx.listener(move |this, _, _, cx| {
            this.lists.selected = Some(rid.clone());
            this.lists.selected_system = None;
            this.lists.menu = None;
            if has_page {
                this.open_app_of(&rid.key(), cx);
            } else {
                cx.notify();
            }
        }));
        let inner = if has_page {
            inner.cursor_pointer()
        } else {
            inner
        };
        div()
            .h(px(ROW_H))
            .px(px(PAGE_PAD))
            .child(inner)
            .into_any_element()
    }

    /// The ⋯ button of a row and, when open, its menu.
    #[allow(clippy::too_many_arguments)]
    fn row_menu(
        &mut self,
        ix: usize,
        r: &InstalledRef,
        name: &str,
        has_page: bool,
        open: bool,
        blocked: Option<SharedString>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rid = RefId::of(r);
        let button = widgets::icon_button(
            ("more", ix),
            "dots",
            &emporio_core::fl!("lists-more"),
            None,
            t,
        );
        let button = Self::menu_trigger(button, open, cx, {
            let rid = rid.clone();
            move |this, show, _| {
                this.lists.menu = show.then(|| rid.clone());
                this.lists.selected = Some(rid.clone());
            }
        });
        let mut wrap = div().relative().flex_none().child(button);
        if open {
            let item = |id: &'static str, icon: &'static str, label: &str, color: gpui::Rgba| {
                let hover = t.surface_3;
                div()
                    .id((id, ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(32.))
                    .px_2()
                    .rounded(px(metric::RADIUS_XS))
                    .text_size(text::SM)
                    .text_color(color)
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .hover(move |s| s.bg(hover))
                    .child(widgets::icon(icon, 16., color))
                    .child(label.to_string())
            };
            let (id, scope, branch) = (r.id.clone(), r.scope, r.branch.clone());
            let mut menu = div()
                .flex()
                .flex_col()
                .min_w(px(200.))
                .p_1()
                .rounded(px(metric::RADIUS_MD))
                .bg(t.surface_2)
                .border_1()
                .border_color(t.border)
                .shadow(t.shadow_pop.to_vec())
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.lists.menu = None;
                    cx.notify();
                }));
            if r.kind == RefKind::App {
                let id = id.clone();
                menu = menu.child(
                    item(
                        "m-open",
                        "play",
                        &emporio_core::fl!("lists-menu-open"),
                        t.fg,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.lists.menu = None;
                        this.store.update(cx, |s, cx| s.launch(&id, scope, cx));
                    })),
                );
            }
            if has_page {
                let key = rid.key();
                menu = menu.child(
                    item(
                        "m-details",
                        "info",
                        &emporio_core::fl!("lists-menu-details"),
                        t.fg,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.lists.menu = None;
                        this.open_app_of(&key, cx);
                    })),
                );
            }
            if r.kind == RefKind::App {
                let (id, key) = (id.clone(), rid.key());
                menu = menu.child(
                    item(
                        "m-perms",
                        "lock",
                        &emporio_core::fl!("lists-menu-permissions"),
                        t.fg,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.lists.menu = None;
                        this.open_permissions(Target::App(id.clone()), Some(key.clone()), cx);
                    })),
                );
            }
            {
                let id = id.clone();
                menu = menu.child(
                    item(
                        "m-copy",
                        "copy",
                        &emporio_core::fl!("lists-menu-copy-id"),
                        t.fg,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.lists.menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(id.clone()));
                        cx.notify();
                    })),
                );
            }
            let remove = item(
                "m-remove",
                "close",
                &emporio_core::fl!("lists-menu-remove"),
                if blocked.is_some() { t.meta } else { t.danger },
            );
            let title = emporio_core::fl!("lists-removing-title", name = name);
            // An app is confirmed, with the choice about its data; a runtime has none.
            let ask = (r.kind == RefKind::App).then(|| (rid.key(), name.to_string()));
            menu = menu.child(match blocked {
                Some(reason) => widgets::with_tooltip(remove, reason),
                None => remove.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.lists.menu = None;
                    match &ask {
                        Some((key, name)) => this.ask_uninstall(key.clone(), name.clone(), cx),
                        None => this.enqueue(
                            Op::Uninstall {
                                id: id.clone(),
                                branch: branch.clone(),
                                scope,
                                delete_data: false,
                            },
                            title.clone(),
                            cx,
                        ),
                    }
                })),
            });
            wrap = wrap.child(
                div().absolute().right_0().top(px(34.)).child(deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .snap_to_window()
                        .child(menu),
                )),
            );
        }
        wrap.into_any_element()
    }

    // ───────────────────────────── Updates ─────────────────────────────

    pub fn render_updates(
        &mut self,
        window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.blocked(cx);
        self.lists.cols = cols_for(window);
        let store = self.store.clone();
        let os_count = store.read(cx).system_update_count();
        let os_row = self.os_row(t, cx);
        let fw_rows = self.firmware_rows(t, cx);
        let fw_count = fw_rows.len();
        let fw_total: u64 = store
            .read(cx)
            .firmware_updates()
            .iter()
            .map(|(_, r)| r.size)
            .sum();
        let fw_sized = store
            .read(cx)
            .firmware_updates()
            .iter()
            .all(|(_, r)| r.size > 0);
        let other_count = os_count + fw_count;
        let (
            count,
            total,
            all_sized,
            checking,
            error,
            flatpak,
            ready,
            checked,
            any_file,
            running_all,
        ) = {
            let s = store.read(cx);
            if self.lists.update_sig != Some(s.lists_rev) {
                let mut rows: Vec<usize> = (0..s.updates.len()).collect();
                rows.sort_by_cached_key(|&i| s.name_of(&s.updates[i].id).to_lowercase());
                self.lists.update_rows = rows;
                self.lists.update_sig = Some(s.lists_rev);
                let (state, n) = (&self.lists.updates_state, self.lists.update_rows.len());
                if n == state.item_count() {
                    state.remeasure();
                } else {
                    // A finished job bumps `lists_rev` several times: keep the scroll position.
                    let top = state.logical_scroll_top();
                    state.reset(n);
                    state.scroll_to(gpui::ListOffset {
                        item_ix: top.item_ix.min(n.saturating_sub(1)),
                        offset_in_item: top.offset_in_item,
                    });
                }
            }
            (
                s.updates.len(),
                s.updates
                    .iter()
                    .filter_map(|u| u.download_size)
                    .sum::<u64>(),
                s.updates.iter().all(|u| u.download_size.is_some()),
                s.updates_checking,
                s.updates_error.clone(),
                s.flatpak,
                s.ready,
                s.updates_checked,
                s.installed.iter().any(|r| s.origin_of(r) == Origin::File),
                s.jobs.iter().find_map(|j| match (&j.op, &j.state) {
                    (Op::Update { ids, .. }, JobState::Running { percent, .. })
                        if ids.is_empty() =>
                    {
                        Some(percent.unwrap_or(0))
                    }
                    _ => None,
                }),
            )
        };

        let recheck = widgets::button(
            "recheck",
            &if checking {
                emporio_core::fl!("lists-checking")
            } else {
                emporio_core::fl!("lists-check-now")
            },
            Kind::Default,
            blocked
                .clone()
                .or(checking.then(|| emporio_core::fl!("lists-already-checking").into())),
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.reload_updates(cx))))
        .into_any_element();
        let mut actions = vec![recheck];
        if count + other_count > 0 {
            actions.push(match running_all {
                Some(percent) => widgets::tag(
                    "update-all-running",
                    TagState::Installing {
                        percent,
                        updating: true,
                    },
                    TagSize::Md,
                    t.panel,
                    None,
                    t,
                )
                .into_any_element(),
                None => widgets::button(
                    "update-all",
                    &emporio_core::fl!("lists-update-all"),
                    Kind::Primary,
                    blocked.clone(),
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, |s, cx| s.enqueue_update_all(cx))
                }))
                .into_any_element(),
            });
        }
        let summary = (count + other_count > 0).then(|| {
            let mut text = emporio_core::fl!(
                "lists-updates-count",
                count = ((count + other_count) as i64)
            );
            if all_sized && fw_sized && os_count == 0 {
                text.push_str(&format!(" · {}", widgets::bytes(total + fw_total)));
            }
            text
        });
        let title = title_row(emporio_core::fl!("lists-updates"), summary, actions, t);

        let mut banner = None;
        if let Some(e) = &error {
            banner = Some(
                widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("lists-check-failed"),
                    e,
                    Vec::new(),
                    PAGE_PAD,
                    t,
                )
                .into_any_element(),
            );
        }

        let body: AnyElement = if count == 0 && (os_row.is_some() || fw_count > 0) {
            div().flex_1().into_any_element()
        } else if count == 0 {
            if ready && !flatpak {
                widgets::empty_state(
                    "updates",
                    &emporio_core::fl!("lists-cannot-check"),
                    &widgets::no_flatpak(),
                    None,
                    t,
                )
                .into_any_element()
            } else if checking || !ready {
                skeleton_rows(t)
            } else if error.is_some() {
                widgets::empty_state(
                    "updates",
                    &emporio_core::fl!("lists-unknown-title"),
                    &emporio_core::fl!("lists-unknown-hint"),
                    None,
                    t,
                )
                .into_any_element()
            } else {
                let hint = checked.map_or(String::new(), last_checked);
                let hint = if any_file {
                    format!("{hint} {}", emporio_core::fl!("lists-file-no-updates-hint"))
                        .trim()
                        .to_string()
                } else {
                    hint
                };
                widgets::empty_state(
                    "check",
                    &emporio_core::fl!("lists-up-to-date"),
                    &hint,
                    None,
                    t,
                )
                .into_any_element()
            }
        } else {
            list(
                self.lists.updates_state.clone(),
                cx.processor(|this, ix, _, cx| this.update_item(ix, cx)),
            )
            .flex_1()
            .w_full()
            .into_any_element()
        };

        let c = self.lists.cols;
        let header = (count > 0 || os_row.is_some() || fw_count > 0).then(|| {
            let mut cells: Vec<AnyElement> = vec![
                header_label(&emporio_core::fl!("lists-col-name"), t)
                    .flex_1()
                    .min_w_0()
                    .into_any_element(),
            ];
            if c.version {
                cells.push(
                    header_label(&emporio_core::fl!("lists-col-version"), t)
                        .w(px(W_VERSION))
                        .flex_none()
                        .into_any_element(),
                );
            }
            if c.size {
                cells.push(
                    header_label(&emporio_core::fl!("lists-col-update-size"), t)
                        .w(px(W_SIZE + 16.))
                        .flex_none()
                        .justify_end()
                        .into_any_element(),
                );
            }
            column_header(cells, &[], W_TAG + W_MORE + GAP, t)
        });
        let footer_note = (count > 0 && any_file)
            .then(|| widgets::note(emporio_core::fl!("lists-file-no-updates"), t));
        let mut content = div().flex().flex_col().flex_1().min_h_0();
        content = content
            .child(title)
            .children(banner)
            .children(header)
            .children(os_row)
            .children(fw_rows)
            .child(body)
            .children(footer_note.map(|n| div().flex_none().px(px(PAGE_PAD)).py_2().child(n)));
        content.into_any_element()
    }

    /// The "Operating system" row above the app updates: the OS mark, what changes, and the
    /// tag of what to do. `None` when the OS has nothing to do.
    fn os_row(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, mark, from, to, notes, tag) = {
            let s = self.store.read(cx);
            let st = s.system.state.as_ref()?;
            let tag = s.system_tag(false)?;
            let (from, to) = match &st.status.state {
                State::Available(v) | State::Downloaded(v) | State::Interrupted(v) => {
                    (st.status.current.clone(), Some(v.clone()))
                }
                State::RestartNeeded(v) => (st.booted.clone(), Some(v.clone())),
                State::Incomplete(v) => (Some(v.clone()), None),
                State::UpToDate => return None,
            };
            let notes = to
                .as_ref()
                .and_then(|to| st.versions.iter().find(|v| v.version == *to))
                .and_then(|v| v.changelog_urls.first().cloned());
            (s.os_name(), s.os_mark(), from, to, notes, tag)
        };
        let cols = self.lists.cols;
        let version = match (from, to) {
            (Some(old), Some(new)) => div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().text_color(t.muted).child(old))
                .child(widgets::icon("chevron-right", 11., t.meta))
                .child(div().text_color(t.fg).child(new)),
            (None, Some(v)) | (Some(v), None) => div().text_color(t.fg).child(v),
            (None, None) => div(),
        };
        let tag = widgets::tag("os-utag", tag, TagSize::Sm, t.panel, None, t).on_click(
            cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.press_os_tag(cx);
            }),
        );
        let more: AnyElement = match notes {
            Some(url) => widgets::icon_button(
                "os-unotes",
                "book",
                &emporio_core::fl!("os-release-notes"),
                None,
                t,
            )
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                crate::markdown::open_external(&url, cx);
            }))
            .into_any_element(),
            None => fixed(W_MORE).into_any_element(),
        };
        let mut row = div()
            .id("os-urow")
            .relative()
            .flex()
            .items_center()
            .gap(px(GAP))
            .h(px(ROW_H))
            .px(px(ROW_IN))
            .cursor_pointer()
            .child(crate::system::os_mark(&mark, metric::ICON_SM, t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BASE)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(emporio_core::fl!("os-updates-sub")),
                    ),
            );
        // Image versions are long (`20261210.1237 → 20261210.1304`) and the OS has no
        // download size, so the version takes the size column's room too.
        if cols.version {
            let w = if cols.size {
                W_VERSION + GAP + W_SIZE + 16.
            } else {
                W_VERSION
            };
            row = row.child(
                fixed(w)
                    .truncate()
                    .text_size(text::XS)
                    .mono()
                    .child(version),
            );
        } else if cols.size {
            row = row.child(fixed(W_SIZE + 16.));
        }
        row = row
            .child(tag_cell().child(tag))
            .child(more)
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(ROW_IN))
                    .right(px(ROW_IN))
                    .h(px(1.))
                    .bg(t.border_soft),
            )
            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::System, cx)));
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w_full()
                .px(px(PAGE_PAD))
                .child(row)
                .into_any_element(),
        )
    }

    /// A row per device that has a firmware update: what it is, current → new, the size, and
    /// the tag. Pressing a row opens the device.
    fn firmware_rows(&mut self, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let cols = self.lists.cols;
        type Row = (
            fwupd::Device,
            fwupd::Release,
            Option<TagState>,
            Option<String>,
        );
        let updates: Vec<Row> = {
            let s = self.store.read(cx);
            s.firmware_updates()
                .iter()
                .map(|(d, r)| {
                    let tag = s.firmware_tag(&d.id, false);
                    let failure = s.firmware_failure(&d.id).map(str::to_owned);
                    (d.clone(), r.clone(), tag, failure)
                })
                .collect()
        };
        let mut rows = Vec::new();
        for (ix, (d, r, tag, failure)) in updates.into_iter().enumerate() {
            let failed = failure.is_some();
            let mut sub = div().flex().items_center().gap_2().min_w_0().child(
                div()
                    .truncate()
                    .text_size(text::SM)
                    .text_color(if failed { t.danger } else { t.muted })
                    .child(if let Some(why) = failure {
                        why
                    } else if d.vendor.is_empty() {
                        emporio_core::fl!("fw-updates-sub")
                    } else {
                        emporio_core::fl!("fw-updates-sub-vendor", vendor = d.vendor.as_str())
                    }),
            );
            if d.flags.needs_reboot() && !failed {
                sub = sub.child(widgets::status_badge(
                    Some("refresh"),
                    &emporio_core::fl!("fw-tag-reboot"),
                    Tone::Info,
                    t,
                ));
            }
            let id = d.id.clone();
            let tag_el = match tag {
                Some(state) => {
                    let id = d.id.clone();
                    widgets::tag(("fw-utag", ix), state, TagSize::Sm, t.panel, None, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.press_firmware_tag(&id, cx);
                        }))
                        .into_any_element()
                }
                None => div().into_any_element(),
            };
            let mut row = div()
                .id(("fw-urow", ix))
                .relative()
                .flex()
                .items_center()
                .gap(px(GAP))
                .h(px(ROW_H))
                .px(px(ROW_IN))
                .cursor_pointer()
                .child(crate::firmware::device_tile(
                    crate::firmware::device_icon(&d),
                    metric::ICON_SM,
                    t,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .truncate()
                                .text_size(text::BASE)
                                .font_weight(weight::STRONG)
                                .text_color(t.fg)
                                .child(d.name.clone()),
                        )
                        .child(sub),
                );
            if cols.version {
                row = row.child(
                    fixed(W_VERSION)
                        .truncate()
                        .text_size(text::XS)
                        .mono()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().text_color(t.muted).child(d.version.clone()))
                                .child(widgets::icon("chevron-right", 11., t.meta))
                                .child(div().text_color(t.fg).child(r.version.clone())),
                        ),
                );
            }
            if cols.size {
                row = row.child(
                    fixed(W_SIZE + 16.)
                        .flex()
                        .justify_end()
                        .text_size(text::XS)
                        .text_color(t.muted)
                        .num()
                        .child(if r.size > 0 {
                            widgets::bytes(r.size)
                        } else {
                            String::new()
                        }),
                );
            }
            row = row
                .child(tag_cell().child(tag_el))
                .child(fixed(W_MORE))
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left(px(ROW_IN))
                        .right(px(ROW_IN))
                        .h(px(1.))
                        .bg(t.border_soft),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.open_firmware_device(&id, cx)));
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w_full()
                    .px(px(PAGE_PAD))
                    .child(row)
                    .into_any_element(),
            );
        }
        rows
    }

    fn update_item(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::get(cx);
        let blocked = self.blocked(cx);
        let store = self.store.clone();
        let Some(&i) = self.lists.update_rows.get(ix) else {
            return div().into_any_element();
        };
        let (u, name, sub, installed_v, new_v, notes, state) = {
            let s = store.read(cx);
            let Some(u) = s.updates.get(i).cloned() else {
                return div().into_any_element();
            };
            let key = RefId::of_update(&u).key();
            let app = s.known_app_of(&key);
            let installed = s
                .installed
                .iter()
                .find(|r| r.scope == u.scope && r.id == u.id && r.branch == u.branch);
            let installed_v = installed
                .map(|r| {
                    version_of(
                        r,
                        s.ref_meta.get(&r.commit).and_then(|m| m.version.as_deref()),
                    )
                })
                .filter(|v| !v.is_empty());
            let release = app
                .and_then(|a| a.releases.first())
                .filter(|rel| installed_v.as_deref() != Some(rel.version.as_str()));
            let new_v = release.map(|rel| rel.version.clone());
            let notes = release
                .filter(|rel| !rel.description.is_empty())
                .map(|rel| (rel.version.clone(), rel.description.clone()));
            let sub = match u.kind {
                RefKind::App => subtitle(app),
                RefKind::Runtime => emporio_core::fl!("lists-runtime-sub", arch = u.arch.clone()),
            };
            (
                u.clone(),
                s.name_of(&u.id),
                sub,
                installed_v,
                new_v,
                notes,
                s.tag_state(&key),
            )
        };
        let rid = RefId::of_update(&u);
        let selected = self.lists.selected_update.as_ref() == Some(&rid);
        let expanded = notes.is_some() && self.lists.notes.contains(&rid);
        let cols = self.lists.cols;
        let icon = self.ref_icon(&u.id, &name, metric::ICON_SM, cx, &t);
        let busy = !matches!(state, TagState::Update { .. });

        let version = match (installed_v, new_v) {
            (Some(old), Some(new)) => div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().text_color(t.muted).child(old))
                .child(widgets::icon("chevron-right", 11., t.meta))
                .child(div().text_color(t.fg).child(new)),
            (None, Some(new)) => div().text_color(t.fg).child(new),
            (Some(old), None) => div().text_color(t.muted).child(old),
            (None, None) => div(),
        };

        let (id, branch, scope, title) = (
            u.id.clone(),
            u.branch.clone(),
            u.scope,
            emporio_core::fl!("lists-updating-title", name = name.clone()),
        );
        let tag = widgets::tag(
            ("utag", ix),
            if busy {
                state
            } else {
                TagState::Update { solid: false }
            },
            TagSize::Sm,
            if selected { t.accent_tint } else { t.panel },
            blocked.clone().filter(|_| !busy),
            &t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            if matches!(state, TagState::Update { .. }) {
                this.enqueue(Op::update_ref(&id, &branch, scope), title.clone(), cx);
            }
        }));

        let more: AnyElement = if notes.is_some() {
            let rid = rid.clone();
            widgets::icon_button(
                ("notes", ix),
                if expanded {
                    "chevron-up"
                } else {
                    "chevron-down"
                },
                &if expanded {
                    emporio_core::fl!("lists-hide-notes")
                } else {
                    emporio_core::fl!("lists-show-notes")
                },
                None,
                &t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                if !this.lists.notes.remove(&rid) {
                    this.lists.notes.insert(rid.clone());
                }
                this.lists.updates_state.remeasure_items(ix..ix + 1);
                cx.notify();
            }))
            .into_any_element()
        } else {
            fixed(W_MORE).into_any_element()
        };

        let mut row = div()
            .id(("urow", ix))
            .relative()
            .flex()
            .items_center()
            .gap(px(GAP))
            .h(px(ROW_H))
            .px(px(ROW_IN))
            .rounded(px(metric::RADIUS_TAG))
            .border_1()
            .border_color(if selected {
                t.accent
            } else {
                crate::theme::clear()
            })
            .when_bg(selected, t.accent_tint)
            .child(icon)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BASE)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(sub),
                    ),
            );
        if cols.version {
            row = row.child(
                fixed(W_VERSION)
                    .truncate()
                    .text_size(text::XS)
                    .mono()
                    .child(version),
            );
        }
        if cols.size {
            row = row.child(
                fixed(W_SIZE + 16.)
                    .flex()
                    .justify_end()
                    .text_size(text::XS)
                    .mono()
                    .text_color(t.muted)
                    .children(u.download_size.map(widgets::bytes)),
            );
        }
        row = row.child(tag_cell().child(tag)).child(more);
        if !selected && !expanded {
            row = row.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(ROW_IN))
                    .right(px(ROW_IN))
                    .h(px(1.))
                    .bg(t.border_soft),
            );
        }
        let is_app = u.kind == RefKind::App;
        let click_rid = rid.clone();
        let row = row.on_click(cx.listener(move |this, _, _, cx| {
            this.lists.selected_update = Some(click_rid.clone());
            let key = click_rid.key();
            if is_app && this.store.read(cx).known_app_of(&key).is_some() {
                this.open_app_of(&key, cx);
            } else {
                cx.notify();
            }
        }));

        let mut col = div().flex().flex_col().w_full().px(px(PAGE_PAD)).child(row);
        if let (true, Some((version, blocks))) = (expanded, notes) {
            col = col.child(release_notes(&version, &blocks, &t));
        }
        if !busy {
            let grants = self.update_grants_note(ix, &u, blocked, &t, cx);
            col = col.children(grants.map(|g| div().pb_2().child(g)));
        }
        col.into_any_element()
    }

    // ───────────────────────────── Activity ─────────────────────────────

    pub fn render_queue(
        &mut self,
        _window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let store = self.store.clone();
        let now = unix_now();
        struct Active {
            id: u64,
            name: String,
            icon_id: Option<String>,
            system: bool,
            firmware: bool,
            cancellable: bool,
            detail: String,
            tag: TagState,
        }
        let (active, history, running, queued) = {
            let s = store.read(cx);
            let mut position = 0;
            let mut active = Vec::new();
            let (mut running, mut queued) = (0, 0);
            let mut jobs: Vec<&Job> = s.jobs.iter().filter(|j| j.active()).collect();
            jobs.sort_by_key(|j| matches!(j.state, JobState::Queued));
            for j in jobs {
                let (verbs, scope) = (op_verbs(&j.op), scope_label(op_scope(&j.op)));
                let (detail, tag) = match &j.state {
                    JobState::Running {
                        step,
                        percent,
                        speed,
                    } => {
                        running += 1;
                        let mut parts =
                            vec![step.clone().unwrap_or_else(|| format!("{}…", verbs.1))];
                        parts.extend(speed.clone());
                        let tag = match j.op {
                            Op::Uninstall { .. } => TagState::Removing,
                            _ => TagState::Installing {
                                percent: percent.unwrap_or(0),
                                updating: matches!(
                                    j.op,
                                    Op::Update { .. }
                                        | Op::SystemUpdate { download: true, .. }
                                        | Op::RpmOstreeUpgrade
                                ),
                            },
                        };
                        (parts.join(" · "), tag)
                    }
                    _ => {
                        queued += 1;
                        position += 1;
                        (
                            emporio_core::fl!("lists-waiting", scope = scope),
                            TagState::Queued {
                                position: Some(position),
                            },
                        )
                    }
                };
                let icon_id = op_id(&j.op).map(str::to_string);
                active.push(Active {
                    id: j.id,
                    name: icon_id
                        .as_deref()
                        .map_or_else(|| j.title.clone(), |id| s.name_of(id)),
                    icon_id,
                    system: is_system_op(&j.op),
                    firmware: j.op.is_firmware(),
                    cancellable: j.cancellable(),
                    detail,
                    tag,
                });
            }
            let history: Vec<(Finished, String, Option<String>, bool)> = s
                .history
                .iter()
                .rev()
                .map(|f| {
                    let id = op_id(&f.op).map(str::to_string);
                    let name = id
                        .as_deref()
                        .map_or_else(|| f.title.clone(), |id| s.name_of(id));
                    let remote = match &f.op {
                        Op::Install { remote, scope, .. }
                        | Op::Reinstall { remote, scope, .. }
                        | Op::InstallRuntime { remote, scope, .. } => s
                            .remotes
                            .iter()
                            .find(|r| r.scope == *scope && r.name == *remote)
                            .and_then(|r| r.title.clone())
                            .or_else(|| Some(remote.clone())),
                        _ => None,
                    };
                    let can_open =
                        f.op.target()
                            .is_some_and(|key| s.installed_app(&key).is_some())
                            && !matches!(f.op, Op::Uninstall { .. });
                    (f.clone(), name, remote, can_open)
                })
                .collect();
            (active, history, running, queued)
        };

        let mut count = Vec::new();
        if running > 0 {
            count.push(emporio_core::fl!("lists-running-count", count = running));
        }
        if queued > 0 {
            count.push(emporio_core::fl!("lists-queued-count", count = queued));
        }
        let title = title_row(
            emporio_core::fl!("lists-activity"),
            (!count.is_empty()).then(|| count.join(" · ")),
            Vec::new(),
            t,
        );

        let mut body = div()
            .id("activity")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(PAGE_PAD))
            .pb(px(PAGE_PAD));

        if active.is_empty() && history.is_empty() {
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(title)
                .child(widgets::empty_state(
                    "activity",
                    &emporio_core::fl!("lists-activity-empty-title"),
                    &emporio_core::fl!("lists-activity-empty-hint"),
                    None,
                    t,
                ))
                .into_any_element();
        }

        if !active.is_empty() {
            let mut card = div()
                .flex()
                .flex_col()
                .rounded(px(metric::RADIUS_MD))
                .bg(t.surface)
                .px(px(PAGE_PAD / 2.));
            let last = active.len() - 1;
            for (ix, job) in active.into_iter().enumerate() {
                let icon = match &job.icon_id {
                    _ if job.firmware => crate::firmware::device_tile("chip", metric::ICON_MD, t),
                    _ if job.system => {
                        crate::system::os_mark(&store.read(cx).os_mark(), metric::ICON_MD, t)
                    }
                    Some(id) => self.ref_icon(id, &job.name, metric::ICON_MD, cx, t),
                    None => widgets::app_icon(None, &job.name, metric::ICON_MD, t),
                };
                let id = job.id;
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(GAP + 4.))
                    .h(px(80.))
                    .child(icon)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::BASE)
                                    .font_weight(weight::STRONG)
                                    .text_color(t.fg)
                                    .child(job.name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::SM)
                                    .text_color(t.muted)
                                    .child(job.detail),
                            ),
                    )
                    .child(widgets::tag(
                        ("job-tag", ix),
                        job.tag,
                        TagSize::Xl,
                        t.surface,
                        None,
                        t,
                    ))
                    .children(job.cancellable.then(|| {
                        widgets::button(
                            ("cancel", ix),
                            &emporio_core::fl!("lists-cancel"),
                            Kind::Ghost,
                            None,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.cancel(id, cx))
                        }))
                    }));
                if ix != last {
                    row = row.border_b_1().border_color(t.border_soft);
                }
                card = card.child(row);
            }
            body = body
                .child(widgets::section_header(
                    &emporio_core::fl!("lists-running"),
                    None,
                    t,
                ))
                .child(card);
        }

        if !history.is_empty() {
            let clear = widgets::button(
                "clear-history",
                &emporio_core::fl!("lists-clear-history"),
                Kind::Ghost,
                None,
                t,
            )
            .on_click(
                cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.clear_finished(cx))),
            )
            .into_any_element();
            body = body.child(div().mt(px(24.)).child(widgets::section_header(
                &emporio_core::fl!("lists-history"),
                Some(clear),
                t,
            )));
            let mut day: Option<String> = None;
            for (ix, (f, name, remote, can_open)) in history.into_iter().enumerate() {
                let label = day_label(f.at, now);
                if day.as_deref() != Some(label.as_str()) {
                    body = body.child(
                        div()
                            .pt(px(12.))
                            .pb(px(4.))
                            .text_size(text::SM)
                            .font_weight(weight::STRONG)
                            .text_color(t.muted)
                            .child(label.clone()),
                    );
                    day = Some(label);
                }
                body = body.child(self.history_row(ix, &f, name, remote, can_open, t, cx));
            }
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(title)
            .child(body)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn history_row(
        &mut self,
        ix: usize,
        f: &Finished,
        name: String,
        remote: Option<String>,
        can_open: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (past, _) = op_verbs(&f.op);
        let (status_icon, status, tone) = match &f.outcome {
            Outcome::Done => ("check", past.clone(), t.success),
            Outcome::Failed(_) => ("warning", emporio_core::fl!("lists-failed"), t.danger),
            Outcome::Cancelled => ("close", emporio_core::fl!("lists-cancelled"), t.muted),
        };
        let scope = op_scope(&f.op);
        let (detail, detail_color, raw) = match &f.outcome {
            // fwupd jobs already fail in words of our own.
            Outcome::Failed(e) if f.op.is_firmware() => (e.clone(), t.fg_2, Some(e.clone())),
            Outcome::Failed(e) => (plain_error(e), t.fg_2, Some(e.clone())),
            Outcome::Cancelled => (emporio_core::fl!("lists-cancelled-detail"), t.muted, None),
            Outcome::Done => (
                [remote, Some(scope_label(scope))]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
                t.muted,
                None,
            ),
        };
        let icon = match op_id(&f.op) {
            _ if f.op.is_firmware() => crate::firmware::device_tile("chip", metric::ICON_SM, t),
            _ if is_system_op(&f.op) => {
                crate::system::os_mark(&self.store.read(cx).os_mark(), metric::ICON_SM, t)
            }
            Some(id) => self.ref_icon(id, &name, metric::ICON_SM, cx, t),
            None => widgets::app_icon(None, &name, metric::ICON_SM, t),
        };
        let tag = match &f.outcome {
            Outcome::Failed(_) => {
                let (op, title) = (f.op.clone(), f.title.clone());
                Some(
                    widgets::tag(
                        ("hist-tag", ix),
                        TagState::Failed,
                        TagSize::Sm,
                        t.panel,
                        None,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.enqueue(op.clone(), title.clone(), cx)
                    }))
                    .into_any_element(),
                )
            }
            Outcome::Done if can_open => {
                let id = op_id(&f.op).unwrap_or_default().to_string();
                Some(
                    widgets::tag(
                        ("hist-tag", ix),
                        TagState::Open,
                        TagSize::Sm,
                        t.panel,
                        None,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.launch(&id, scope, cx))
                    }))
                    .into_any_element(),
                )
            }
            _ => None,
        };
        let mut text_el = div()
            .id(("hist-detail", ix))
            .text_size(text::SM)
            .text_color(detail_color)
            .line_clamp(2)
            .child(detail);
        if let Some(raw) = raw {
            text_el = widgets::with_tooltip(text_el, raw);
        }
        div()
            .flex()
            .items_center()
            .gap(px(GAP))
            .min_h(px(ROW_H))
            .py_2()
            .border_b_1()
            .border_color(t.border_soft)
            .child(
                fixed(W_STATUS)
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(text::SM)
                    .font_weight(weight::STRONG)
                    .text_color(tone)
                    .child(widgets::icon(status_icon, 16., tone))
                    .child(status),
            )
            .child(icon)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BASE)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(name),
                    )
                    .child(text_el),
            )
            .child(
                fixed(W_TIME)
                    .text_size(text::SM)
                    .text_color(t.meta)
                    .num()
                    .child(clock(f.at)),
            )
            .child(tag_cell().children(tag))
            .into_any_element()
    }

    // ───────────────────────────── keyboard ─────────────────────────────

    /// Up/Down/Home/End/PageUp/PageDown move the selection of Installed and Updates, Enter
    /// opens the app page, Ctrl+Enter runs the row's tag.
    pub fn list_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let installed = match self.page() {
            Page::Installed => true,
            Page::Updates => false,
            _ => return,
        };
        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        if mods.alt || mods.platform || (mods.control && key != "enter") {
            return;
        }
        let filter_focused = input::is_focused(&self.lists.filter, window, cx);
        if filter_focused {
            if key == "down" && installed {
                self.step(1, installed, window, cx);
            }
            return;
        }
        if input::is_focused(&self.search, window, cx) {
            return;
        }
        match key {
            "down" => self.step(1, installed, window, cx),
            "up" => self.step(-1, installed, window, cx),
            "pagedown" => self.step(8, installed, window, cx),
            "pageup" => self.step(-8, installed, window, cx),
            "home" => self.step(isize::MIN / 2, installed, window, cx),
            "end" => self.step(isize::MAX / 2, installed, window, cx),
            // A focused button, header or switch takes Enter itself: its click comes on
            // key-up, after which this would already have left the page.
            "enter" if !mods.modified() && !self.focus.is_focused(window) => return,
            "enter" => self.activate_selected(installed, mods.control, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// Moves the selection by `delta` rows (headers are skipped) and scrolls it into view.
    fn step(&mut self, delta: isize, installed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let s = store.read(cx);
        let l = &mut self.lists;
        // Positions in the list that hold a selectable row.
        let (positions, current): (Vec<usize>, Option<usize>) = if installed {
            let positions: Vec<usize> = l
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| matches!(e, Entry::Row(_) | Entry::System(_)))
                .map(|(p, _)| p)
                .collect();
            let current = positions.iter().position(|&p| match l.entries[p] {
                Entry::Row(i) => s
                    .installed
                    .get(i)
                    .is_some_and(|r| l.selected.as_ref().is_some_and(|sel| sel.is(r))),
                Entry::System(i) => s
                    .system_app_at(i)
                    .is_some_and(|a| l.selected_system.as_deref() == Some(a.id.as_str())),
                Entry::Group(_) | Entry::SystemGroup => false,
            });
            (positions, current)
        } else {
            let positions: Vec<usize> = (0..l.update_rows.len()).collect();
            let current = l.selected_update.as_ref().and_then(|sel| {
                l.update_rows.iter().position(|&i| {
                    s.updates
                        .get(i)
                        .is_some_and(|u| *sel == RefId::of_update(u))
                })
            });
            (positions, current)
        };
        if positions.is_empty() {
            return;
        }
        let next = match current {
            None if delta < 0 && delta > -1000 => positions.len() - 1,
            None => 0,
            Some(c) => (c as isize)
                .saturating_add(delta)
                .clamp(0, positions.len() as isize - 1) as usize,
        };
        let position = positions[next];
        if installed {
            match l.entries[position] {
                Entry::Row(i) => {
                    l.selected = s.installed.get(i).map(RefId::of);
                    l.selected_system = None;
                }
                Entry::System(i) => {
                    l.selected = None;
                    l.selected_system = s.system_app_at(i).map(|a| a.id.clone());
                }
                Entry::Group(_) | Entry::SystemGroup => {}
            }
            // Show the header with the first row of a group.
            let reveal = if position > 0
                && matches!(
                    l.entries[position - 1],
                    Entry::Group(_) | Entry::SystemGroup
                ) {
                position - 1
            } else {
                position
            };
            l.installed_state.scroll_to_reveal_item(reveal);
        } else {
            l.selected_update = s.updates.get(l.update_rows[position]).map(RefId::of_update);
            l.updates_state.scroll_to_reveal_item(position);
        }
        l.menu = None;
        // The keys are the list's again: Enter opens the row, not the control Tab reached.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn activate_selected(&mut self, installed: bool, run_tag: bool, cx: &mut Context<Self>) {
        if installed && let Some(id) = self.lists.selected_system.clone() {
            if run_tag {
                self.store.update(cx, |s, cx| s.launch_system(&id, cx));
            } else {
                self.open_system_app(&id, cx);
            }
            return;
        }
        let store = self.store.clone();
        let s = store.read(cx);
        let target = if installed {
            self.lists
                .selected
                .as_ref()
                .and_then(|sel| s.installed.iter().find(|r| sel.is(r)))
                .map(|r| (r.id.clone(), r.scope, r.branch.clone(), r.kind))
        } else {
            self.lists
                .selected_update
                .as_ref()
                .and_then(|sel| s.updates.iter().find(|u| *sel == RefId::of_update(u)))
                .map(|u| (u.id.clone(), u.scope, u.branch.clone(), u.kind))
        };
        let Some((id, scope, branch, kind)) = target else {
            return;
        };
        let key = RefKey::new(scope, &id, &branch);
        if run_tag {
            let name = s.name_of(&id);
            match s.tag_state(&key) {
                TagState::Update { .. } => self.enqueue(
                    Op::update_ref(&id, &branch, scope),
                    emporio_core::fl!("lists-updating-title", name = name.clone()),
                    cx,
                ),
                TagState::Open if kind == RefKind::App => {
                    self.store.update(cx, |s, cx| s.launch(&id, scope, cx))
                }
                _ => {}
            }
        } else if kind == RefKind::App && s.known_app_of(&key).is_some() {
            self.open_app_of(&key, cx);
        }
    }
}

/// `Last checked at 14:32.` today, else with the day.
fn last_checked(at: i64) -> String {
    let now = unix_now();
    match days_ago(at, now) {
        0 => emporio_core::fl!("lists-last-checked-today", time = clock(at)),
        1 => emporio_core::fl!("lists-last-checked-yesterday", time = clock(at)),
        _ => emporio_core::fl!(
            "lists-last-checked-date",
            day = widgets::date(local(at)),
            time = clock(at)
        ),
    }
}

/// The expanded release notes under an Updates row.
fn release_notes(version: &str, blocks: &[Block], t: &Theme) -> impl IntoElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap_2()
        .mb_2()
        .ml(px(ROW_IN + metric::ICON_SM + GAP))
        .mr(px(ROW_IN))
        .p_3()
        .rounded(px(metric::RADIUS_SM))
        .bg(t.surface)
        .text_size(text::SM)
        .text_color(t.fg_2)
        .child(
            div()
                .font_weight(weight::STRONG)
                .text_color(t.fg)
                .child(emporio_core::fl!("lists-whats-new", version = version)),
        );
    for block in blocks {
        col = col.child(match block {
            Block::Paragraph(p) => div().child(p.clone()),
            Block::List { ordered, items } => {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children(items.iter().enumerate().map(|(n, item)| {
                        let mark = if *ordered {
                            format!("{}.", n + 1)
                        } else {
                            "•".to_string()
                        };
                        div()
                            .flex()
                            .gap_2()
                            .child(div().flex_none().text_color(t.muted).child(mark))
                            .child(div().flex_1().min_w_0().child(item.clone()))
                    }))
            }
        });
    }
    col
}

/// A page: title row, optional sticky column header, then `body`.
fn page(title: impl IntoElement, header: Option<impl IntoElement>, body: AnyElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(title)
        .children(header)
        .child(body)
        .into_any_element()
}

/// `bg` only when `on`: keeps the row's builder chain linear.
trait WhenBg: Styled + Sized {
    fn when_bg(self, on: bool, color: gpui::Rgba) -> Self {
        if on { self.bg(color) } else { self }
    }
}

impl<T: Styled + Sized> WhenBg for T {}

#[cfg(test)]
mod tests {
    use super::offset_in;
    use jiff::tz::TimeZone;

    #[test]
    fn offset_follows_daylight_saving_at_each_instant() {
        let rome = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        // 2026-01-15 12:00 UTC and 2026-07-15 12:00 UTC.
        assert_eq!(offset_in(&rome, 1_768_478_400), 3600);
        assert_eq!(offset_in(&rome, 1_784_116_800), 7200);
    }
}
