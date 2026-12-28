//! The permissions page, Flatseal-style: the user's overrides of one installed app (or of
//! every app), its portal permissions, and what pending updates would newly grant.
//!
//! Every change is written to the override file at once, as `flatpak override --user` would;
//! it applies the next time the app starts.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

use emporio_core::{
    Icon, RefKey, RefKind, Scope, Update, install,
    overrides::{self, Bus, Editor, Flag, Grant, Target},
    permissions::{BusPolicy, FsMode},
    portal::{PERMISSIONS, PortalState},
    safety,
    transaction::{self, Op},
};
use gpui::{
    AnyElement, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px, relative,
};

use crate::{
    app::{Emporio, PAGE_PAD},
    input::{self, InputState},
    portal_store,
    store::{Load, Store},
    theme::{FiguresExt, Theme, metric, text, weight},
    widgets::{self, Kind, Tone},
};

/// (scope, app id, installed commit): an update or a new override makes a new key.
type GrantKey = (Scope, String, String);

/// One change to an override file, applied to what is shown and again to what is on disk.
type Change = Arc<dyn Fn(&mut Editor) + Send + Sync>;

/// What waits to be written to one override file.
struct Queued {
    /// Says which file, and on what base its changes are made.
    editor: Editor,
    changes: Vec<Change>,
    /// Updates to start once the changes are on disk.
    then: Vec<Update>,
}

#[derive(Default)]
pub struct Perms {
    /// Loaded editors, with the commit of the app they were read for.
    editors: HashMap<Target, (String, Load<Arc<Editor>>)>,
    /// The copy of an app whose metadata its editor is built on, when the page it was opened
    /// from is about one copy of several (another installation or branch).
    focus: HashMap<String, RefKey>,
    /// Portal permissions by app id, in [`PERMISSIONS`] order.
    portal: HashMap<String, Load<Arc<Vec<PortalState>>>>,
    /// What each pending app update would grant.
    grants: HashMap<GrantKey, Load<Arc<Vec<Grant>>>>,
    /// The load in flight for each editor; a result of an older one is dropped.
    loads: HashMap<Target, u64>,
    next_load: u64,
    /// Changes waiting to be written, per file, and the files being written now. Writes of
    /// one file run one after the other, and each takes every change queued by then.
    queued: HashMap<Target, Queued>,
    saving: HashSet<Target>,
    /// Portal answers waiting to be stored, the newest per app and permission, and the ones
    /// being stored now; stores of one answer run one after the other.
    portal_queued: HashMap<(String, usize), Option<bool>>,
    portal_saving: HashSet<(String, usize)>,
    pub autostart: crate::autostart::State,
    /// Lookups of what updates would grant, run a few at a time.
    grant_queue: VecDeque<GrantJob>,
    grants_running: usize,
}

/// `flatpak remote-info` runs at most this many at once.
const GRANT_LOOKUPS: usize = 2;

struct GrantJob {
    key: GrantKey,
    installed: emporio_core::InstalledRef,
    remote: String,
}

/// The text fields of the permissions page.
pub struct Inputs {
    pub path: Entity<InputState>,
    pub persistent: Entity<InputState>,
    pub env: Entity<InputState>,
    pub session: Entity<InputState>,
    pub system: Entity<InputState>,
}

impl Inputs {
    pub fn new<T: 'static>(cx: &mut Context<T>) -> Inputs {
        Inputs {
            path: input::new_state(cx),
            persistent: input::new_state(cx),
            env: input::new_state(cx),
            session: input::new_state(cx),
            system: input::new_state(cx),
        }
    }
}

/// The installed app a pending update replaces.
fn updated_ref<'a>(store: &'a Store, update: &Update) -> Option<&'a emporio_core::InstalledRef> {
    store.installed.iter().find(|r| {
        r.kind == RefKind::App
            && r.scope == update.scope
            && r.id == update.id
            && r.branch == update.branch
    })
}

