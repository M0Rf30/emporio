//! The Flathub account: its state in the store, the sign-in and account page, the Bookmarks
//! page and the bookmark button of the app page. The network and keyring work is
//! `emporio_core::account`; see there for how a sign-in goes without a web view.

use std::{collections::HashSet, ops::Range, rc::Rc, sync::Arc, time::Duration};

use emporio_core::{
    App, Error,
    account::{Account, Callback, Favorite, Pending, Provider, Restored, User},
};
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px, uniform_list,
};

use crate::{
    app::{Emporio, PAGE_PAD, Page},
    input,
    perms::{setting_row, settings_group, settings_scroll, settings_skeleton},
    store::{Load, Store},
    theme::{FiguresExt, Theme, clear, metric, text, weight},
    widgets::{self, Kind, TagSize, Tone},
};

/// Flathub ends a session 24 hours after the sign-in; a running process checks this often.
const VERIFY_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// How long after the window got the focus the clipboard is read: Wayland compositors announce
/// what it holds only after the focus.
const CLIPBOARD_DELAY: Duration = Duration::from_millis(200);

fn expired() -> String {
    emporio_core::fl!("system-account-expired")
}

/// Where a sign-in is.
#[derive(Clone)]
pub enum Flow {
    Idle,
    /// Flathub is preparing the flow for the named provider.
    Starting(String),
    /// The browser was sent to the provider; the user brings back the address it ends on.
    Waiting(Arc<Pending>),
    /// That address is being exchanged for a session.
    Completing,
}

pub struct Accounts {
    account: Arc<Account>,
    pub user: Option<User>,
    /// The stored session was looked up (it may take a keyring unlock).
    pub checked: bool,
    pub providers: Load<Vec<Provider>>,
    providers_requested: bool,
    pub flow: Flow,
    /// Why the last sign-in step failed, shown on the account page.
    pub error: Option<String>,
    pub favorites: Load<Vec<Favorite>>,
    /// Bookmark changes in flight, by app id.
    toggling: HashSet<String>,
    /// Changes with every sign-in and sign-out: an answer to a question asked under an
    /// earlier one is about a session that is gone.
    epoch: u64,
    /// Changes with every bookmark edit: a list fetched before it does not know the edit.
    edits: u64,
}

impl Default for Accounts {
    fn default() -> Accounts {
        Accounts {
            account: Arc::new(Account::new()),
            user: None,
            checked: false,
            providers: Load::Loading,
            providers_requested: false,
            flow: Flow::Idle,
            error: None,
            favorites: Load::Loading,
            toggling: HashSet::new(),
            epoch: 0,
            edits: 0,
        }
    }
}

impl Accounts {
    pub fn is_bookmarked(&self, id: &str) -> bool {
        matches!(&self.favorites, Load::Ready(list) if list.iter().any(|f| f.app_id == id))
    }
}

impl Store {
    /// Reads the stored session, checks it with Flathub, loads the bookmarks, and checks it
    /// again now and then for as long as the process runs.
    pub fn start_account(&mut self, cx: &mut Context<Self>) {
        let account = self.accounts.account.clone();
        cx.spawn(async move |this, cx| {
            let restoring = account.clone();
            let restored = cx
                .background_executor()
                .spawn(async move { restoring.restore() })
                .await;
            let alive = this
                .update(cx, |s, cx| {
                    s.accounts.checked = true;
                    match restored {
                        Restored::SignedIn(user) => s.accounts.user = Some(user),
                        Restored::Expired => s.notice = Some(expired()),
                        Restored::SignedOut => {}
                    }
                    cx.notify();
                    s.accounts.user.is_some()
                })
                .unwrap_or(false);
            let mut first = alive;
            loop {
                if first || account.signed_in() {
                    let verifying = account.clone();
                    let Ok(epoch) = this.update(cx, |s, _| s.accounts.epoch) else {
                        break;
                    };
                    let verified = cx
                        .background_executor()
                        .spawn(async move { verifying.verify() })
                        .await;
                    let applied = this.update(cx, |s, cx| s.verified(epoch, verified, cx));
                    if applied.is_err() {
                        break;
                    }
                }
                first = false;
                cx.background_executor().timer(VERIFY_INTERVAL).await;
            }
        })
        .detach();
    }

