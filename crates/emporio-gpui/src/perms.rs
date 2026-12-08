//! The permissions page, Flatseal-style: the user's overrides of one installed app (or of
//! every app), its portal permissions, and what pending updates would newly grant.
//!
//! Every change is written to the override file at once, as `flatpak override --user` would;
//! it applies the next time the app starts.

use std::{collections::HashMap, sync::Arc};

use emporio_core::{
    RefKind, Scope, Update, install,
    overrides::{self, Bus, Editor, Flag, Grant, Target},
    permissions::{BusPolicy, FsMode},
    portal::{PERMISSIONS, PortalState},
    safety,
    transaction::{self, Op},
};
use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::{Emporio, PAGE_PAD},
    input::{self, InputState},
    portal_store,
    store::{Load, Store},
    theme::Theme,
    widgets::{self, Kind},
};

/// (scope, app id, installed commit): an update or a new override makes a new key.
type GrantKey = (Scope, String, String);

#[derive(Default)]
pub struct Perms {
    /// Loaded editors, with the commit of the app they were read for.
    editors: HashMap<Target, (String, Load<Arc<Editor>>)>,
    /// Portal permissions by app id, in [`PERMISSIONS`] order.
    portal: HashMap<String, Load<Arc<Vec<PortalState>>>>,
    /// What each pending app update would grant.
    grants: HashMap<GrantKey, Load<Arc<Vec<Grant>>>>,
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
            Target::App(id) => match self.installed_app(id) {
                Some(r) => Some(r.clone()),
                None => return Load::Failed("The app is not installed.".into()),
            },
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
        let installations = self.installations.clone();
        let key = target.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let user_dir = install::user_dir()
                        .ok_or("The user installation could not be found: HOME is not set.")?;
                    match &installed {
                        None => Editor::global(&installations, &user_dir),
                        Some(r) => Editor::app(&installations, &user_dir, r),
                    }
                    .map_err(|e| e.to_string())
                })
                .await;
            this.update(cx, |s, cx| {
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

    /// Reads `target` again from disk on the next draw: another tool may have changed it.
    pub fn reload_permissions(&mut self, target: &Target) {
        self.perms.editors.remove(target);
        if let Target::App(id) = target {
            self.perms.portal.remove(id);
        }
    }

    /// Applies `change` to the loaded editor of `target` and writes the file.
    pub fn edit_overrides(
        &mut self,
        target: &Target,
        change: impl FnOnce(&mut Editor),
        cx: &mut Context<Self>,
    ) {
        let Some((_, Load::Ready(editor))) = self.perms.editors.get(target) else {
            return;
        };
        let mut next = (**editor).clone();
        change(&mut next);
        self.save_editor(next, cx);
    }

    pub fn reset_overrides(&mut self, target: &Target, cx: &mut Context<Self>) {
        let Some((_, Load::Ready(editor))) = self.perms.editors.get(target) else {
            return;
        };
        let mut next = (**editor).clone();
        match next.reset() {
            Ok(()) => self.editor_saved(next),
            Err(e) => self.notice = Some(format!("The permissions could not be reset: {e}")),
        }
        cx.notify();
    }

    fn save_editor(&mut self, mut editor: Editor, cx: &mut Context<Self>) {
        match editor.save() {
            Ok(()) => self.editor_saved(editor),
            Err(e) => self.notice = Some(format!("The permissions could not be saved: {e}")),
        }
        cx.notify();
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
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let written = cx
                .background_executor()
                .spawn(async move { portal_store::write(&id, index, allowed) })
                .await;
            if let Err(e) = written {
                this.update(cx, |s, cx| {
                    s.notice = Some(format!("The portal permission could not be saved: {e}"));
                    s.perms.portal.remove(&key);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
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
        let installations = self.installations.clone();
        let remote = update.remote.clone();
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
                cx.notify();
            })
            .ok();
        })
        .detach();
        Some(Load::Loading)
    }

    /// Takes `grants` away in the app's override file, then queues the update.
    pub fn update_restricted(&mut self, update: &Update, grants: &[Grant], cx: &mut Context<Self>) {
        let Some(installed) = updated_ref(self, update).cloned() else {
            return;
        };
        let restricted = install::user_dir()
            .ok_or_else(|| "HOME is not set".to_string())
            .and_then(|dir| {
                let mut editor = Editor::app(&self.installations, &dir, &installed)
                    .map_err(|e| e.to_string())?;
                editor.restrict(grants);
                editor.save().map_err(|e| e.to_string())?;
                Ok(editor)
            });
        match restricted {
            Ok(editor) => {
                let target = editor.target.clone();
                self.perms.editors.remove(&target);
                self.editor_saved(editor);
                let title = format!("Updating {}", self.name_of(&update.id));
                self.enqueue(
                    Op::Update {
                        ids: vec![update.id.clone()],
                        scope: update.scope,
                    },
                    title,
                    cx,
                );
            }
            Err(e) => {
                self.notice = Some(format!("The new permissions could not be restricted: {e}"));
                cx.notify();
            }
        }
    }
}

