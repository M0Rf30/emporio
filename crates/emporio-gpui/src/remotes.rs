//! The Repositories page: the remotes of each installation, switched on and off, removed,
//! and added from a `.flatpakrepo` (or Flathub in one click). Every change runs through the
//! queue as a `flatpak remote-*` command, so the system installation asks polkit as usual.

use emporio_core::{
    InstalledRef, Remote, Scope,
    flatpakref::Source,
    fwupd,
    transaction::{FLATHUB_REPO, Op, remote_name_from_source, valid_remote_name},
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::{
    app::{Emporio, Page},
    input,
    perms::{setting_row, settings_group, settings_scroll, settings_skeleton},
    store::Job,
    system::when,
    theme::{FiguresExt, Theme, text, weight},
    widgets::{self, Kind, Tone},
};
fn scope_title(scope: Scope) -> String {
    match scope {
        Scope::User => emporio_core::fl!("system-remotes-user-installation"),
        Scope::System => emporio_core::fl!("system-remotes-system-installation"),
    }
}

fn scope_key(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "user",
        Scope::System => "system",
    }
}

/// Whether a queued or running job changes `name` in `scope`.
fn busy(this: &Emporio, name: &str, scope: Scope, cx: &Context<Emporio>) -> bool {
    this.store.read(cx).jobs.iter().any(|j| {
        j.active()
            && match &j.op {
                Op::RemoteAdd {
                    name: n, scope: s, ..
                }
                | Op::RemoteDelete {
                    name: n, scope: s, ..
                }
                | Op::RemoteEnable {
                    name: n, scope: s, ..
                } => n == name && *s == scope,
                _ => false,
            }
    })
}

/// Whether adding `source` as `name` would do nothing because the installation has, or is
/// about to get, a remote of that name. Flathub's own file over a Flathub remote does do
/// something: flatpak drops the remote's filter.
fn name_taken(remotes: &[Remote], jobs: &[Job], name: &str, scope: Scope, source: &str) -> bool {
    let existing = remotes.iter().find(|r| r.scope == scope && r.name == name);
    if let Some(remote) = existing {
        return !(source == FLATHUB_REPO && is_flathub_url(&remote.url));
    }
    jobs.iter().any(|j| {
        j.active()
            && matches!(&j.op, Op::RemoteAdd { name: n, scope: s, .. } if n == name && *s == scope)
    })
}

/// Whether `url` is Flathub's repository, whatever the remote is called.
pub fn is_flathub_url(url: &str) -> bool {
    url.contains("dl.flathub.org")
}

/// Whether an opened file or link is a `.flatpakrepo` (`application/vnd.flatpak.repo`),
/// which adds a repository rather than showing an app.
pub fn is_repo_file(source: &Source) -> bool {
    let name = match source {
        Source::Path(path) => path.to_string_lossy(),
        Source::Url(url) => url.split(['?', '#']).next().unwrap_or(url).into(),
    };
    name.to_ascii_lowercase().ends_with(".flatpakrepo")
}

impl Emporio {
    /// Shows the Repositories page with `source` filled in as the address and the name it
    /// suggests, so the user picks the installation and presses Add: a repository decides
    /// what gets installed and signed, so opening the file alone never adds it.
    pub fn open_repo_file(&mut self, source: Source, cx: &mut Context<Self>) {
        let address = match source {
            Source::Path(path) => path.to_string_lossy().into_owned(),
            Source::Url(url) => url,
        };
        let name = remote_name_from_source(&address).unwrap_or_default();
        self.remote_source
            .update(cx, |s, cx| s.emplace(&address, cx));
        self.remote_name.update(cx, |s, cx| s.emplace(&name, cx));
        self.clear_search(cx);
        self.navigate(Page::Remotes, cx);
    }