impl Store {
    /// The editor of `target`, loaded on first use and again after the app changed.
    pub fn editor(&mut self, target: &Target, cx: &mut Context<Self>) -> Load<Arc<Editor>> {
        let installed = match target {
            Target::Global => None,
            Target::App(id) => {
                let focused = self
                    .perms
                    .focus
                    .get(id)
                    .and_then(|key| self.installed_app(key));
                match focused.or_else(|| self.installed_app(&RefKey::any(id))) {
                    Some(r) => Some(r.clone()),
                    None => return Load::Failed(emporio_core::fl!("system-perms-not-installed")),
                }
            }
        };
        let commit = installed
            .as_ref()
            .map(|r| r.commit.clone())
            .unwrap_or_default();
        if let Some((loaded_for, state)) = self.perms.editors.get(target)
            && *loaded_for == commit
        {
            return state.clone();
        }
        self.perms
            .editors
            .insert(target.clone(), (commit, Load::Loading));
        self.perms.next_load += 1;
        let load = self.perms.next_load;
        self.perms.loads.insert(target.clone(), load);
        let installations = self.installations.clone();
        let key = target.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let user_dir = install::user_dir()
                        .ok_or_else(|| emporio_core::fl!("system-perms-no-user-install"))?;
                    match &installed {
                        None => Editor::global(&installations, &user_dir),
                        Some(r) => Editor::app(&installations, &user_dir, r),
                    }
                    .map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |s, cx| {
                if s.perms.loads.get(&key) != Some(&load) {
                    return;
                }
                s.perms.loads.remove(&key);
                if let Some((_, state)) = s.perms.editors.get_mut(&key) {
                    *state = match loaded {
                        Ok(editor) => Load::Ready(Arc::new(editor)),
                        Err(e) => Load::Failed(e.to_string()),
                    };
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// Reads `target` again from disk, built on the metadata of `copy` (or of the first
    /// installed copy of the app).
    pub fn focus_permissions(&mut self, target: &Target, copy: Option<RefKey>) {
        if let Target::App(id) = target {
            match copy {
                Some(copy) => self.perms.focus.insert(id.clone(), copy),
                None => self.perms.focus.remove(id),
            };
        }
        self.reload_permissions(target);
    }

    /// Reads `target` again from disk on the next draw: another tool may have changed it.
    pub fn reload_permissions(&mut self, target: &Target) {
        self.perms.editors.remove(target);
        self.perms.loads.remove(target);
        if let Target::App(id) = target {
            self.perms.portal.remove(id);
        }
    }

    /// Applies `change` to the loaded editor of `target` and writes the file.
    pub fn edit_overrides(
        &mut self,
        target: &Target,
        change: impl Fn(&mut Editor) + Send + Sync + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some((_, Load::Ready(editor))) = self.perms.editors.get(target) else {
            return;
        };
        let editor = (**editor).clone();
        self.change_overrides(editor, Arc::new(change), None, cx);
    }

    pub fn reset_overrides(&mut self, target: &Target, cx: &mut Context<Self>) {
        self.edit_overrides(target, Editor::clear, cx);
    }

    /// Shows `change` on `shown` right away and queues it for the file; a failure says so
    /// and reads the file again. `then` is an update to start once the file is written.
    fn change_overrides(
        &mut self,
        mut shown: Editor,
        change: Change,
        then: Option<Update>,
        cx: &mut Context<Self>,
    ) {
        change(&mut shown);
        let target = shown.target.clone();
        let queued = self
            .perms
            .queued
            .entry(target.clone())
            .or_insert_with(|| Queued {
                editor: shown.clone(),
                changes: Vec::new(),
                then: Vec::new(),
            });
        queued.changes.push(change);
        queued.then.extend(then);
        self.editor_saved(shown);
        cx.notify();
        if !self.perms.saving.insert(target.clone()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(Some(Queued {
                    mut editor,
                    changes,
                    then,
                })) = this.update(cx, |s, _| s.perms.queued.remove(&target))
                else {
                    break;
                };
                let (done, written) = cx
                    .background_executor()
                    .spawn(async move {
                        let written =
                            editor.rewrite(|e| changes.iter().for_each(|change| change(e)));
                        (editor, written)
                    })
                    .await;
                let alive = this.update(cx, |s, cx| {
                    if let Err(e) = written {
                        s.notice = Some(emporio_core::fl!(
                            "system-perms-save-failed",
                            error = e.to_string()
                        ));
                        s.reload_permissions(&done.target);
                    } else {
                        // What is on disk, other tools' changes included, unless newer
                        // changes are already on screen.
                        if !s.perms.queued.contains_key(&done.target) {
                            s.editor_saved(done);
                        }
                        for update in then {
                            let title = emporio_core::fl!(
                                "system-perms-updating",
                                name = s.name_of(&update.id)
                            );
                            s.enqueue(
                                Op::update_ref(&update.id, &update.branch, update.scope),
                                title,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
            this.update(cx, |s, _| s.perms.saving.remove(&target)).ok();
        })
        .detach();
    }

    /// Keeps the saved editor and drops what was computed from the old file.
    fn editor_saved(&mut self, editor: Editor) {
        let target = editor.target.clone();
        match &target {
            Target::Global => {
                self.details.forget_local(None);
                self.perms.grants.clear();
                // Every app's base includes the global file.
                self.perms.editors.retain(|t, _| *t == Target::Global);
            }
            Target::App(id) => {
                self.details.forget_local(Some(id));
                self.perms.grants.retain(|(_, app, _), _| app != id);
            }
        }
        if let Some((_, state)) = self.perms.editors.get_mut(&target) {
            // A load still in flight may have read the file as it was before.
            self.perms.loads.remove(&target);
            *state = Load::Ready(Arc::new(editor));
        }
    }

    /// The portal permissions of `id`, read on first use.
    pub fn portal(&mut self, id: &str, cx: &mut Context<Self>) -> Load<Arc<Vec<PortalState>>> {
        if let Some(state) = self.perms.portal.get(id) {
            return state.clone();
        }
        self.perms.portal.insert(id.to_string(), Load::Loading);
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let read = cx
                .background_executor()
                .spawn(async move { portal_store::read(&id) })
                .await;
            this.update(cx, |s, cx| {
                let state = match read {
                    Ok(states) => Load::Ready(Arc::new(states)),
                    Err(e) => Load::Failed(e.to_string()),
                };
                s.perms.portal.insert(key, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// Stores an answer for `PERMISSIONS[index]`; `None` removes it, so the portal asks.
    pub fn set_portal(
        &mut self,
        id: &str,
        index: usize,
        allowed: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        if let Some(Load::Ready(states)) = self.perms.portal.get_mut(id) {
            Arc::make_mut(states)[index] = match allowed {
                None => PortalState::Unset,
                Some(true) => PortalState::Allowed,
                Some(false) => PortalState::Denied,
            };
        }
        let key = (id.to_string(), index);
        self.perms.portal_queued.insert(key.clone(), allowed);
        if self.perms.portal_saving.insert(key.clone()) {
            cx.spawn(async move |this, cx| {
                loop {
                    let Ok(Some(allowed)) =
                        this.update(cx, |s, _| s.perms.portal_queued.remove(&key))
                    else {
                        break;
                    };
                    let id = key.0.clone();
                    let written = cx
                        .background_executor()
                        .spawn(async move { portal_store::write(&id, index, allowed) })
                        .await;
                    if let Err(e) = written {
                        this.update(cx, |s, cx| {
                            s.notice = Some(emporio_core::fl!(
                                "system-perms-portal-save-failed",
                                error = e.to_string()
                            ));
                            s.perms.portal.remove(&key.0);
                            cx.notify();
                        })
                        .ok();
                    }
                }
                this.update(cx, |s, _| s.perms.portal_saving.remove(&key))
                    .ok();
            })
            .detach();
        }
        cx.notify();
    }

    /// What updating an installed app would newly grant, fetched in the background with
    /// `flatpak remote-info`. `None` for runtimes and refs that are not installed.
    pub fn update_grants(
        &mut self,
        update: &Update,
        cx: &mut Context<Self>,
    ) -> Option<Load<Arc<Vec<Grant>>>> {
        if update.kind != RefKind::App {
            return None;
        }
        let installed = updated_ref(self, update)?.clone();
        let key = (
            installed.scope,
            installed.id.clone(),
            installed.commit.clone(),
        );
        if let Some(state) = self.perms.grants.get(&key) {
            return Some(state.clone());
        }
        self.perms.grants.insert(key.clone(), Load::Loading);
        self.perms.grant_queue.push_back(GrantJob {
            key,
            installed,
            remote: update.remote.clone(),
        });
        self.pump_grants(cx);
        Some(Load::Loading)
    }

    /// Starts queued lookups, at most [`GRANT_LOOKUPS`] at a time: each one loads a remote's
    /// summary.
    fn pump_grants(&mut self, cx: &mut Context<Self>) {
        while self.perms.grants_running < GRANT_LOOKUPS
            && let Some(GrantJob {
                key,
                installed,
                remote,
            }) = self.perms.grant_queue.pop_front()
        {
            self.perms.grants_running += 1;
            let installations = self.installations.clone();
            cx.spawn(async move |this, cx| {
                let grants = cx
                    .background_executor()
                    .spawn(async move {
                        let metadata = transaction::remote_metadata(
                            installed.scope,
                            &remote,
                            &installed.flatpak_ref(),
                        )?;
                        overrides::update_grants(&installations, &installed, &metadata)
                    })
                    .await;
                this.update(cx, |s, cx| {
                    let state = match grants {
                        Ok(grants) => Load::Ready(Arc::new(grants)),
                        Err(e) => {
                            log::warn!("new permissions of {}: {e}", key.1);
                            Load::Failed(e.to_string())
                        }
                    };
                    s.perms.grants.insert(key, state);
                    s.perms.grants_running -= 1;
                    s.pump_grants(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
    }

    /// Takes `grants` away in the app's override file through the write queue, then queues the
    /// update once that write has landed, so no older edit can restore them.
    pub fn update_restricted(&mut self, update: &Update, grants: &[Grant], cx: &mut Context<Self>) {
        let Some(installed) = updated_ref(self, update).cloned() else {
            return;
        };
        let target = Target::App(installed.id.clone());
        let update = update.clone();
        let grants = grants.to_vec();
        let change: Change = Arc::new(move |e: &mut Editor| e.restrict(&grants));
        if let Some(editor) = self.current_editor(&target) {
            self.change_overrides(editor, change, Some(update), cx);
            return;
        }
        let installations = self.installations.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let dir = install::user_dir()
                        .ok_or_else(|| emporio_core::fl!("system-perms-no-home"))?;
                    Editor::app(&installations, &dir, &installed).map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |s, cx| {
                // An edit may have been made while the file was being read.
                match s.current_editor(&target).map_or(loaded, Ok) {
                    Ok(editor) => s.change_overrides(editor, change, Some(update), cx),
                    Err(e) => {
                        s.notice =
                            Some(emporio_core::fl!("system-perms-restrict-failed", error = e));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// The editor of `target` as shown, else as queued, if one is in memory.
    fn current_editor(&self, target: &Target) -> Option<Editor> {
        match self.perms.editors.get(target) {
            Some((_, Load::Ready(editor))) => Some((**editor).clone()),
            _ => self.perms.queued.get(target).map(|q| q.editor.clone()),
        }
    }
}

fn fs_mode_label(mode: Option<FsMode>) -> String {
    match mode {
        None => emporio_core::fl!("system-perms-mode-off"),
        Some(FsMode::ReadOnly) => emporio_core::fl!("system-perms-mode-read-only"),
        Some(FsMode::ReadWrite) => emporio_core::fl!("system-perms-mode-read-write"),
        Some(FsMode::Create) => emporio_core::fl!("system-perms-mode-create"),
    }
}

const FS_MODES: [Option<FsMode>; 4] = [
    None,
    Some(FsMode::ReadOnly),
    Some(FsMode::ReadWrite),
    Some(FsMode::Create),
];

const BUS_POLICIES: [BusPolicy; 4] = [
    BusPolicy::None,
    BusPolicy::See,
    BusPolicy::Talk,
    BusPolicy::Own,
];

fn bus_label(policy: BusPolicy) -> String {
    match policy {
        BusPolicy::None => emporio_core::fl!("system-perms-bus-none"),
        BusPolicy::See => emporio_core::fl!("system-perms-bus-see"),
        BusPolicy::Talk => emporio_core::fl!("system-perms-bus-talk"),
        BusPolicy::Own => emporio_core::fl!("system-perms-bus-own"),
    }
}

// ───────────────────── the settings column, shared with Repositories and Account ─────────────────────

/// Width of the readable column of the settings pages.
const COLUMN: f32 = 720.0;

/// The scrolling body of a settings page: one column of at most [`COLUMN`] px.
pub(crate) fn settings_scroll(id: &'static str, body: impl IntoElement) -> AnyElement {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(28.0))
                .px(px(PAGE_PAD))
                .pt(px(4.0))
                .pb(px(40.0))
                .max_w(px(COLUMN + 2.0 * PAGE_PAD))
                .child(body),
        )
        .into_any_element()
}

/// A row of a settings group: label and hint on the left, the control on the right. `mono`
/// sets the label in the identifier face (paths, bus names, variables).
pub(crate) fn setting_row(
    title: impl Into<SharedString>,
    hint: Option<String>,
    mono: bool,
    changed: bool,
    control: AnyElement,
    t: &Theme,
) -> Div {
    let title = div()
        .min_w_0()
        .truncate()
        .text_size(text::BASE)
        .font_weight(weight::MEDIUM)
        .text_color(t.fg)
        .child(title.into());
    let title = if mono {
        title.mono().text_size(text::SM)
    } else {
        title
    };
    let mut label = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(title)
                .children(changed.then(|| {
                    div()
                        .flex_none()
                        .px(px(6.0))
                        .rounded_full()
                        .bg(t.accent_tint)
                        .text_size(text::MICRO)
                        .font_weight(weight::STRONG)
                        .text_color(t.accent_fg)
                        .child(emporio_core::fl!("system-perms-changed"))
                })),
        );
    if let Some(hint) = hint {
        let hint = div()
            .truncate()
            .text_size(text::SM)
            .text_color(t.muted)
            .child(hint);
        label = label.child(if mono { hint.mono() } else { hint });
    }
    div()
        .flex()
        .items_center()
        .gap_4()
        .min_h(px(56.0))
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(t.border_soft)
        .child(label)
        .child(div().flex().flex_none().items_center().child(control))
}

/// A titled group of rows on a surface card; the first row's top border is hidden by the
/// card's. `note` is the one-sentence explanation under the title.
pub(crate) fn settings_group(
    title: &str,
    note: Option<&str>,
    rows: Vec<AnyElement>,
    t: &Theme,
) -> AnyElement {
    let mut heading = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(widgets::section_header(title, None, t));
    if let Some(note) = note {
        heading = heading.child(widgets::note(note.to_string(), t));
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(heading)
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(metric::RADIUS_MD))
                .bg(t.surface)
                .border_1()
                .border_color(t.border_soft)
                .overflow_hidden()
                .child(div().flex().flex_col().mt(px(-1.0)).children(rows)),
        )
        .into_any_element()
}

/// A group standing for rows that are loading: the shape of `n` setting rows.
pub(crate) fn settings_skeleton(title: &str, key: usize, n: usize, t: &Theme) -> AnyElement {
    let rows = (0..n)
        .map(|i| {
            let ix = key * 100 + i;
            div()
                .flex()
                .items_center()
                .gap_4()
                .min_h(px(56.0))
                .px_4()
                .py_3()
                .border_t_1()
                .border_color(t.border_soft)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .child(widgets::skeleton(
                            ("sk-set-a", ix),
                            relative(0.4),
                            12.,
                            4.,
                            t,
                        ))
                        .child(widgets::skeleton(
                            ("sk-set-b", ix),
                            relative(0.6),
                            10.,
                            4.,
                            t,
                        )),
                )
                .child(widgets::skeleton(("sk-set-c", ix), px(28.0), 16., 8., t))
                .into_any_element()
        })
        .collect();
    settings_group(title, None, rows, t)
}

/// Segmented choice: one segment per option, the current one selected.
pub(crate) fn segments<T: Copy + PartialEq + 'static>(
    id: &str,
    options: &[(T, String)],
    current: T,
    on_pick: impl Fn(T, &mut Emporio, &mut Context<Emporio>) + 'static,
    t: &Theme,
    cx: &mut Context<Emporio>,
) -> AnyElement {
    let values: Vec<T> = options.iter().map(|(v, _)| *v).collect();
    let labels: Vec<&str> = options.iter().map(|(_, l)| l.as_str()).collect();
    let selected = values.iter().position(|v| *v == current).unwrap_or(0);
    let this = cx.entity();
    // The parent's id scopes the segments' ids: every row can use the same ones.
    div()
        .id(SharedString::from(id.to_string()))
        .child(widgets::segmented(
            "segment",
            &labels,
            selected,
            t,
            move |ix, _, cx| {
                let value = values[ix];
                this.update(cx, |this, cx| on_pick(value, this, cx));
            },
        ))
        .into_any_element()
}

/// A text field with an Add button; Enter adds too. `on_add` says whether it took the text.
fn add_row(
    id: &'static str,
    state: &Entity<InputState>,
    placeholder: &'static str,
    on_add: impl Fn(String, &mut Emporio, &mut Context<Emporio>) -> bool + 'static,
    window: &Window,
    t: &Theme,
    cx: &mut Context<Emporio>,
) -> AnyElement {
    let on_add = Rc::new(on_add);
    let submit = {
        let (state, on_add) = (state.clone(), on_add.clone());
        move |this: &mut Emporio, cx: &mut Context<Emporio>| {
            let text = state.read(cx).as_str().trim().to_string();
            if text.is_empty() {
                return;
            }
            // A rejected entry stays in the field, to be corrected.
            if on_add(text, this, cx) {
                state.update(cx, |s, cx| s.emplace("", cx));
            }
        }
    };
    let on_enter = submit.clone();
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(56.0))
        .px_4()
        .py_3()
        .border_t_1()
        .border_color(t.border_soft)
        .on_action(cx.listener(move |this, _: &input::Enter, _, cx| on_enter(this, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(input::framed(id, state, placeholder, window, t, cx)),
        )
        .child(
            widgets::button(
                SharedString::from(format!("{id}-add")),
                &emporio_core::fl!("system-perms-add"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| submit(this, cx))),
        )
        .into_any_element()
}

/// A typed entry that failed its check; `false`, so that the field keeps it.
fn reject(this: &mut Emporio, message: &str, cx: &mut Context<Emporio>) -> bool {
    this.store.update(cx, |s, cx| {
        s.notice = Some(message.to_string());
        cx.notify();
    });
    false
}

impl Emporio {
    /// Shows the permissions of `target`, read again from disk. The overrides are the app's, whatever
    /// copy is installed; `copy` says which installed copy (installation and branch) the
    /// metadata they sit on comes from, when the page is about one.
    pub fn open_permissions(
        &mut self,
        target: Target,
        copy: Option<RefKey>,
        cx: &mut Context<Self>,
    ) {
        self.store
            .update(cx, |s, _| s.focus_permissions(&target, copy));
        self.push(crate::app::Page::Permissions(target), cx);
    }

    fn edit(
        &mut self,
        target: &Target,
        change: impl Fn(&mut Editor) + Send + Sync + 'static,
        cx: &mut Context<Self>,
    ) {
        self.store
            .update(cx, |s, cx| s.edit_overrides(target, change, cx));
    }

    pub fn render_permissions(
        &mut self,
        target: &Target,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.store.update(cx, |s, cx| s.editor(target, cx));
        let title = match target {
            Target::Global => emporio_core::fl!("system-perms-title-all"),
            Target::App(id) => emporio_core::fl!(
                "system-perms-title-app",
                name = self.store.read(cx).name_of(id)
            ),
        };
        let changed = matches!(&state, Load::Ready(e) if e.changed());
        let reset_target = target.clone();
        let reset = widgets::button(
            "reset-permissions",
            &emporio_core::fl!("system-perms-reset"),
            Kind::Default,
            (!changed)
                .then(|| SharedString::from(emporio_core::fl!("system-perms-nothing-changed"))),
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if changed {
                this.store
                    .update(cx, |s, cx| s.reset_overrides(&reset_target, cx));
            }
        }));
        let header = self.header(&title, vec![reset.into_any_element()], t, cx);
        let mut banner = None;
        let body = match state {
            Load::Loading => div()
                .flex()
                .flex_col()
                .gap(px(28.0))
                .child(settings_skeleton(
                    &emporio_core::fl!("system-perms-network"),
                    1,
                    3,
                    t,
                ))
                .child(settings_skeleton(
                    &emporio_core::fl!("system-perms-sockets"),
                    2,
                    4,
                    t,
                ))
                .into_any_element(),
            Load::Failed(e) => {
                let retry_target = target.clone();
                let retry = widgets::button(
                    "retry-permissions",
                    &emporio_core::fl!("system-try-again"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.reload_permissions(&retry_target);
                        cx.notify();
                    });
                }));
                banner = Some(widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("system-perms-read-failed"),
                    &e,
                    vec![retry.into_any_element()],
                    PAGE_PAD,
                    t,
                ));
                div().into_any_element()
            }
            Load::Ready(editor) => self.permissions_body(&editor, window, t, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .children(banner)
            .child(settings_scroll("permissions-page", body))
            .into_any_element()
    }

    fn permissions_body(
        &mut self,
        editor: &Arc<Editor>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = editor.target.clone();
        let intro = match &target {
            Target::Global => emporio_core::fl!("system-perms-intro-global"),
            Target::App(_) => emporio_core::fl!("system-perms-intro-app"),
        };
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(widgets::note(intro, t));
        if let Target::App(id) = &target {
            page = page.child(self.app_summary(id, editor, t, cx));
        }
        for flag in Flag::ALL {
            page = page.child(self.flag_card(editor, flag, t, cx));
        }
        page = page.child(self.path_card(editor, window, t, cx));
        page = page.child(self.persistent_card(editor, window, t, cx));
        page = page.child(self.env_card(editor, window, t, cx));
        for bus in [Bus::Session, Bus::System] {
            page = page.child(self.bus_card(editor, bus, window, t, cx));
        }
        match &target {
            Target::App(id) => page = page.child(self.portal_card(id, t, cx)),
            Target::Global => page = page.child(self.app_list(t, cx)),
        }
        page.into_any_element()
    }

    /// The installed apps, each opening its own permissions.
    fn app_list(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut apps: Vec<(String, String, Option<Icon>)> = {
            let s = self.store.read(cx);
            let mut seen = HashSet::new();
            s.installed
                .iter()
                .filter(|r| r.kind == RefKind::App && seen.insert(r.id.clone()))
                .map(|r| {
                    (
                        r.id.clone(),
                        s.name_of(&r.id),
                        s.known_app(&r.id).and_then(|a| a.icon.clone()),
                    )
                })
                .collect()
        };
        apps.sort_by_key(|(_, name, _)| name.to_lowercase());
        if apps.is_empty() {
            return div()
                .flex()
                .flex_col()
                .child(widgets::section_header(
                    &emporio_core::fl!("system-perms-per-app"),
                    None,
                    t,
                ))
                .child(widgets::empty_state(
                    "shield-check",
                    &emporio_core::fl!("system-perms-no-apps"),
                    &emporio_core::fl!("system-perms-no-apps-hint"),
                    None,
                    t,
                ))
                .into_any_element();
        }
        let hover = t.surface_2;
        let rows = apps
            .into_iter()
            .enumerate()
            .map(|(ix, (id, name, icon))| {
                let path = self.store.update(cx, |s, cx| s.icon(icon.as_ref(), cx));
                let open = id.clone();
                widgets::focusable(
                    div()
                        .id(("perm-app", ix))
                        .flex()
                        .items_center()
                        .gap_3()
                        .min_h(px(56.0))
                        .px_4()
                        .border_t_1()
                        .border_color(t.border_soft)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_permissions(Target::App(open.clone()), None, cx)
                        }))
                        .child(widgets::app_icon(path, &name, metric::ICON_XS, t))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(text::BASE)
                                        .font_weight(weight::MEDIUM)
                                        .text_color(t.fg)
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .mono()
                                        .text_size(text::XS)
                                        .text_color(t.muted)
                                        .child(id),
                                ),
                        )
                        .child(widgets::icon("chevron-right", 16., t.muted)),
                    t,
                )
                .into_any_element()
            })
            .collect();
        settings_group(
            &emporio_core::fl!("system-perms-per-app"),
            Some(&emporio_core::fl!("system-perms-per-app-hint")),
            rows,
            t,
        )
    }

    fn flag_card(
        &mut self,
        editor: &Editor,
        flag: Flag,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = editor
            .flag_rows(flag)
            .into_iter()
            .map(|row| {
                let (target, name, on) = (editor.target.clone(), row.name.clone(), !row.value);
                let toggle = widgets::switch(
                    SharedString::from(format!("flag-{}-{}", flag.title(), row.name)),
                    row.value,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let name = name.clone();
                    this.edit(&target, move |e| e.set_flag(flag, &name, on), cx)
                }));
                let (title, hint, mono) = match row.label {
                    Some(label) => (label.to_string(), Some(row.name), false),
                    None => (row.name, None, true),
                };
                setting_row(title, hint, mono, row.changed, toggle.into_any_element(), t)
                    .into_any_element()
            })
            .collect();
        settings_group(&flag.title(), None, rows, t)
    }

    fn path_card(
        &mut self,
        editor: &Editor,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options: Vec<(Option<FsMode>, String)> =
            FS_MODES.iter().map(|m| (*m, fs_mode_label(*m))).collect();
        let mut rows: Vec<AnyElement> = editor
            .path_rows()
            .into_iter()
            .map(|row| {
                let target = editor.target.clone();
                let path = row.path.clone();
                let control = segments(
                    &format!("fs-{}", row.path),
                    &options,
                    row.value,
                    move |mode, this, cx| {
                        let path = path.clone();
                        this.edit(&target, move |e| e.set_path(&path, mode), cx)
                    },
                    t,
                    cx,
                );
                let hint = (row.label != row.path).then(|| row.path.clone());
                setting_row(row.label, hint, false, row.changed, control, t).into_any_element()
            })
            .collect();
        let target = editor.target.clone();
        let inputs = self.perm_inputs.path.clone();
        rows.push(add_row(
            "perm-path",
            &inputs,
            "~/Games, /mnt/data:ro, xdg-download/x:create",
            move |text, this, cx| match overrides::parse_path(&text) {
                Ok((path, mode)) => {
                    this.edit(&target, move |e| e.set_path(&path, Some(mode)), cx);
                    true
                }
                Err(e) => reject(this, &e, cx),
            },
            window,
            t,
            cx,
        ));
        settings_group(
            &emporio_core::fl!("system-perms-filesystem"),
            Some(&emporio_core::fl!("system-perms-filesystem-hint")),
            rows,
            t,
        )
    }

    fn persistent_card(
        &mut self,
        editor: &Editor,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = editor
            .persist_rows()
            .into_iter()
            .map(|row| {
                let control = if row.default {
                    widgets::note(emporio_core::fl!("system-perms-set-by-app"), t)
                        .into_any_element()
                } else {
                    let (target, path) = (editor.target.clone(), row.path.clone());
                    widgets::button(
                        SharedString::from(format!("persist-{}", row.path)),
                        &emporio_core::fl!("system-perms-remove"),
                        Kind::Default,
                        None,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let path = path.clone();
                        this.edit(&target, move |e| e.set_persistent(&path, false), cx)
                    }))
                    .into_any_element()
                };
                setting_row(
                    format!("~/{}", row.path),
                    None,
                    true,
                    row.changed,
                    control,
                    t,
                )
                .into_any_element()
            })
            .collect();
        let target = editor.target.clone();
        let inputs = self.perm_inputs.persistent.clone();
        rows.push(add_row(
            "perm-persistent",
            &inputs,
            ".mozilla",
            move |text, this, cx| match overrides::parse_persistent(&text) {
                Ok(path) => {
                    this.edit(&target, move |e| e.set_persistent(&path, true), cx);
                    true
                }
                Err(e) => reject(this, &e, cx),
            },
            window,
            t,
            cx,
        ));
        settings_group(
            &emporio_core::fl!("system-perms-persistent"),
            Some(&emporio_core::fl!("system-perms-persistent-hint")),
            rows,
            t,
        )
    }

    fn env_card(
        &mut self,
        editor: &Editor,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = editor
            .env_rows()
            .into_iter()
            .map(|row| {
                let (target, name) = (editor.target.clone(), row.name.clone());
                let (label, value): (String, Option<String>) = match (&row.default, &row.value) {
                    // Set by the app and unset by the user: bring it back.
                    (Some(default), None) => (
                        emporio_core::fl!("system-perms-restore"),
                        Some(default.clone()),
                    ),
                    (Some(_), Some(_)) => (emporio_core::fl!("system-perms-unset"), None),
                    (None, _) => (emporio_core::fl!("system-perms-remove"), None),
                };
                let control = widgets::button(
                    SharedString::from(format!("env-{}", row.name)),
                    &label,
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = value.clone();
                    let name = name.clone();
                    this.edit(&target, move |e| e.set_env(&name, value.clone()), cx)
                }))
                .into_any_element();
                let hint = Some(match &row.value {
                    Some(value) => format!("= {value}"),
                    None => emporio_core::fl!("system-perms-env-unset"),
                });
                setting_row(row.name, hint, true, row.changed, control, t).into_any_element()
            })
            .collect();
        let target = editor.target.clone();
        let inputs = self.perm_inputs.env.clone();
        rows.push(add_row(
            "perm-env",
            &inputs,
            "NAME=value",
            move |text, this, cx| match overrides::parse_env(&text) {
                Ok((name, value)) => {
                    this.edit(&target, move |e| e.set_env(&name, Some(value.clone())), cx);
                    true
                }
                Err(e) => reject(this, &e, cx),
            },
            window,
            t,
            cx,
        ));
        settings_group(
            &emporio_core::fl!("system-perms-environment"),
            None,
            rows,
            t,
        )
    }

    fn bus_card(
        &mut self,
        editor: &Editor,
        bus: Bus,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options: Vec<(BusPolicy, String)> =
            BUS_POLICIES.iter().map(|p| (*p, bus_label(*p))).collect();
        let mut rows: Vec<AnyElement> = editor
            .bus_rows(bus)
            .into_iter()
            .map(|row| {
                let (target, name) = (editor.target.clone(), row.name.clone());
                let control = segments(
                    &format!("bus-{}-{}", bus.title(), row.name),
                    &options,
                    row.value,
                    move |policy, this, cx| {
                        let name = name.clone();
                        this.edit(&target, move |e| e.set_bus(bus, &name, policy), cx)
                    },
                    t,
                    cx,
                );
                setting_row(row.name, None, true, row.changed, control, t).into_any_element()
            })
            .collect();
        let target = editor.target.clone();
        let (id, inputs) = match bus {
            Bus::Session => ("perm-session", self.perm_inputs.session.clone()),
            Bus::System => ("perm-system", self.perm_inputs.system.clone()),
        };
        rows.push(add_row(
            id,
            &inputs,
            "org.example.Service",
            move |text, this, cx| match overrides::parse_bus_name(&text) {
                Ok(name) => {
                    this.edit(&target, move |e| e.set_bus(bus, &name, BusPolicy::Talk), cx);
                    true
                }
                Err(e) => reject(this, &e, cx),
            },
            window,
            t,
            cx,
        ));
        settings_group(
            &bus.title(),
            Some(&emporio_core::fl!("system-perms-bus-hint")),
            rows,
            t,
        )
    }

    fn portal_card(&mut self, id: &str, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.update(cx, |s, cx| s.portal(id, cx));
        let states = match state {
            Load::Ready(states) => states,
            Load::Loading => {
                return settings_skeleton(&emporio_core::fl!("system-perms-portals"), 3, 4, t);
            }
            Load::Failed(e) => {
                let app = id.to_string();
                let retry = widgets::button(
                    "retry-portal",
                    &emporio_core::fl!("system-try-again"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.perms.portal.remove(&app);
                        cx.notify();
                    });
                }));
                return div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(widgets::section_header(
                        &emporio_core::fl!("system-perms-portals"),
                        None,
                        t,
                    ))
                    .child(
                        widgets::banner(
                            Tone::Warn,
                            &emporio_core::fl!("system-perms-portals-unavailable"),
                            &e,
                            vec![retry.into_any_element()],
                            16.0,
                            t,
                        )
                        .rounded(px(metric::RADIUS_MD)),
                    )
                    .into_any_element();
            }
        };
        let options = [
            (
                PortalState::Unset,
                emporio_core::fl!("system-perms-portal-ask"),
            ),
            (
                PortalState::Allowed,
                emporio_core::fl!("system-perms-portal-allow"),
            ),
            (
                PortalState::Denied,
                emporio_core::fl!("system-perms-portal-deny"),
            ),
        ];
        let mut rows = PERMISSIONS
            .iter()
            .zip(states.iter())
            .enumerate()
            .map(|(ix, (permission, state))| {
                let app = id.to_string();
                let control = segments(
                    &format!("portal-{ix}"),
                    &options,
                    *state,
                    move |picked, this, cx| {
                        let allowed = match picked {
                            PortalState::Unset => None,
                            PortalState::Allowed => Some(true),
                            PortalState::Denied => Some(false),
                        };
                        this.store
                            .update(cx, |s, cx| s.set_portal(&app, ix, allowed, cx));
                    },
                    t,
                    cx,
                );
                setting_row(
                    permission.label(),
                    Some(permission.description()),
                    false,
                    false,
                    control,
                    t,
                )
                .into_any_element()
            })
            .collect::<Vec<_>>();
        // "Start at login" sits right after the Background permission.
        if let Some(row) = self.autostart_row(id, t, cx) {
            rows.insert(1, row);
        }
        settings_group(
            &emporio_core::fl!("system-perms-portals"),
            Some(&emporio_core::fl!("system-perms-portals-hint")),
            rows,
            t,
        )
    }

    /// New permissions of a pending update, under its row on the Updates page.
    pub fn update_grants_note(
        &mut self,
        ix: usize,
        update: &Update,
        blocked: Option<SharedString>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.store.update(cx, |s, cx| s.update_grants(update, cx))?;
        let Load::Ready(grants) = state else {
            return None;
        };
        if grants.is_empty() {
            return None;
        }
        let (update, restricted) = (update.clone(), grants.clone());
        let restrict = widgets::button(
            ("update-restricted", ix),
            &emporio_core::fl!("system-perms-update-restricted"),
            Kind::Default,
            blocked,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.store
                .update(cx, |s, cx| s.update_restricted(&update, &restricted, cx));
        }));
        Some(
            div()
                .flex()
                .items_start()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(px(metric::RADIUS_SM))
                .bg(t.warn_tint)
                .child(
                    div()
                        .pt(px(1.0))
                        .child(widgets::icon("warning", 16.0, t.warn)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .text_size(text::SM)
                                .font_weight(weight::STRONG)
                                .text_color(t.fg)
                                .child(emporio_core::fl!("system-perms-update-new-grants")),
                        )
                        .children(grants.iter().map(|g| {
                            div()
                                .text_size(text::XS)
                                .text_color(t.fg_2)
                                .child(format!("• {}", g.label()))
                        })),
                )
                .child(restrict)
                .into_any_element(),
        )
    }

    /// The app's name and ID, and the live safety rating of what the editor grants.
    fn app_summary(
        &mut self,
        id: &str,
        editor: &Editor,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let icon = self
            .store
            .read(cx)
            .known_app(id)
            .and_then(|a| a.icon.clone());
        let path = self.store.update(cx, |s, cx| s.icon(icon.as_ref(), cx));
        let name = self.store.read(cx).name_of(id);
        let safety = safety::classify(id, &editor.effective());
        let (glyph, color) = crate::safety::rating_style(safety.rating, t);
        div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_soft)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .p_4()
                    .child(widgets::app_icon(path, &name, metric::ICON_MD, t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::MD)
                                    .font_weight(weight::STRONG)
                                    .text_color(t.fg)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .mono()
                                    .text_size(text::XS)
                                    .text_color(t.muted)
                                    .child(id.to_string()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(t.border_soft)
                    .child(widgets::icon(glyph, 24.0, color))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(weight::STRONG)
                                    .text_color(color)
                                    .child(safety.rating.label()),
                            )
                            .child(
                                div()
                                    .text_size(text::SM)
                                    .text_color(t.muted)
                                    .child(safety.summary()),
                            ),
                    ),
            )
            .into_any_element()
    }
}
