//! The Flathub account: its state in the store, the sign-in and account page, the Bookmarks
//! page and the bookmark button of the app page. The network and keyring work is
//! `emporio_core::account`; see there for how a sign-in goes without a web view.

use std::{collections::HashSet, sync::Arc, time::Duration};

use emporio_core::{
    App, Error,
    account::{Account, Favorite, Pending, Provider, Restored, User},
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::{
    app::{Emporio, PAGE_PAD, Page},
    explore::Card,
    input,
    store::{Load, Store},
    theme::{Theme, clear, metric, text, weight},
    widgets::{self, Kind},
};

/// Flathub renews the session with every request and drops it after 24 hours without one;
/// a running process asks this often.
const KEEP_ALIVE: Duration = Duration::from_secs(6 * 60 * 60);
const EXPIRED: &str = "Your Flathub session expired. Sign in again to use your bookmarks.";

/// Where a sign-in is.
#[derive(Clone)]
pub enum Flow {
    Idle,
    /// Flathub is preparing the flow for the named provider.
    Starting(String),
    /// The browser was sent to the provider; the user pastes the address it ends on.
    Waiting(Arc<Pending>),
    /// The pasted address is being exchanged for a session.
    Completing(Arc<Pending>),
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
        }
    }
}

impl Accounts {
    pub fn is_bookmarked(&self, id: &str) -> bool {
        matches!(&self.favorites, Load::Ready(list) if list.iter().any(|f| f.app_id == id))
    }
}