    pub fn render_remotes(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        let remotes: Vec<Remote> = store.remotes.clone();
        // A remote named "flathub" that points elsewhere would make `remote-add
        // --if-not-exists` do nothing, so it hides the button as well.
        let has_flathub = remotes
            .iter()
            .any(|r| is_flathub_url(&r.url) || r.name == "flathub");
        let ready = store.ready;

        let mut actions = Vec::new();
        if ready && !has_flathub {
            let scope = self.remote_scope;
            actions.push(
                widgets::button(
                    "add-flathub",
                    &emporio_core::fl!("system-remotes-add-flathub"),
                    Kind::Primary,
                    blocked.clone(),
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.enqueue(
                        Op::RemoteAdd {
                            name: "flathub".into(),
                            source: FLATHUB_REPO.into(),
                            scope,
                        },
                        emporio_core::fl!("system-remotes-adding-flathub"),
                        cx,
                    )
                }))
                .into_any_element(),
            );
        }
        let header = self.header(&emporio_core::fl!("system-remotes-title"), actions, t, cx);

        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(widgets::note(emporio_core::fl!("system-remotes-intro"), t));
        if ready {
            for scope in [Scope::User, Scope::System] {
                let rows: Vec<AnyElement> = remotes
                    .iter()
                    .filter(|r| r.scope == scope)
                    .enumerate()
                    .map(|(ix, r)| self.remote_row(ix, r, blocked.clone(), t, cx))
                    .collect();
                page = page.child(group(scope, rows, t));
            }
        } else {
            page = page
                .child(settings_skeleton(&scope_title(Scope::User), 4, 2, t))
                .child(settings_skeleton(&scope_title(Scope::System), 5, 2, t));
        }
        if let Some(group) = self.firmware_remotes_group(t, cx) {
            page = page.child(group);
        }
        page = page.child(self.add_remote_card(blocked, window, t, cx));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(settings_scroll("remotes-page", page))
            .into_any_element()
    }

    /// The firmware repositories fwupd knows (LVFS and its testing and embargo channels, the
    /// vendor directory): a switch each, and when each was last refreshed. `None` without fwupd.
    fn firmware_remotes_group(&mut self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (remotes, working): (Vec<fwupd::Remote>, Vec<String>) = {
            let s = self.store.read(cx);
            let st = s.firmware.state.as_ref()?;
            (
                st.remotes.clone(),
                s.jobs
                    .iter()
                    .filter(|j| j.active())
                    .filter_map(|j| match &j.op {
                        Op::FirmwareRemoteEnable { remote_id, .. } => Some(remote_id.clone()),
                        _ => None,
                    })
                    .collect(),
            )
        };
        let rows = remotes
            .into_iter()
            .enumerate()
            .map(|(ix, r)| {
                let title = if r.title.is_empty() {
                    r.id.clone()
                } else {
                    r.title.clone()
                };
                let mut hint = vec![r.id.clone()];
                if r.is_download() && r.enabled {
                    hint.push(match r.mtime {
                        Some(at) => {
                            emporio_core::fl!("fw-remote-refreshed", when = when(at as i64))
                        }
                        None => emporio_core::fl!("fw-remote-never"),
                    });
                }
                if !r.is_download() && r.enabled {
                    hint.push(emporio_core::fl!("fw-remote-local"));
                }
                let control: AnyElement = if working.contains(&r.id) {
                    widgets::note(emporio_core::fl!("system-remotes-working"), t).into_any_element()
                } else {
                    let on = r.enabled;
                    widgets::switch(SharedString::from(format!("fw-remote-on-{ix}")), on, t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !on && !r.agreement.is_empty() {
                                this.firmware_ui.agreement = Some(r.clone());
                                cx.notify();
                            } else {
                                this.store
                                    .update(cx, |s, cx| s.set_firmware_remote(&r, !on, cx));
                            }
                        }))
                        .into_any_element()
                };
                setting_row(title, Some(hint.join(" · ")), false, false, control, t)
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            return None;
        }
        Some(settings_group(
            &emporio_core::fl!("fw-remotes-title"),
            Some(&emporio_core::fl!("fw-remotes-note")),
            rows,
            t,
        ))
    }

    fn remote_row(
        &mut self,
        ix: usize,
        remote: &Remote,
        blocked: Option<SharedString>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = scope_key(remote.scope);
        // Everything installed from it, apps and runtimes: what removing it uninstalls.
        let refs: Vec<String> = self
            .store
            .read(cx)
            .installed
            .iter()
            .filter(|r| r.scope == remote.scope && r.origin == remote.name)
            .map(InstalledRef::flatpak_ref)
            .collect();
        let apps = refs.len();
        let title = remote.title.clone().unwrap_or_else(|| remote.name.clone());
        let (name, scope) = (remote.name.clone(), remote.scope);
        let control: AnyElement = if busy(self, &name, scope, cx) {
            widgets::note(emporio_core::fl!("system-remotes-working"), t).into_any_element()
        } else {
            let on = !remote.disabled;
            let toggle_name = name.clone();
            let toggle =
                widgets::switch(SharedString::from(format!("remote-on-{key}-{ix}")), on, t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.blocked(cx).is_some() {
                            return;
                        }
                        let title = if on {
                            emporio_core::fl!(
                                "system-remotes-switching-off",
                                name = toggle_name.clone()
                            )
                        } else {
                            emporio_core::fl!(
                                "system-remotes-switching-on",
                                name = toggle_name.clone()
                            )
                        };
                        this.enqueue(
                            Op::RemoteEnable {
                                name: toggle_name.clone(),
                                scope,
                                enable: !on,
                            },
                            title,
                            cx,
                        )
                    }));
            // Removing a remote uninstalls what came from it (apps and runtimes): say so, and
            // ask once more before doing it.
            let confirming = self
                .remote_confirm
                .as_ref()
                .is_some_and(|(s, n)| *s == scope && *n == name);
            let label = match (apps, confirming) {
                (_, false) => emporio_core::fl!("system-remotes-remove"),
                (n, true) => emporio_core::fl!("system-remotes-uninstall-and-remove", count = n),
            };
            let remove = widgets::button(
                SharedString::from(format!("remote-rm-{key}-{ix}")),
                &label,
                Kind::Danger,
                blocked,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if apps > 0 && !confirming {
                    this.remote_confirm = Some((scope, name.clone()));
                    cx.notify();
                    return;
                }
                this.remote_confirm = None;
                this.enqueue(
                    Op::RemoteDelete {
                        name: name.clone(),
                        scope,
                        refs: refs.clone(),
                    },
                    emporio_core::fl!("system-remotes-removing", name = name.clone()),
                    cx,
                )
            }));
            let cancel = confirming.then(|| {
                widgets::button(
                    SharedString::from(format!("remote-rm-cancel-{key}-{ix}")),
                    &emporio_core::fl!("system-remotes-cancel"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.remote_confirm = None;
                    cx.notify();
                }))
            });
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap_3()
                .children(cancel)
                .child(remove)
                .children((!confirming).then_some(toggle))
                .into_any_element()
        };
        // Title, then what the repository is: its scope, how many apps came from it, its URL.
        let mut facts = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(widgets::status_badge(
                Some(match remote.scope {
                    Scope::User => "user",
                    Scope::System => "shield-check",
                }),
                &match remote.scope {
                    Scope::User => emporio_core::fl!("system-remotes-badge-user"),
                    Scope::System => emporio_core::fl!("system-remotes-badge-system"),
                },
                Tone::Neutral,
                t,
            ));
        if apps > 0 {
            facts = facts.child(
                div()
                    .flex_none()
                    .text_size(text::XS)
                    .text_color(t.muted)
                    .num()
                    .child(emporio_core::fl!(
                        "system-remotes-installed-count",
                        count = apps
                    )),
            );
        }
        facts = facts.child(
            div()
                .min_w_0()
                .truncate()
                .mono()
                .text_size(text::XS)
                .text_color(t.muted)
                .child(remote.url.clone()),
        );
        let text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .truncate()
                            .text_size(text::BASE)
                            .font_weight(weight::MEDIUM)
                            .text_color(if remote.disabled { t.muted } else { t.fg })
                            .child(title),
                    )
                    .children(remote.disabled.then(|| {
                        widgets::status_badge(
                            None,
                            &emporio_core::fl!("system-remotes-off"),
                            Tone::Neutral,
                            t,
                        )
                        .into_any_element()
                    })),
            )
            .child(facts);
        div()
            .flex()
            .items_center()
            .gap_4()
            .min_h(px(64.0))
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(t.border_soft)
            .child(text)
            .child(control)
            .into_any_element()
    }

    fn add_remote_card(
        &mut self,
        blocked: Option<SharedString>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scope = self.remote_scope;
        let this = cx.entity();
        let scopes = widgets::segmented(
            "remote-scope",
            &[
                &emporio_core::fl!("system-remotes-for-me"),
                &emporio_core::fl!("system-remotes-for-everyone"),
            ],
            usize::from(scope == Scope::System),
            t,
            move |ix, _, cx| {
                this.update(cx, |this, cx| {
                    this.remote_scope = if ix == 0 { Scope::User } else { Scope::System };
                    cx.notify();
                })
            },
        );
        let (source_state, name_state) = (self.remote_source.clone(), self.remote_name.clone());
        let submit = move |this: &mut Emporio, cx: &mut Context<Emporio>| {
            let source = source_state.read(cx).as_str().trim().to_string();
            let typed = name_state.read(cx).as_str().trim().to_string();
            // Enter reaches here with the button disabled too.
            if source.is_empty() || this.blocked(cx).is_some() {
                return;
            }
            let name = if typed.is_empty() {
                remote_name_from_source(&source)
            } else {
                valid_remote_name(&typed).then_some(typed)
            };
            let Some(name) = name else {
                this.store.update(cx, |s, cx| {
                    s.notice = Some(emporio_core::fl!("system-remotes-name-invalid"));
                    cx.notify();
                });
                return;
            };
            let scope = this.remote_scope;
            // `--if-not-exists` would report success and keep the old address.
            let store = this.store.read(cx);
            if name_taken(&store.remotes, &store.jobs, &name, scope, &source) {
                this.store.update(cx, |s, cx| {
                    s.notice = Some(emporio_core::fl!(
                        "system-remotes-name-taken",
                        name = name.as_str()
                    ));
                    cx.notify();
                });
                return;
            }
            source_state.update(cx, |s, cx| s.emplace("", cx));
            name_state.update(cx, |s, cx| s.emplace("", cx));
            this.enqueue(
                Op::RemoteAdd {
                    name: name.clone(),
                    source,
                    scope,
                },
                emporio_core::fl!("system-remotes-adding", name = name.clone()),
                cx,
            );
        };
        let on_enter = submit.clone();
        let add = widgets::button(
            "remote-add",
            &emporio_core::fl!("system-remotes-add"),
            Kind::Primary,
            blocked,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| submit(this, cx)));
        let label = |text: String| {
            div()
                .text_size(text::SM)
                .font_weight(weight::MEDIUM)
                .text_color(t.fg_2)
                .child(text)
        };
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .py_4()
            .on_action(cx.listener(move |this, _: &input::Enter, _, cx| on_enter(this, cx)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(label(emporio_core::fl!("system-remotes-address")))
                    .child(input::framed(
                        "remote-source",
                        &self.remote_source,
                        emporio_core::fl!("system-remotes-address-placeholder"),
                        window,
                        t,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w(px(200.0))
                            .gap_1()
                            .child(label(emporio_core::fl!("system-remotes-name")))
                            .child(input::framed(
                                "remote-name",
                                &self.remote_name,
                                "flathub-beta",
                                window,
                                t,
                                cx,
                            )),
                    )
                    .child(scopes)
                    .child(add),
            );
        settings_group(
            &emporio_core::fl!("system-remotes-add-title"),
            Some(&emporio_core::fl!("system-remotes-add-hint")),
            vec![body.into_any_element()],
            t,
        )
    }
}