fn fs_mode_label(mode: Option<FsMode>) -> &'static str {
    match mode {
        None => "Off",
        Some(FsMode::ReadOnly) => "Read-only",
        Some(FsMode::ReadWrite) => "Read & write",
        Some(FsMode::Create) => "Create",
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

fn bus_label(policy: BusPolicy) -> &'static str {
    match policy {
        BusPolicy::None => "None",
        BusPolicy::See => "See",
        BusPolicy::Talk => "Talk",
        BusPolicy::Own => "Own",
    }
}

/// A row of a settings card: title, optional subtitle, a "changed" mark, the control.
fn setting_row(
    title: String,
    subtitle: Option<String>,
    changed: bool,
    control: AnyElement,
    t: &Theme,
) -> impl IntoElement {
    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        // Below this the control moves to its own line.
        .min_w(px(240.0))
        .gap(px(2.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_sm()
                .text_color(t.fg)
                .child(div().truncate().child(title))
                .children(changed.then(|| {
                    div()
                        .flex_none()
                        .px(px(6.0))
                        .rounded_full()
                        .bg(t.accent_tint)
                        .text_xs()
                        .text_color(t.fg_2)
                        .child("changed")
                })),
        );
    if let Some(subtitle) = subtitle {
        text = text.child(
            div()
                .truncate()
                .text_xs()
                .text_color(t.muted)
                .child(subtitle),
        );
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap_x_4()
        .gap_y_2()
        .px_4()
        .py(px(10.0))
        .border_t_1()
        .border_color(t.border)
        .child(text)
        .child(control)
}

/// A titled card of rows; the first row's top border is hidden by the card's.
fn card(title: &str, note: Option<&str>, rows: Vec<AnyElement>, t: &Theme) -> AnyElement {
    let mut heading = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(widgets::section_title(title, t));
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
                .mt(px(-1.0))
                .rounded_lg()
                .bg(t.surface)
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .children(rows),
        )
        .into_any_element()
}

/// Segmented choice: one chip per option, the current one selected.
fn segments<T: Copy + PartialEq + 'static>(
    id: &str,
    options: &[(T, &'static str)],
    current: T,
    on_pick: impl Fn(T, &mut Emporio, &mut Context<Emporio>) + Clone + 'static,
    t: &Theme,
    cx: &mut Context<Emporio>,
) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .gap_1()
        .children(options.iter().enumerate().map(|(ix, (value, label))| {
            let value = *value;
            let on_pick = on_pick.clone();
            widgets::chip(
                SharedString::from(format!("{id}-{ix}")),
                label,
                None,
                value == current,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| on_pick(value, this, cx)))
        }))
        .into_any_element()
}

/// A text field with an Add button.
fn add_row(
    id: &'static str,
    state: &Entity<InputState>,
    placeholder: &'static str,
    on_add: impl Fn(String, &mut Emporio, &mut Context<Emporio>) + 'static,
    t: &Theme,
    cx: &mut Context<Emporio>,
) -> AnyElement {
    let field_state = state.clone();
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py(px(10.0))
        .border_t_1()
        .border_color(t.border)
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .h(px(32.0))
                .px_3()
                .rounded_md()
                .bg(t.panel)
                .border_1()
                .border_color(t.border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(input::field(id, state, placeholder, t)),
                ),
        )
        .child(
            widgets::button(
                SharedString::from(format!("{id}-add")),
                "Add",
                Kind::Secondary,
                None,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let text = field_state.read(cx).as_str().trim().to_string();
                if text.is_empty() {
                    return;
                }
                field_state.update(cx, |s, cx| s.emplace("", cx));
                on_add(text, this, cx);
            })),
        )
        .into_any_element()
}

/// A typed entry that failed its check.
fn reject(this: &mut Emporio, message: &str, cx: &mut Context<Emporio>) {
    this.store.update(cx, |s, cx| {
        s.notice = Some(message.to_string());
        cx.notify();
    });
}

impl Emporio {
    /// Shows the permissions of `target`, read again from disk.
    pub fn open_permissions(&mut self, target: Target, cx: &mut Context<Self>) {
        self.store.update(cx, |s, _| s.reload_permissions(&target));
        self.push(crate::app::Page::Permissions(target), cx);
    }