    /// Takes in the result of asking Flathub who the session belongs to.
    fn verified(
        &mut self,
        epoch: u64,
        result: emporio_core::Result<Option<User>>,
        cx: &mut Context<Self>,
    ) {
        if epoch != self.accounts.epoch {
            return;
        }
        match result {
            Ok(Some(user)) => {
                let was_in = self.accounts.user.is_some();
                self.accounts.user = Some(user);
                if !was_in || !matches!(self.accounts.favorites, Load::Ready(_)) {
                    self.reload_favorites(cx);
                }
            }
            Ok(None) => {
                if self.accounts.user.is_some() {
                    self.session_lost(cx);
                }
            }
            // Offline: keep what is stored.
            Err(e) => log::info!("could not check the Flathub session: {e}"),
        }
        cx.notify();
    }

    /// Flathub does not accept the session any more.
    fn session_lost(&mut self, cx: &mut Context<Self>) {
        self.signed_out();
        self.notice = Some(expired());
        cx.notify();
    }

    fn signed_out(&mut self) {
        let a = &mut self.accounts;
        a.epoch += 1;
        a.user = None;
        a.favorites = Load::Loading;
        a.toggling.clear();
        a.flow = Flow::Idle;
        a.error = None;
    }

    /// Fetches the sign-in methods the first time the account page needs them.
    fn ensure_providers(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.accounts.providers_requested, true) {
            return;
        }
        let account = self.accounts.account.clone();
        cx.spawn(async move |this, cx| {
            let providers = cx
                .background_executor()
                .spawn(async move { account.providers() })
                .await;
            this.update(cx, |s, cx| {
                s.accounts.providers = match providers {
                    Ok(list) => Load::Ready(list),
                    Err(e) => Load::Failed(e.to_string()),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn retry_providers(&mut self, cx: &mut Context<Self>) {
        self.accounts.providers = Load::Loading;
        self.accounts.providers_requested = false;
        self.ensure_providers(cx);
        cx.notify();
    }

    /// Asks Flathub to start a sign-in with `provider` and opens the provider in the browser.
    pub fn begin_sign_in(&mut self, provider: Provider, cx: &mut Context<Self>) {
        if !matches!(self.accounts.flow, Flow::Idle) {
            return;
        }
        self.accounts.error = None;
        self.accounts.flow = Flow::Starting(provider.name.clone());
        cx.notify();
        let account = self.accounts.account.clone();
        cx.spawn(async move |this, cx| {
            let begun = cx
                .background_executor()
                .spawn(async move { account.begin(&provider) })
                .await;
            this.update(cx, |s, cx| {
                match begun {
                    Ok(pending) => {
                        cx.open_url(&pending.url);
                        s.accounts.flow = Flow::Waiting(Arc::new(pending));
                    }
                    Err(e) => {
                        s.accounts.flow = Flow::Idle;
                        s.accounts.error = Some(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens the browser again, on a new flow: the one that is waiting may be too old for
    /// Flathub to accept.
    pub fn restart_sign_in(&mut self, cx: &mut Context<Self>) {
        if let Flow::Waiting(pending) = &self.accounts.flow {
            let provider = pending.provider.clone();
            self.accounts.flow = Flow::Idle;
            self.begin_sign_in(provider, cx);
        }
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(self.accounts.flow, Flow::Waiting(_)) {
            self.accounts.flow = Flow::Idle;
            self.accounts.error = None;
            cx.notify();
        }
    }

    /// Finishes the sign-in with the address the user pasted.
    pub fn finish_sign_in(&mut self, pasted: &str, cx: &mut Context<Self>) {
        let Flow::Waiting(pending) = self.accounts.flow.clone() else {
            return;
        };
        match pending.callback(pasted) {
            Ok(callback) => self.complete_sign_in(pending, callback, cx),
            Err(e) => {
                self.accounts.error = Some(e.to_string());
                cx.notify();
            }
        }
    }

    /// Finishes the waiting sign-in if the clipboard holds the address its browser ended on;
    /// says whether it did. Anything else in the clipboard is left alone.
    pub fn sign_in_from_clipboard(&mut self, cx: &mut Context<Self>) -> bool {
        let Flow::Waiting(pending) = self.accounts.flow.clone() else {
            return false;
        };
        let Some(callback) = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .and_then(|text| pending.callback(&text).ok())
        else {
            return false;
        };
        self.complete_sign_in(pending, callback, cx);
        true
    }

    /// Exchanges what the browser came back with for a session.
    fn complete_sign_in(
        &mut self,
        pending: Arc<Pending>,
        callback: Callback,
        cx: &mut Context<Self>,
    ) {
        self.accounts.error = None;
        self.accounts.flow = Flow::Completing;
        cx.notify();
        let account = self.accounts.account.clone();
        let flow = pending.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { account.complete(&flow, &callback) })
                .await;
            this.update(cx, |s, cx| {
                match done {
                    Ok(user) => {
                        s.accounts.epoch += 1;
                        s.accounts.user = Some(user);
                        s.accounts.flow = Flow::Idle;
                        s.reload_favorites(cx);
                    }
                    Err(e) => {
                        s.accounts.flow = match e {
                            Error::Auth(_) => Flow::Idle,
                            _ => Flow::Waiting(pending),
                        };
                        s.accounts.error = Some(e.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        let account = self.accounts.account.clone();
        self.signed_out();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { account.sign_out() })
                .await;
            if let Err(e) = result {
                this.update(cx, |s, cx| {
                    s.notice = Some(emporio_core::fl!(
                        "system-account-sign-out-failed",
                        error = e.to_string()
                    ));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Fetches the bookmarks; what is shown stays until the new list is in.
    pub fn reload_favorites(&mut self, cx: &mut Context<Self>) {
        if self.accounts.user.is_none() {
            return;
        }
        if !matches!(self.accounts.favorites, Load::Ready(_)) {
            self.accounts.favorites = Load::Loading;
        }
        let account = self.accounts.account.clone();
        let (epoch, edits) = (self.accounts.epoch, self.accounts.edits);
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move { account.favorites() })
                .await;
            this.update(cx, |s, cx| {
                if s.accounts.epoch != epoch {
                    return;
                }
                match list {
                    // Edited meanwhile: this list may not have the edit.
                    Ok(_) if s.accounts.edits != edits => {}
                    Ok(list) => s.accounts.favorites = Load::Ready(list),
                    Err(Error::Unauthorized) => {
                        if s.accounts.user.is_some() {
                            s.session_lost(cx);
                        }
                    }
                    Err(e) => {
                        if !matches!(s.accounts.favorites, Load::Ready(_)) {
                            s.accounts.favorites = Load::Failed(e.to_string());
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Bookmarks `id`, or removes the bookmark. The change shows at once and is undone if
    /// Flathub refuses it.
    pub fn toggle_bookmark(&mut self, id: &str, cx: &mut Context<Self>) {
        let Load::Ready(list) = &mut self.accounts.favorites else {
            return;
        };
        if !self.accounts.toggling.insert(id.to_string()) {
            return;
        }
        let wanted = !list.iter().any(|f| f.app_id == id);
        set_listed(list, id, wanted);
        self.accounts.edits += 1;
        cx.notify();
        let account = self.accounts.account.clone();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let key = id.clone();
            let result = cx
                .background_executor()
                .spawn(async move { account.set_favorite(&id, wanted) })
                .await;
            this.update(cx, |s, cx| {
                s.accounts.toggling.remove(&key);
                s.accounts.edits += 1;
                match result {
                    Ok(()) => {}
                    Err(Error::Unauthorized) => {
                        if s.accounts.user.is_some() {
                            s.session_lost(cx);
                        }
                    }
                    Err(e) => {
                        if let Load::Ready(list) = &mut s.accounts.favorites {
                            set_listed(list, &key, !wanted);
                        }
                        s.notice = Some(emporio_core::fl!(
                            "system-account-bookmark-failed",
                            error = e.to_string()
                        ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// Puts `id` at the top of `list`, or takes it out.
fn set_listed(list: &mut Vec<Favorite>, id: &str, listed: bool) {
    list.retain(|f| f.app_id != id);
    if listed {
        list.insert(
            0,
            Favorite {
                app_id: id.to_string(),
                created_at: None,
            },
        );
    }
}

impl Emporio {
    /// The window got the focus: finishes a waiting sign-in if the user copied the address its
    /// browser ended on.
    pub fn back_from_browser(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.store.read(cx).accounts.flow, Flow::Waiting(_)) {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CLIPBOARD_DELAY).await;
            this.update(cx, |this, cx| {
                if this.store.update(cx, |s, cx| s.sign_in_from_clipboard(cx)) {
                    this.signin_input.update(cx, |s, cx| s.emplace("", cx));
                }
            })
            .ok();
        })
        .detach();
    }

    /// The sidebar footer: the user ("Signed in to Flathub"), or the way to sign in. In the
    /// rail only the picture shows.
    pub fn account_entry(&mut self, rail: bool, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.stack[0] == Page::Account;
        let (user, checked) = {
            let a = &self.store.read(cx).accounts;
            (a.user.clone(), a.checked)
        };
        let hover = t.surface_2;
        let (lead, label, sub) = match &user {
            Some(user) => {
                let avatar = self.store.update(cx, |s, cx| {
                    user.avatar.as_deref().and_then(|url| s.image(url, cx))
                });
                (
                    widgets::avatar(avatar, &user.name, 24.0, t),
                    user.name.clone(),
                    Some(emporio_core::fl!("system-account-signed-in")),
                )
            }
            None => (
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .child(widgets::icon("user", 16.0, t.muted))
                    .into_any_element(),
                if checked {
                    emporio_core::fl!("system-account-sign-in")
                } else {
                    emporio_core::fl!("system-account-title")
                },
                None,
            ),
        };
        if rail {
            let el = div()
                .id("account")
                .flex()
                .items_center()
                .justify_center()
                .size(px(40.0))
                .rounded(px(metric::RADIUS_SM))
                .cursor_pointer()
                .bg(if selected { t.surface_2 } else { clear() })
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Account, cx)))
                .child(lead);
            return widgets::with_tooltip(widgets::focusable(el, t), label).into_any_element();
        }
        widgets::focusable(
            div()
                .id("account")
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py(px(8.0))
                .rounded(px(metric::RADIUS_SM))
                .cursor_pointer()
                .bg(if selected { t.surface_2 } else { clear() })
                .text_color(if selected { t.fg } else { t.fg_2 })
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Account, cx)))
                .child(lead)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(text::SM)
                                .font_weight(weight::MEDIUM)
                                .child(label),
                        )
                        .children(sub.map(|s| {
                            div()
                                .truncate()
                                .text_size(text::XS)
                                .text_color(t.muted)
                                .child(s)
                        })),
                ),
            t,
        )
        .into_any_element()
    }

    pub fn render_account(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let user = self.store.read(cx).accounts.user.clone();
        let (banner, body) = match user {
            Some(user) => (None, self.signed_in_body(&user, t, cx)),
            None => {
                self.store.update(cx, |s, cx| s.ensure_providers(cx));
                self.sign_in_body(window, t, cx)
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(
                &emporio_core::fl!("system-account-title"),
                Vec::new(),
                t,
                cx,
            ))
            .children(banner)
            .child(settings_scroll("account-page", body))
            .into_any_element()
    }

    fn signed_in_body(&mut self, user: &User, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let avatar = self.store.update(cx, |s, cx| {
            user.avatar.as_deref().and_then(|url| s.image(url, cx))
        });
        let favorites = self.store.read(cx).accounts.favorites.clone();
        let summary = match &favorites {
            Load::Ready(list) => {
                emporio_core::fl!("system-account-bookmarked-count", count = list.len())
            }
            Load::Loading => emporio_core::fl!("system-account-bookmarks-loading"),
            Load::Failed(e) => {
                emporio_core::fl!("system-account-bookmarks-failed", error = e.clone())
            }
        };
        let who = div()
            .flex()
            .items_center()
            .gap_4()
            .p_4()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .border_1()
            .border_color(t.border_soft)
            .child(widgets::avatar(avatar, &user.name, metric::ICON_MD, t))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(text::MD)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(user.name.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(match &user.login {
                                Some(login) => emporio_core::fl!(
                                    "system-account-signed-in-as",
                                    login = login.clone()
                                ),
                                None => emporio_core::fl!("system-account-signed-in"),
                            }),
                    ),
            )
            .child(
                widgets::button(
                    "sign-out",
                    &emporio_core::fl!("system-account-sign-out"),
                    Kind::Danger,
                    None,
                    t,
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.sign_out(cx))),
                ),
            );
        let open = widgets::button(
            "open-bookmarks",
            &emporio_core::fl!("system-account-open-bookmarks"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Bookmarks, cx)));
        div()
            .flex()
            .flex_col()
            .gap(px(28.0))
            .child(who)
            .child(settings_group(
                &emporio_core::fl!("system-account-bookmarks"),
                Some(&emporio_core::fl!("system-account-bookmarks-hint")),
                vec![
                    setting_row(
                        emporio_core::fl!("system-account-your-bookmarks"),
                        Some(summary),
                        false,
                        false,
                        open.into_any_element(),
                        t,
                    )
                    .into_any_element(),
                ],
                t,
            ))
            .into_any_element()
    }

    /// The sign-in page: the banner to show under the header, if any, and the body.
    fn sign_in_body(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> (Option<Div>, AnyElement) {
        let (flow, providers, error) = {
            let a = &self.store.read(cx).accounts;
            (a.flow.clone(), a.providers.clone(), a.error.clone())
        };
        let mut banner = None;
        let mut body = div().flex().flex_col().gap(px(28.0)).child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(widgets::section_header(
                    &emporio_core::fl!("system-account-sign-in"),
                    None,
                    t,
                ))
                .child(widgets::note(
                    emporio_core::fl!("system-account-sign-in-hint"),
                    t,
                )),
        );
        match flow {
            Flow::Idle => {
                body = body.child(match providers {
                    Load::Loading => settings_skeleton(
                        &emporio_core::fl!("system-account-sign-in-with"),
                        6,
                        3,
                        t,
                    ),
                    Load::Failed(e) => {
                        let retry = widgets::button(
                            "retry-providers",
                            &emporio_core::fl!("system-try-again"),
                            Kind::Default,
                            None,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.retry_providers(cx))
                        }));
                        banner = Some(widgets::banner(
                            Tone::Danger,
                            &emporio_core::fl!("system-account-unreachable"),
                            &e,
                            vec![retry.into_any_element()],
                            PAGE_PAD,
                            t,
                        ));
                        widgets::empty_state(
                            "user",
                            &emporio_core::fl!("system-account-providers-unavailable"),
                            &emporio_core::fl!("system-account-providers-unavailable-hint"),
                            None,
                            t,
                        )
                        .into_any_element()
                    }
                    Load::Ready(list) if list.is_empty() => widgets::empty_state(
                        "user",
                        &emporio_core::fl!("system-account-no-providers"),
                        &emporio_core::fl!("system-account-no-providers-hint"),
                        None,
                        t,
                    )
                    .into_any_element(),
                    Load::Ready(list) => {
                        let rows = list
                            .into_iter()
                            .enumerate()
                            .map(|(ix, provider)| {
                                let name = provider.name.clone();
                                let button = widgets::button(
                                    ("provider", ix),
                                    &emporio_core::fl!("system-account-continue"),
                                    Kind::Default,
                                    None,
                                    t,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let provider = provider.clone();
                                    this.store.update(cx, |s, cx| s.begin_sign_in(provider, cx));
                                }));
                                setting_row(
                                    name,
                                    Some(emporio_core::fl!("system-account-opens-browser")),
                                    false,
                                    false,
                                    button.into_any_element(),
                                    t,
                                )
                                .into_any_element()
                            })
                            .collect();
                        settings_group(
                            &emporio_core::fl!("system-account-sign-in-with"),
                            Some(&emporio_core::fl!("system-account-sign-in-how")),
                            rows,
                            t,
                        )
                    }
                });
            }
            Flow::Starting(name) => {
                body = body.child(settings_group(
                    &emporio_core::fl!("system-account-sign-in-with"),
                    None,
                    vec![
                        setting_row(
                            emporio_core::fl!("system-account-contacting", name = name),
                            None,
                            false,
                            false,
                            div().into_any_element(),
                            t,
                        )
                        .into_any_element(),
                    ],
                    t,
                ))
            }
            Flow::Completing => {
                body = body.child(settings_group(
                    &emporio_core::fl!("system-account-sign-in-with"),
                    None,
                    vec![
                        setting_row(
                            emporio_core::fl!("system-account-signing-in"),
                            None,
                            false,
                            false,
                            div().into_any_element(),
                            t,
                        )
                        .into_any_element(),
                    ],
                    t,
                ))
            }
            Flow::Waiting(pending) => body = body.child(self.paste_step(&pending, window, t, cx)),
        }
        if let Some(error) = error {
            // Waiting: the user may paste again or open the browser again.
            let actions = if matches!(self.store.read(cx).accounts.flow, Flow::Waiting(_)) {
                vec![
                    widgets::button(
                        "reopen-browser-banner",
                        &emporio_core::fl!("system-account-open-browser"),
                        Kind::Default,
                        None,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.restart_sign_in(cx))
                    }))
                    .into_any_element(),
                ]
            } else {
                Vec::new()
            };
            banner = Some(widgets::banner(
                Tone::Danger,
                &emporio_core::fl!("system-account-sign-in-failed"),
                &error,
                actions,
                PAGE_PAD,
                t,
            ));
        }
        (banner, body.into_any_element())
    }

    /// The second step: the browser is open on the provider; the user brings back the address.
    fn paste_step(
        &mut self,
        pending: &Pending,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step = |n: &str, text: String| {
            div()
                .flex()
                .items_start()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(20.0))
                        .rounded_full()
                        .bg(t.surface_3)
                        .text_size(text::XS)
                        .text_color(t.fg_2)
                        .num()
                        .child(n.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(text::BASE)
                        .text_color(t.fg_2)
                        .child(text),
                )
        };
        let finish = |this: &mut Emporio, cx: &mut Context<Emporio>| {
            let typed = this.signin_input.read(cx).as_str().trim().to_string();
            let pasted = if typed.is_empty() {
                cx.read_from_clipboard()
                    .and_then(|c| c.text())
                    .unwrap_or_default()
            } else {
                typed
            };
            this.signin_input.update(cx, |s, cx| s.emplace("", cx));
            this.store.update(cx, |s, cx| s.finish_sign_in(&pasted, cx));
        };
        let steps = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .on_action(cx.listener(move |this, _: &input::Enter, _, cx| finish(this, cx)))
            .child(step(
                "1",
                emporio_core::fl!(
                    "system-account-step-1",
                    name = pending.provider.name.clone()
                ),
            ))
            .child(step("2", emporio_core::fl!("system-account-step-2")))
            .child(step("3", emporio_core::fl!("system-account-step-3")))
            .child(input::framed(
                "signin-address",
                &self.signin_input,
                "https://flathub.org/login/…",
                window,
                t,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        widgets::button(
                            "finish-sign-in",
                            &emporio_core::fl!("system-account-finish"),
                            Kind::Primary,
                            None,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| finish(this, cx))),
                    )
                    .child(
                        widgets::button(
                            "reopen-browser",
                            &emporio_core::fl!("system-account-open-browser-again"),
                            Kind::Default,
                            None,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.store.update(cx, |s, cx| s.restart_sign_in(cx))
                        })),
                    )
                    .child(
                        widgets::button(
                            "cancel-sign-in",
                            &emporio_core::fl!("system-account-cancel"),
                            Kind::Ghost,
                            None,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.signin_input.update(cx, |s, cx| s.emplace("", cx));
                            this.store.update(cx, |s, cx| s.cancel_sign_in(cx));
                        })),
                    ),
            );
        settings_group(
            &emporio_core::fl!(
                "system-account-finish-title",
                name = pending.provider.name.clone()
            ),
            None,
            vec![steps.into_any_element()],
            t,
        )
    }

    pub fn render_bookmarks(
        &mut self,
        _window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let favorites = self.store.read(cx).accounts.favorites.clone();
        let mut banner = None;
        let mut actions = Vec::new();
        let body = match favorites {
            Load::Loading => div()
                .flex()
                .flex_col()
                .px(px(PAGE_PAD))
                .children((0..6).map(|ix| widgets::skeleton_row(ix, t.bg, t)))
                .into_any_element(),
            Load::Failed(e) => {
                let retry = widgets::button(
                    "retry-bookmarks",
                    &emporio_core::fl!("system-try-again"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, |s, cx| s.reload_favorites(cx))
                }));
                banner = Some(widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("system-account-bookmarks-load-failed"),
                    &e,
                    vec![retry.into_any_element()],
                    PAGE_PAD,
                    t,
                ));
                div().into_any_element()
            }
            Load::Ready(list) => {
                let ids: Vec<String> = {
                    let store = self.store.read(cx);
                    list.iter()
                        .filter(|f| store.visible(&f.app_id))
                        .map(|f| f.app_id.clone())
                        .collect()
                };
                actions.push(
                    div()
                        .text_size(text::SM)
                        .text_color(t.muted)
                        .num()
                        .child(emporio_core::fl!(
                            "system-account-apps-count",
                            count = ids.len()
                        ))
                        .into_any_element(),
                );
                actions.push(
                    widgets::icon_button(
                        "refresh-bookmarks",
                        "refresh",
                        &emporio_core::fl!("system-account-refresh"),
                        None,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.reload_favorites(cx))
                    }))
                    .into_any_element(),
                );
                if ids.is_empty() {
                    widgets::empty_state(
                        "bookmark",
                        &emporio_core::fl!("system-account-no-bookmarks"),
                        &emporio_core::fl!("system-account-no-bookmarks-hint"),
                        None,
                        t,
                    )
                    .into_any_element()
                } else {
                    let ids = Rc::new(ids);
                    uniform_list(
                        "bookmarks-list",
                        ids.len(),
                        cx.processor(move |this, range: Range<usize>, _, cx| {
                            let t = Theme::get(cx);
                            range
                                .map(|ix| this.bookmark_row(ix, &ids[ix], &t, cx))
                                .collect()
                        }),
                    )
                    .flex_1()
                    .w_full()
                    .into_any_element()
                }
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(
                &emporio_core::fl!("system-account-bookmarks"),
                actions,
                t,
                cx,
            ))
            .children(banner)
            .child(body)
            .into_any_element()
    }

