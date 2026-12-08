//! The Repositories page: the remotes of each installation, switched on and off, removed,
//! and added from a `.flatpakrepo` (or Flathub in one click). Every change runs through the
//! queue as a `flatpak remote-*` command, so the system installation asks polkit as usual.

use emporio_core::{
    Remote, Scope,
    transaction::{FLATHUB_REPO, Op, remote_name_from_source, valid_remote_name},
};
use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};

use crate::{
    app::{Emporio, PAGE_PAD},
    input::{self, InputState},
    theme::Theme,
    widgets::{self, Kind},
};

fn scope_title(scope: Scope) -> &'static str {
    match scope {
        Scope::User => "User installation",
        Scope::System => "System installation",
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

impl Emporio {
    pub fn render_remotes(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let blocked = self.blocked(cx);
        let store = self.store.read(cx);
        let remotes: Vec<Remote> = store.remotes.clone();
        let has_flathub = remotes.iter().any(|r| r.url.contains("dl.flathub.org"));
        let ready = store.ready;

        let mut actions = Vec::new();
        if ready && !has_flathub {
            let scope = self.remote_scope;
            actions.push(
                widgets::button(
                    "add-flathub",
                    "Add Flathub",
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
                        "Adding Flathub".into(),
                        cx,
                    )
                }))
                .into_any_element(),
            );
        }
        let header = self.header("Repositories", actions, t, cx);

        let mut page = div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .px(px(PAGE_PAD))
            .pb(px(40.0))
            .max_w(px(960.0))
            .child(widgets::note(
                "Apps come from these repositories (remotes). A switched-off repository stays \
                 configured but its apps are hidden and not updated.",
                t,
            ));
        for scope in [Scope::User, Scope::System] {
            let rows: Vec<AnyElement> = remotes
                .iter()
                .filter(|r| r.scope == scope)
                .enumerate()
                .map(|(ix, r)| self.remote_row(ix, r, blocked.clone(), t, cx))
                .collect();
            page = page.child(card(scope_title(scope), rows, t));
        }
        page = page.child(self.add_remote_card(blocked, t, cx));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(
                div()
                    .id("remotes-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(page),
            )
            .into_any_element()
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
        let apps = self
            .store
            .read(cx)
            .installed
            .iter()
            .filter(|r| r.scope == remote.scope && r.origin == remote.name)
            .count();
        let title = remote.title.clone().unwrap_or_else(|| remote.name.clone());
        let mut subtitle = format!("{} · {}", remote.name, remote.url);
        if apps > 0 {
            subtitle.push_str(&format!(" · {apps} installed"));
        }
        let (name, scope) = (remote.name.clone(), remote.scope);
        let control: AnyElement = if busy(self, &name, scope, cx) {
            widgets::note("Working…", t).into_any_element()
        } else {
            let on = !remote.disabled;
            let toggle_name = name.clone();
            let toggle =
                widgets::switch(SharedString::from(format!("remote-on-{key}-{ix}")), on, t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.blocked(cx).is_some() {
                            return;
                        }
                        let verb = if on { "Switching off" } else { "Switching on" };
                        this.enqueue(
                            Op::RemoteEnable {
                                name: toggle_name.clone(),
                                scope,
                                enable: !on,
                            },
                            format!("{verb} {}", toggle_name),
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
                (0, _) => "Remove".to_string(),
                (n, false) => format!("Remove with {n} installed"),
                (n, true) => format!("Uninstall {n} and remove"),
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
                        force: apps > 0,
                    },
                    format!("Removing the repository {name}"),
                    cx,
                )
            }));
            let cancel = confirming.then(|| {
                widgets::button(
                    SharedString::from(format!("remote-rm-cancel-{key}-{ix}")),
                    "Cancel",
                    Kind::Secondary,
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
                .children((!confirming).then_some(toggle))
                .children(cancel)
                .child(remove)
                .into_any_element()
        };
        row(title, subtitle, control, t)
    }

    fn add_remote_card(
        &mut self,
        blocked: Option<SharedString>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scope = self.remote_scope;
        let scopes = div()
            .flex()
            .gap_1()
            .children([Scope::User, Scope::System].map(|s| {
                widgets::chip(
                    SharedString::from(format!("remote-scope-{}", scope_key(s))),
                    match s {
                        Scope::User => "For me",
                        Scope::System => "For everyone",
                    },
                    None,
                    s == scope,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.remote_scope = s;
                    cx.notify();
                }))
            }));
        let (source_state, name_state) = (self.remote_source.clone(), self.remote_name.clone());
        let add = widgets::button("remote-add", "Add", Kind::Primary, blocked, t).on_click(
            cx.listener(move |this, _, _, cx| {
                let source = source_state.read(cx).as_str().trim().to_string();
                let typed = name_state.read(cx).as_str().trim().to_string();
                if source.is_empty() {
                    return;
                }
                let name = if typed.is_empty() {
                    remote_name_from_source(&source)
                } else {
                    valid_remote_name(&typed).then_some(typed)
                };
                let Some(name) = name else {
                    this.store.update(cx, |s, cx| {
                        s.notice = Some(
                            "Give the repository a name: letters, digits, '-', '_' and '.'".into(),
                        );
                        cx.notify();
                    });
                    return;
                };
                source_state.update(cx, |s, cx| s.emplace("", cx));
                name_state.update(cx, |s, cx| s.emplace("", cx));
                let scope = this.remote_scope;
                this.enqueue(
                    Op::RemoteAdd {
                        name: name.clone(),
                        source,
                        scope,
                    },
                    format!("Adding the repository {name}"),
                    cx,
                );
            }),
        );
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_4()
            .py_3()
            .child(field(
                "remote-source",
                &self.remote_source,
                "https://example.org/repo.flatpakrepo, or a file path",
                t,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().child(field(
                        "remote-name",
                        &self.remote_name,
                        "Name (optional: taken from the file name)",
                        t,
                    )))
                    .child(scopes)
                    .child(add),
            );
        card("Add a repository", vec![body.into_any_element()], t)
    }
}

fn field(
    id: &'static str,
    state: &Entity<InputState>,
    placeholder: &'static str,
    t: &Theme,
) -> impl IntoElement {
    div()
        .flex()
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
        )
}

fn row(title: String, subtitle: String, control: AnyElement, t: &Theme) -> AnyElement {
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
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(240.0))
                .gap(px(2.0))
                .child(div().truncate().text_sm().text_color(t.fg).child(title))
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(t.muted)
                        .child(subtitle),
                ),
        )
        .child(control)
        .into_any_element()
}

fn card(title: &str, rows: Vec<AnyElement>, t: &Theme) -> AnyElement {
    let empty = rows.is_empty();
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.fg)
                .child(title.to_string()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(t.surface)
                .border_1()
                .border_color(t.border)
                .overflow_hidden()
                .mt(px(-1.0))
                .children(rows)
                .children(empty.then(|| {
                    div()
                        .px_4()
                        .py_3()
                        .child(widgets::note("No repositories.", t))
                })),
        )
        .into_any_element()
}