impl Store {
    /// Reads the stored session, checks it with Flathub, loads the bookmarks, and keeps the
    /// session alive for as long as the process runs.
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
                        Restored::Expired => s.notice = Some(EXPIRED.into()),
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
                    let verified = cx
                        .background_executor()
                        .spawn(async move { verifying.verify() })
                        .await;
                    let applied = this.update(cx, |s, cx| s.verified(verified, cx));
                    if applied.is_err() {
                        break;
                    }
                }
                first = false;
                cx.background_executor().timer(KEEP_ALIVE).await;
            }
        })
        .detach();
    }

    /// Takes in the result of asking Flathub who the session belongs to.
    fn verified(&mut self, result: emporio_core::Result<Option<User>>, cx: &mut Context<Self>) {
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
        self.notice = Some(EXPIRED.into());
        cx.notify();
    }

    fn signed_out(&mut self) {
        let a = &mut self.accounts;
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

    pub fn reopen_sign_in(&self, cx: &mut Context<Self>) {
        if let Flow::Waiting(pending) = &self.accounts.flow {
            cx.open_url(&pending.url);
        }
    }

    pub fn cancel_sign_in(&mut self, cx: &mut Context<Self>) {
        if matches!(self.accounts.flow, Flow::Waiting(_)) {
            self.accounts.flow = Flow::Idle;
            self.accounts.error = None;
            cx.notify();
        }
    }

    /// Exchanges the address the browser ended on for a session.
    pub fn finish_sign_in(&mut self, pasted: String, cx: &mut Context<Self>) {
        let Flow::Waiting(pending) = self.accounts.flow.clone() else {
            return;
        };
        self.accounts.error = None;
        self.accounts.flow = Flow::Completing(pending.clone());
        cx.notify();
        let account = self.accounts.account.clone();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { account.complete(&pending, &pasted) })
                .await;
            this.update(cx, |s, cx| {
                match done {
                    Ok(user) => {
                        s.accounts.user = Some(user);
                        s.accounts.flow = Flow::Idle;
                        s.reload_favorites(cx);
                    }
                    Err(e) => {
                        // The flow cookie survives a refused code: the user may paste again.
                        if let Flow::Completing(pending) = s.accounts.flow.clone() {
                            s.accounts.flow = Flow::Waiting(pending);
                        }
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
                    s.notice = Some(format!(
                        "Signed out here, but Flathub could not be told: {e}"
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
        cx.spawn(async move |this, cx| {
            let list = cx
                .background_executor()
                .spawn(async move { account.favorites() })
                .await;
            this.update(cx, |s, cx| {
                match list {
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
                        s.notice = Some(format!("Could not change the bookmark: {e}"));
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
                    Some("Signed in to Flathub".to_string()),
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
                    "Sign in to Flathub"
                } else {
                    "Flathub account"
                }
                .to_string(),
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
                                .text_size(px(text::SM))
                                .font_weight(weight::MEDIUM)
                                .child(label),
                        )
                        .children(sub.map(|s| {
                            div()
                                .truncate()
                                .text_size(px(text::XS))
                                .text_color(t.muted)
                                .child(s)
                        })),
                ),
            t,
        )
        .into_any_element()
    }

    pub fn render_account(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let user = self.store.read(cx).accounts.user.clone();
        let body = match user {
            Some(user) => self.signed_in_body(&user, t, cx),
            None => {
                self.store.update(cx, |s, cx| s.ensure_providers(cx));
                self.sign_in_body(t, cx)
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header("Flathub account", Vec::new(), t, cx))
            .child(
                div()
                    .id("account-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    fn signed_in_body(&mut self, user: &User, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let avatar = self.store.update(cx, |s, cx| {
            user.avatar.as_deref().and_then(|url| s.image(url, cx))
        });
        let count = match &self.store.read(cx).accounts.favorites {
            Load::Ready(list) => Some(list.len()),
            _ => None,
        };
        let summary = match count {
            Some(1) => "1 bookmarked app".to_string(),
            Some(n) => format!("{n} bookmarked apps"),
            None => "Loading your bookmarks…".to_string(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(20.0))
            .px(px(PAGE_PAD))
            .pb(px(PAGE_PAD))
            .max_w(px(640.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .p_4()
                    .rounded_lg()
                    .bg(t.surface)
                    .border_1()
                    .border_color(t.border)
                    .child(widgets::avatar(avatar, &user.name, 64.0, t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(div().truncate().text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).text_color(t.fg).child(user.name.clone()))
                            .children(user.login.as_ref().map(|l| div().truncate().text_sm().text_color(t.muted).child(format!("@{l}"))))
                            .child(div().pt_1().text_sm().text_color(t.fg_2).child(summary)),
                    ),
            )
            .child(widgets::note(
                "Your bookmarks are the favorites of your flathub.org account. The session is kept in the system keyring (or a private file when there is none) and renewed whenever you use it.",
                t,
            ))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(
                        widgets::button("open-bookmarks", "Open bookmarks", Kind::Primary, None, t)
                            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Bookmarks, cx))),
                    )
                    .child(
                        widgets::button("sign-out", "Sign out", Kind::Danger, None, t)
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.sign_out(cx)))),
                    ),
            )
            .into_any_element()
    }

    fn sign_in_body(&mut self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (flow, providers, error) = {
            let a = &self.store.read(cx).accounts;
            (a.flow.clone(), a.providers.clone(), a.error.clone())
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .px(px(PAGE_PAD))
            .pb(px(PAGE_PAD))
            .max_w(px(640.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.fg)
                            .child("Sign in to Flathub"),
                    )
                    .child(widgets::note(
                        "Bookmark apps and keep them in sync with flathub.org.",
                        t,
                    )),
            );
        match flow {
            Flow::Idle => {
                body = body.child(match providers {
                    Load::Loading => {
                        widgets::note("Loading the sign-in methods…", t).into_any_element()
                    }
                    Load::Failed(e) => div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(t.danger)
                                .child(format!("Flathub could not be reached: {e}")),
                        )
                        .child(
                            widgets::button("retry-providers", "Try again", Kind::Default, None, t)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.store.update(cx, |s, cx| s.retry_providers(cx))
                                })),
                        )
                        .into_any_element(),
                    Load::Ready(list) => div()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap_2()
                        .children(list.into_iter().enumerate().map(|(ix, provider)| {
                            let label = format!("Continue with {}", provider.name);
                            widgets::button(("provider", ix), &label, Kind::Default, None, t)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let provider = provider.clone();
                                    this.store.update(cx, |s, cx| s.begin_sign_in(provider, cx));
                                }))
                        }))
                        .into_any_element(),
                });
            }
            Flow::Starting(name) => {
                body = body.child(widgets::note(format!("Contacting Flathub for {name}…"), t))
            }
            Flow::Completing(_) => body = body.child(widgets::note("Signing in…", t)),
            Flow::Waiting(pending) => body = body.child(self.paste_step(&pending, t, cx)),
        }
        if let Some(error) = error {
            body = body.child(div().text_sm().text_color(t.danger).child(error));
        }
        body.into_any_element()
    }

    /// The second step: the browser is open on the provider; the user brings back the address.
    fn paste_step(&mut self, pending: &Pending, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let step = |n: &str, text: String| {
            div()
                .flex()
                .gap_3()
                .text_sm()
                .text_color(t.fg_2)
                .child(
                    div()
                        .flex_none()
                        .w(px(16.0))
                        .text_color(t.muted)
                        .child(format!("{n}.")),
                )
                .child(div().flex_1().child(text))
        };
        let field = div()
            .flex()
            .items_center()
            .h(px(36.0))
            .px_3()
            .rounded_md()
            .bg(t.surface)
            .border_1()
            .border_color(t.border)
            .child(div().flex_1().min_w_0().child(input::field(
                "signin-address",
                &self.signin_input,
                "https://flathub.org/login/…",
                t,
            )));
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(step("1", format!("Your browser opened {}. Sign in there and allow Flathub access.", pending.provider.name)))
            .child(step(
                "2",
                "The browser then lands on a flathub.org page. It may say the login failed; that is expected. Copy that page’s address from the address bar.".into(),
            ))
            .child(step("3", "Paste it here (an empty box uses the clipboard) and finish.".into()))
            .child(field)
            .child(
                div()
                    .flex()
                    .gap_3()
                    .child(widgets::button("finish-sign-in", "Finish sign-in", Kind::Primary, None, t).on_click(cx.listener(|this, _, _, cx| {
                        let typed = this.signin_input.read(cx).as_str().trim().to_string();
                        let pasted = if typed.is_empty() { cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default() } else { typed };
                        this.signin_input.update(cx, |s, cx| s.emplace("", cx));
                        this.store.update(cx, |s, cx| s.finish_sign_in(pasted, cx));
                    })))
                    .child(
                        widgets::button("reopen-browser", "Open the browser again", Kind::Default, None, t)
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.reopen_sign_in(cx)))),
                    )
                    .child(widgets::button("cancel-sign-in", "Cancel", Kind::Default, None, t).on_click(cx.listener(|this, _, _, cx| {
                        this.signin_input.update(cx, |s, cx| s.emplace("", cx));
                        this.store.update(cx, |s, cx| s.cancel_sign_in(cx));
                    }))),
            )
            .into_any_element()
    }

    pub fn render_bookmarks(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let favorites = self.store.read(cx).accounts.favorites.clone();
        let refresh = widgets::chip("refresh-bookmarks", "Refresh", None, false, t).on_click(
            cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.reload_favorites(cx))),
        );
        let (title, body) = match favorites {
            Load::Loading => (
                "Bookmarks".to_string(),
                div()
                    .px(px(PAGE_PAD))
                    .child(widgets::note("Loading your bookmarks…", t))
                    .into_any_element(),
            ),
            Load::Failed(e) => (
                "Bookmarks".to_string(),
                div()
                    .px(px(PAGE_PAD))
                    .child(widgets::note(
                        format!("Your bookmarks could not be loaded: {e}"),
                        t,
                    ))
                    .into_any_element(),
            ),
            Load::Ready(list) => {
                let ids: Vec<String> = {
                    let store = self.store.read(cx);
                    list.iter()
                        .filter(|f| store.visible(&f.app_id))
                        .map(|f| f.app_id.clone())
                        .collect()
                };
                let cards: Vec<Card> = ids.iter().map(|id| self.bookmark_card(id, cx)).collect();
                let title = format!("Bookmarks · {}", cards.len());
                let body = if cards.is_empty() {
                    div()
                        .px(px(PAGE_PAD))
                        .child(widgets::note("No bookmarks yet. Use the bookmark button on an app’s page to keep it here.", t))
                        .into_any_element()
                } else {
                    self.grid_list("bookmarks-grid", cards, window, cx)
                };
                (title, body)
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(self.header(&title, vec![refresh.into_any_element()], t, cx))
            .child(body)
            .into_any_element()
    }

    /// The card of a bookmarked app: from the catalog, else fetched from Flathub.
    fn bookmark_card(&mut self, id: &str, cx: &mut Context<Self>) -> Card {
        let state = self.store.update(cx, |s, cx| s.curated_app(id, cx));
        match state {
            Load::Ready(app) => Card::from(app.as_ref()),
            Load::Loading => Card {
                id: id.to_string(),
                name: id.to_string(),
                summary: "Loading…".into(),
                icon: None,
                verified: false,
            },
            Load::Failed(_) => Card {
                id: id.to_string(),
                name: id.to_string(),
                summary: "Not available on Flathub".into(),
                icon: None,
                verified: false,
            },
        }
    }

    /// The bookmark toggle of an app page; only for signed-in users and Flathub apps.
    pub fn bookmark_button(
        &mut self,
        app: &App,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let a = &self.store.read(cx).accounts;
        if a.user.is_none() || app.remote != "flathub" {
            return None;
        }
        let ready = matches!(a.favorites, Load::Ready(_));
        let on = a.is_bookmarked(&app.id);
        let busy = a.toggling.contains(&app.id);
        let hover = t.surface_2;
        let (icon, label) = if on {
            ("bookmark-filled", "Bookmarked")
        } else {
            ("bookmark", "Bookmark")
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
                    "Remove from your Flathub bookmarks"
                } else {
                    "Add to your Flathub bookmarks"
                },
            )
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |s, cx| s.toggle_bookmark(&id, cx))
            }))
            .into_any_element()
        } else {
            widgets::with_tooltip(button.opacity(0.5), "Waiting for Flathub").into_any_element()
        })
    }
}