    /// One bookmark: the app's icon first, its name and what it is, the tag, and the
    /// way to take the bookmark away. The app is the catalog's, else fetched from Flathub.
    fn bookmark_row(
        &mut self,
        ix: usize,
        id: &str,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.store.update(cx, |s, cx| s.curated_app(id, cx));
        let app = match state {
            Load::Ready(app) => app,
            Load::Loading => {
                return widgets::skeleton_row(ix, t.bg, t)
                    .px(px(PAGE_PAD))
                    .into_any_element();
            }
            Load::Failed(_) => {
                return self.bookmark_line(
                    ix,
                    id,
                    id.to_string(),
                    emporio_core::fl!("system-account-unavailable"),
                    None,
                    None,
                    t,
                    cx,
                );
            }
        };
        let summary = match &app.developer {
            Some(dev) if !app.summary.is_empty() => format!("{dev} · {}", app.summary),
            Some(dev) => dev.clone(),
            None => app.summary.clone(),
        };
        let tag = self.app_tag(("bm-tag", ix), &app, TagSize::Sm, t.bg, t, cx);
        let icon = self.store.update(cx, |s, cx| s.icon(app.icon.as_ref(), cx));
        self.bookmark_line(ix, id, app.name.clone(), summary, icon, tag, t, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn bookmark_line(
        &mut self,
        ix: usize,
        id: &str,
        name: String,
        summary: String,
        icon: Option<std::path::PathBuf>,
        tag: Option<AnyElement>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (open, remove) = (id.to_string(), id.to_string());
        let hover = t.surface_2;
        let hint = self.store.read(cx).sources_hint(id);
        let info = widgets::focusable(
            div()
                .id(("bm-open", ix))
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_3()
                .h_full()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.open_app(&open, cx)))
                .child(widgets::app_icon(icon, &name, metric::ICON_SM, t))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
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
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(text::SM)
                                        .text_color(t.muted)
                                        .child(summary),
                                )
                                .children(hint.map(|hint| widgets::sources_label(hint, t))),
                        ),
                ),
            t,
        );
        div()
            .flex()
            .items_center()
            .gap_3()
            .h(px(metric::H_ROW_APP))
            .px(px(PAGE_PAD))
            .border_b_1()
            .border_color(t.border_soft)
            .hover(move |s| s.bg(hover))
            .child(info)
            .children(tag)
            .child(
                widgets::icon_button(
                    ("bm-remove", ix),
                    "bookmark-filled",
                    &emporio_core::fl!("system-account-remove-bookmark"),
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store
                        .update(cx, |s, cx| s.toggle_bookmark(&remove, cx))
                })),
            )
            .into_any_element()
    }

    /// The bookmark toggle of an app page; only for signed-in users and Flathub apps.
    pub fn bookmark_button(
        &mut self,
        app: &App,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let store = self.store.read(cx);
        let a = &store.accounts;
        let from_flathub = store
            .remotes
            .iter()
            .any(|r| r.name == app.remote && crate::remotes::is_flathub_url(&r.url));
        if a.user.is_none() || !from_flathub {
            return None;
        }
        let ready = matches!(a.favorites, Load::Ready(_));
        let on = a.is_bookmarked(&app.id);
        let busy = a.toggling.contains(&app.id);
        let hover = t.surface_2;
        let (icon, label) = if on {
            (
                "bookmark-filled",
                emporio_core::fl!("system-account-bookmarked"),
            )
        } else {
            ("bookmark", emporio_core::fl!("system-account-bookmark"))
        };
        let button = div()
            .id("bookmark")
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(32.0))
            .px_3()
            .rounded_md()
            .border_1()
            .border_color(if on { t.accent } else { t.border })
            .bg(if on { t.accent_tint } else { t.surface })
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.fg_2)
            .child(widgets::icon(
                icon,
                16.0,
                if on { t.accent } else { t.muted },
            ))
            .child(label);
        let id = app.id.clone();
        Some(if ready && !busy {
            widgets::with_tooltip(
                button,
                if on {
                    emporio_core::fl!("system-account-bookmark-remove-tip")
                } else {
                    emporio_core::fl!("system-account-bookmark-add-tip")
                },
            )
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |s, cx| s.toggle_bookmark(&id, cx))
            }))
            .into_any_element()
        } else {
            widgets::with_tooltip(
                button.opacity(0.5),
                emporio_core::fl!("system-account-waiting"),
            )
            .into_any_element()
        })
    }
}