/// One installation's remotes, or a sentence saying there are none.
fn group(scope: Scope, rows: Vec<AnyElement>, t: &Theme) -> AnyElement {
    let rows = if rows.is_empty() {
        vec![
            div()
                .px_4()
                .py_4()
                .text_size(text::BASE)
                .text_color(t.muted)
                .child(match scope {
                    Scope::User => emporio_core::fl!("system-remotes-none-user"),
                    Scope::System => emporio_core::fl!("system-remotes-none-system"),
                })
                .into_any_element(),
        ]
    } else {
        rows
    };
    settings_group(&scope_title(scope), None, rows, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_in_use_is_refused_in_its_installation_only() {
        let remotes = [Remote {
            scope: Scope::User,
            name: "flathub".into(),
            title: None,
            url: "https://dl.flathub.org/repo/".into(),
            enabled: true,
            disabled: false,
            priority: 1,
        }];
        let other = "https://x.example/x.flatpakrepo";
        assert!(name_taken(&remotes, &[], "flathub", Scope::User, other));
        assert!(!name_taken(&remotes, &[], "flathub", Scope::System, other));
        assert!(!name_taken(&remotes, &[], "beta", Scope::User, other));
        assert!(!name_taken(
            &remotes,
            &[],
            "flathub",
            Scope::User,
            FLATHUB_REPO
        ));
    }

    #[test]
    fn repo_files_are_told_from_refs_and_bundles() {
        let path = |p: &str| Source::Path(p.into());
        let url = |u: &str| Source::Url(u.into());
        assert!(is_repo_file(&path("/home/u/Scaricati/m0rf30.flatpakrepo")));
        assert!(is_repo_file(&path("/run/user/1000/doc/abcd/X.FLATPAKREPO")));
        assert!(is_repo_file(&url(
            "https://m0rf30.github.io/flatpak/m0rf30.flatpakrepo"
        )));
        assert!(is_repo_file(&url("https://x.org/r.flatpakrepo?ref=1#top")));
        assert!(!is_repo_file(&path("/tmp/app.flatpakref")));
        assert!(!is_repo_file(&path("/tmp/app.flatpak")));
        assert!(!is_repo_file(&url(
            "https://x.org/a.flatpakref?r=.flatpakrepo"
        )));
    }
}