    fn edit(&mut self, target: &Target, change: impl FnOnce(&mut Editor), cx: &mut Context<Self>) {
        self.store
            .update(cx, |s, cx| s.edit_overrides(target, change, cx));
    }

    pub fn render_permissions(
        &mut self,
        target: &Target,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.store.update(cx, |s, cx| s.editor(target, cx));
        let title = match target {
            Target::Global => "Permissions of all apps".to_string(),
            Target::App(id) => format!("Permissions of {}", self.store.read(cx).name_of(id)),
        };
        let changed = matches!(&state, Load::Ready(e) if e.changed());
        let reset_target = target.clone();
        let reset = widgets::button(
            "reset-permissions",
            "Reset",
            Kind::Danger,
            (!changed).then(|| SharedString::from("Nothing was changed")),
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if changed {
                this.store
                    .update(cx, |s, cx| s.reset_overrides(&reset_target, cx));
            }
        }));
        let header = self.header(&title, vec![reset.into_any_element()], t, cx);
        let body = match state {
            Load::Loading => widgets::note("Loading…", t).into_any_element(),
            Load::Failed(e) => widgets::note(e, t).into_any_element(),
            Load::Ready(editor) => self.permissions_body(&editor, t, cx),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .id("permissions-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(28.0))
                            .px(px(PAGE_PAD))
                            .pb(px(40.0))
                            .max_w(px(960.0))
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    fn permissions_body(
        &mut self,
        editor: &Arc<Editor>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = editor.target.clone();
        let intro = match &target {
            Target::Global => {
                "Changes here apply to every app, below each app's own changes. They take effect the next time an app starts."
            }
            Target::App(_) => {
                "Changes are saved as your overrides and take effect the next time the app starts. “Reset” goes back to what the app asks for."
            }
        };
        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(widgets::note(intro, t));
        if let Target::App(id) = &target {
            page = page.child(rating(id, editor, t));
        }
        for flag in Flag::ALL {
            page = page.child(self.flag_card(editor, flag, t, cx));
        }
        page = page.child(self.path_card(editor, t, cx));
        page = page.child(self.persistent_card(editor, t, cx));
        page = page.child(self.env_card(editor, t, cx));
        for bus in [Bus::Session, Bus::System] {
            page = page.child(self.bus_card(editor, bus, t, cx));
        }
        if let Target::App(id) = &target {
            page = page.child(self.portal_card(id, t, cx));
        }
        page.into_any_element()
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
                    this.edit(&target, |e| e.set_flag(flag, &name, on), cx)
                }));
                let (title, subtitle) = match row.label {
                    Some(label) => (label.to_string(), Some(row.name)),
                    None => (row.name, None),
                };
                setting_row(title, subtitle, row.changed, toggle.into_any_element(), t)
                    .into_any_element()
            })
            .collect();
        card(flag.title(), None, rows, t)
    }

    fn path_card(&mut self, editor: &Editor, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let options: Vec<(Option<FsMode>, &'static str)> =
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
                        this.edit(&target, |e| e.set_path(&path, mode), cx)
                    },
                    t,
                    cx,
                );
                let subtitle = (row.label != row.path).then(|| row.path.clone());
                setting_row(row.label, subtitle, row.changed, control, t).into_any_element()
            })
            .collect();
        let target = editor.target.clone();
        let inputs = self.perm_inputs.path.clone();
        rows.push(add_row(
            "perm-path",
            &inputs,
            "~/Games, /mnt/data:ro, xdg-download/x:create",
            move |text, this, cx| match overrides::parse_path(&text) {
                Ok((path, mode)) => this.edit(&target, |e| e.set_path(&path, Some(mode)), cx),
                Err(e) => reject(this, e, cx),
            },
            t,
            cx,
        ));
        card(
            "Filesystem",
            Some("Folders outside the sandbox. “Create” also makes the folder when it is missing."),
            rows,
            t,
        )
    }

    fn persistent_card(
        &mut self,
        editor: &Editor,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut rows: Vec<AnyElement> = editor
            .persist_rows()
            .into_iter()
            .map(|row| {
                let control = if row.default {
                    widgets::note("Set by the app", t).into_any_element()
                } else {
                    let (target, path) = (editor.target.clone(), row.path.clone());
                    widgets::button(
                        SharedString::from(format!("persist-{}", row.path)),
                        "Remove",
                        Kind::Secondary,
                        None,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit(&target, |e| e.set_persistent(&path, false), cx)
                    }))
                    .into_any_element()
                };
                setting_row(format!("~/{}", row.path), None, row.changed, control, t)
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
                Ok(path) => this.edit(&target, |e| e.set_persistent(&path, true), cx),
                Err(e) => reject(this, e, cx),
            },
            t,
            cx,
        ));
        card(
            "Persistent folders",
            Some("Folders of the sandbox's home kept in the app's own data."),
            rows,
            t,
        )
    }

    fn env_card(&mut self, editor: &Editor, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = editor
            .env_rows()
            .into_iter()
            .map(|row| {
                let (target, name) = (editor.target.clone(), row.name.clone());
                let (label, value): (&str, Option<String>) = match (&row.default, &row.value) {
                    // Set by the app and unset by the user: bring it back.
                    (Some(default), None) => ("Restore", Some(default.clone())),
                    (Some(_), Some(_)) => ("Unset", None),
                    (None, _) => ("Remove", None),
                };
                let control = widgets::button(
                    SharedString::from(format!("env-{}", row.name)),
                    label,
                    Kind::Secondary,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let value = value.clone();
                    this.edit(&target, |e| e.set_env(&name, value), cx)
                }))
                .into_any_element();
                let subtitle = Some(match &row.value {
                    Some(value) => format!("= {value}"),
                    None => "unset".to_string(),
                });
                setting_row(row.name, subtitle, row.changed, control, t).into_any_element()
            })
            .collect();
        let target = editor.target.clone();
        let inputs = self.perm_inputs.env.clone();
        rows.push(add_row(
            "perm-env",
            &inputs,
            "NAME=value",
            move |text, this, cx| match overrides::parse_env(&text) {
                Ok((name, value)) => this.edit(&target, |e| e.set_env(&name, Some(value)), cx),
                Err(e) => reject(this, e, cx),
            },
            t,
            cx,
        ));
        card("Environment", None, rows, t)
    }

    fn bus_card(
        &mut self,
        editor: &Editor,
        bus: Bus,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options: Vec<(BusPolicy, &'static str)> =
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
                        this.edit(&target, |e| e.set_bus(bus, &name, policy), cx)
                    },
                    t,
                    cx,
                );
                setting_row(row.name, None, row.changed, control, t).into_any_element()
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
                Ok(name) => this.edit(&target, |e| e.set_bus(bus, &name, BusPolicy::Talk), cx),
                Err(e) => reject(this, e, cx),
            },
            t,
            cx,
        ));
        card(
            bus.title(),
            Some("D-Bus names the app may see, talk to or own. New names are added with Talk."),
            rows,
            t,
        )
    }

    fn portal_card(&mut self, id: &str, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let state = self.store.update(cx, |s, cx| s.portal(id, cx));
        let states = match state {
            Load::Ready(states) => states,
            Load::Loading => {
                return card("Portals", None, vec![], t);
            }
            Load::Failed(e) => {
                return card(
                    "Portals",
                    None,
                    vec![
                        setting_row(
                            "The permission store is not available".into(),
                            Some(e),
                            false,
                            div().into_any_element(),
                            t,
                        )
                        .into_any_element(),
                    ],
                    t,
                );
            }
        };
        let options = [
            (PortalState::Unset, "Ask"),
            (PortalState::Allowed, "Allow"),
            (PortalState::Denied, "Deny"),
        ];
        let rows = PERMISSIONS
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
                    permission.label.to_string(),
                    Some(permission.description.to_string()),
                    false,
                    control,
                    t,
                )
                .into_any_element()
            })
            .collect();
        card(
            "Portals",
            Some(
                "Answers to the questions apps ask through the desktop. “Ask” lets the app ask again.",
            ),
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
            "Update, keep restricted",
            Kind::Secondary,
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
                .rounded_md()
                .border_1()
                .border_color(t.warning)
                .child(
                    div()
                        .pt(px(1.0))
                        .child(widgets::icon("warning", 16.0, t.warning)),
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
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.warning)
                                .child("This update asks for new permissions"),
                        )
                        .children(grants.iter().map(|g| {
                            div()
                                .text_xs()
                                .text_color(t.fg_2)
                                .child(format!("• {}", g.label()))
                        })),
                )
                .child(restrict)
                .into_any_element(),
        )
    }
}

/// The live safety rating of what the editor grants.
fn rating(id: &str, editor: &Editor, t: &Theme) -> AnyElement {
    let safety = safety::classify(id, &editor.effective());
    let (icon, color) = crate::safety::rating_style(safety.rating, t);
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .rounded_lg()
        .bg(t.surface)
        .border_1()
        .border_color(t.border)
        .child(widgets::icon(icon, 28.0, color))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(safety.rating.label()),
                )
                .child(div().text_sm().text_color(t.muted).child(safety.summary())),
        )
        .into_any_element()
}
