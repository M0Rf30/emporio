//! Ratings and reviews from ODRS (the service GNOME Software uses) on the app page: a
//! rating cell in the metadata strip, a Reviews section with the histogram and the reviews,
//! and the dialog that writes one. Everything is fetched in the background on first use and
//! decorates the page: a service that cannot be reached leaves the cell and the section out.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use emporio_core::{
    App,
    odrs::{self, Histogram, NewReview, Odrs, Problem, Review, Vote},
};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point,
    prelude::FluentBuilder, px, relative,
};

use crate::{
    app::Emporio,
    input::{self, InputState},
    page::{cell, strip_value},
    store::{Load, Store},
    theme::{FiguresExt, Theme, metric, text, weight},
    widgets::{self, Kind},
};

/// Reviews listed before "Show all".
const SHOWN: usize = 5;
/// A failed fetch is tried again after this long, when the page is next drawn.
const RETRY_AFTER: Duration = Duration::from_secs(60);

/// How the review a user is writing is going.
#[derive(Clone, Debug, Default, PartialEq)]
enum Submit {
    #[default]
    Idle,
    Busy,
    Failed(String),
}

/// What ODRS knows, by app id, and what is being done with it.
pub struct Reviews {
    odrs: Odrs,
    ratings: HashMap<String, Load<Option<Histogram>>>,
    list: HashMap<String, Load<Arc<Vec<Review>>>>,
    failed_at: HashMap<String, Instant>,
    /// The newest fetch of each app's list: an answer of an older one (asked before a vote,
    /// a removal or a new review) would overwrite the fresher list, so it is dropped.
    list_gen: HashMap<String, u64>,
    /// Reviews with a vote, report or removal on its way.
    pending: HashSet<i64>,
    /// What went wrong with the last of those, for the section.
    notice: Option<String>,
    /// The app whose "Write a review" dialog is open.
    dialog: Option<String>,
    sending: Submit,
}

impl Default for Reviews {
    fn default() -> Reviews {
        Reviews {
            odrs: Odrs::new(),
            ratings: HashMap::new(),
            list: HashMap::new(),
            failed_at: HashMap::new(),
            list_gen: HashMap::new(),
            pending: HashSet::new(),
            notice: None,
            dialog: None,
            sending: Submit::Idle,
        }
    }
}

impl Reviews {
    /// Starts a new generation of `id`'s list; the answers of the earlier ones are stale.
    fn next_gen(&mut self, id: &str) -> u64 {
        let gen_ = self.list_gen.entry(id.to_string()).or_insert(0);
        *gen_ += 1;
        *gen_
    }

    fn retry(&self, key: &str) -> bool {
        self.failed_at
            .get(key)
            .is_some_and(|at| at.elapsed() > RETRY_AFTER)
    }
}

/// The text of a failure from ODRS or the network, without the "network error" lead that
/// would blame the connection for a refusal.
fn detail(e: &emporio_core::Error) -> String {
    match e {
        emporio_core::Error::Http(d) => d.clone(),
        e => e.to_string(),
    }
}

impl Store {
    /// The star histogram of `id`: ODRS's ratings are one download for every app, so this is
    /// quick after the first app. `Ready(None)` for an app nobody reviewed.
    pub fn rating(&mut self, id: &str, cx: &mut Context<Self>) -> Load<Option<Histogram>> {
        let key = format!("ratings:{id}");
        let retry = matches!(self.reviews.ratings.get(id), Some(Load::Failed(_)))
            && self.reviews.retry(&key);
        if let Some(state) = self.reviews.ratings.get(id).filter(|_| !retry) {
            return state.clone();
        }
        self.reviews.ratings.insert(id.to_string(), Load::Loading);
        let odrs = self.reviews.odrs.clone();
        let id = id.to_string();
        cx.spawn(async move |this, cx| {
            let asked = id.clone();
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let ratings = odrs.ratings(&asked);
                    // Reads who this user is here, not on the UI thread when the dialog opens.
                    let _ = odrs.user_hash();
                    ratings
                })
                .await;
            this.update(cx, |s, cx| {
                let state = match loaded {
                    Ok(h) => Load::Ready(h),
                    Err(e) => {
                        log::debug!("ODRS ratings of {id}: {e}");
                        s.reviews.failed_at.insert(key, Instant::now());
                        Load::Failed(detail(&e))
                    }
                };
                s.reviews.ratings.insert(id, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// The reviews of `id`, fetched on first use.
    fn reviews_of(
        &mut self,
        id: &str,
        version: &str,
        cx: &mut Context<Self>,
    ) -> Load<Arc<Vec<Review>>> {
        let key = format!("list:{id}");
        let retry =
            matches!(self.reviews.list.get(id), Some(Load::Failed(_))) && self.reviews.retry(&key);
        if let Some(state) = self.reviews.list.get(id).filter(|_| !retry) {
            return state.clone();
        }
        self.reviews.list.insert(id.to_string(), Load::Loading);
        let generation = self.reviews.next_gen(id);
        let odrs = self.reviews.odrs.clone();
        let (id, version) = (id.to_string(), version.to_string());
        cx.spawn(async move |this, cx| {
            let asked = (id.clone(), version);
            let loaded = cx
                .background_executor()
                .spawn(async move { odrs.reviews(&asked.0, &asked.1) })
                .await;
            this.update(cx, |s, cx| {
                if s.reviews.list_gen.get(&id) != Some(&generation) {
                    return;
                }
                let state = match loaded {
                    Ok(list) => Load::Ready(Arc::new(list)),
                    Err(e) => {
                        log::debug!("ODRS reviews of {id}: {e}");
                        s.reviews.failed_at.insert(key, Instant::now());
                        Load::Failed(detail(&e))
                    }
                };
                s.reviews.list.insert(id, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
        Load::Loading
    }

    /// Votes on, reports or (for the user's own) removes a review.
    fn act_on_review(
        &mut self,
        id: String,
        review: Review,
        vote: Option<Vote>,
        cx: &mut Context<Self>,
    ) {
        if !self.reviews.pending.insert(review.id) {
            return;
        }
        self.reviews.notice = None;
        cx.notify();
        let odrs = self.reviews.odrs.clone();
        cx.spawn(async move |this, cx| {
            let acted = review.clone();
            let done = cx
                .background_executor()
                .spawn(async move {
                    match vote {
                        Some(v) => odrs.vote(&acted, v),
                        None => odrs.remove(&acted),
                    }
                })
                .await;
            this.update(cx, |s, cx| {
                s.reviews.pending.remove(&review.id);
                match done {
                    Ok(()) => s.review_acted(&id, &review, vote),
                    Err(e) => {
                        log::debug!("ODRS: {e}");
                        s.reviews.notice = Some(detail(&e));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows what ODRS accepted: the vote counted, or the review gone.
    fn review_acted(&mut self, id: &str, review: &Review, vote: Option<Vote>) {
        // A fetch still running was asked before this and would undo it: forget it, and drop
        // a list that was only loading so that it is asked again.
        self.reviews.next_gen(id);
        if matches!(self.reviews.list.get(id), Some(Load::Loading)) {
            self.reviews.list.remove(id);
        }
        if let Some(Load::Ready(list)) = self.reviews.list.get_mut(id) {
            let mut reviews = (**list).clone();
            match vote {
                Some(v) => {
                    if let Some(r) = reviews.iter_mut().find(|r| r.id == review.id) {
                        r.voted = true;
                        match v {
                            Vote::Helpful => r.up += 1,
                            Vote::NotHelpful => r.down += 1,
                            Vote::Report => {}
                        }
                    }
                }
                None => reviews.retain(|r| r.id != review.id),
            }
            *list = Arc::new(reviews);
        }
        if vote.is_none()
            && let Some(Load::Ready(Some(h))) = self.reviews.ratings.get_mut(id)
            && let Some(n) = h.stars.get_mut(usize::from(review.stars) - 1)
        {
            *n = n.saturating_sub(1);
        }
    }

    /// Publishes the review the dialog holds, then shows it in the list.
    fn submit_review(&mut self, id: String, version: String, draft: Draft, cx: &mut Context<Self>) {
        if self.reviews.sending == Submit::Busy {
            return;
        }
        self.reviews.sending = Submit::Busy;
        cx.notify();
        let odrs = self.reviews.odrs.clone();
        cx.spawn(async move |this, cx| {
            let (asked, v, d) = (id.clone(), version, draft.clone());
            let done = cx
                .background_executor()
                .spawn(async move {
                    odrs.submit(&NewReview {
                        app_id: &asked,
                        version: &v,
                        stars: d.stars,
                        display_name: &d.name,
                        summary: &d.summary,
                        text: &d.text,
                    })
                })
                .await;
            this.update(cx, |s, cx| {
                match done {
                    Ok(()) => {
                        s.reviews.sending = Submit::Idle;
                        s.reviews.dialog = None;
                        s.reviews.notice = None;
                        // The list is fetched again with the new review in it, and the
                        // cached histogram, which has a day's delay, counts it already.
                        s.reviews.list.remove(&id);
                        s.reviews.next_gen(&id);
                        let h = match s.reviews.ratings.get(&id) {
                            Some(Load::Ready(Some(h))) => *h,
                            _ => Histogram::default(),
                        };
                        let mut h = h;
                        h.stars[usize::from(draft.stars) - 1] += 1;
                        s.reviews.ratings.insert(id, Load::Ready(Some(h)));
                    }
                    Err(e) => {
                        log::debug!("ODRS submit: {e}");
                        s.reviews.sending = Submit::Failed(detail(&e));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// What the dialog collected.
#[derive(Clone, Debug)]
struct Draft {
    stars: u8,
    name: String,
    summary: String,
    text: String,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    Helpful,
    Newest,
}

/// The reviews UI's own state: the order, whether all reviews are listed, and the fields and
/// rating of the dialog.
pub struct ReviewsUi {
    sort: Sort,
    all: bool,
    stars: u8,
    name: Entity<InputState>,
    summary: Entity<InputState>,
    text: Entity<InputState>,
}

impl ReviewsUi {
    pub fn new<T: 'static>(cx: &mut Context<T>) -> ReviewsUi {
        ReviewsUi {
            sort: Sort::default(),
            all: false,
            stars: 0,
            name: input::new_state(cx),
            summary: input::new_state(cx),
            text: input::new_state(cx),
        }
    }
}

/// Five stars, `filled` of them solid.
fn stars(filled: u8, size: f32, t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .children((1..=5u8).map(|n| {
            if n <= filled {
                widgets::icon("star-filled", size, t.accent_fg).into_any_element()
            } else {
                widgets::icon("star", size, t.meta).into_any_element()
            }
        }))
}

/// `4.1` in the language's decimal separator.
fn average_text(avg: f32) -> String {
    format!("{avg:.1}").replace('.', &emporio_core::fl!("shell-decimal-separator"))
}

fn problem_text(p: Problem) -> String {
    match p {
        Problem::NoStars => emporio_core::fl!("reviews-problem-stars"),
        Problem::NoName => emporio_core::fl!("reviews-problem-name"),
        Problem::TooShort => {
            emporio_core::fl!("reviews-problem-short", min = (odrs::MIN_TEXT as u64))
        }
        Problem::TooLong => emporio_core::fl!(
            "reviews-problem-long",
            summary = (odrs::MAX_SUMMARY as u64),
            text = (odrs::MAX_TEXT as u64)
        ),
        Problem::Markup => emporio_core::fl!("reviews-problem-markup"),
    }
}

/// The app's current version, which ODRS weighs when ranking reviews.
fn version_of(app: &App) -> String {
    app.releases
        .first()
        .map(|r| r.version.clone())
        .unwrap_or_default()
}

impl Emporio {
    /// The Rating cell of the metadata strip; `None` until the ratings are in, and when ODRS
    /// has no review of the app or cannot be reached.
    pub fn rating_cell(
        &mut self,
        app: &App,
        cx: &mut Context<Self>,
        t: &Theme,
    ) -> Option<gpui::Div> {
        let Load::Ready(Some(h)) = self.store.update(cx, |s, cx| s.rating(&app.id, cx)) else {
            return None;
        };
        let avg = h.average()?;
        Some(cell(
            &emporio_core::fl!("reviews-strip-label"),
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(widgets::icon("star-filled", 20., t.accent_fg))
                .child(strip_value(average_text(avg), t.fg))
                .into_any_element(),
            Some(emporio_core::fl!(
                "reviews-count",
                count = u64::from(h.total())
            )),
            t,
        ))
    }

    /// The Reviews section: the histogram, then the reviews. `None` while the ratings load
    /// and when ODRS cannot be reached.
    pub fn reviews_section(
        &mut self,
        app: &Arc<App>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Load::Ready(histogram) = self.store.update(cx, |s, cx| s.rating(&app.id, cx)) else {
            return None;
        };
        let histogram = histogram.filter(|h| h.total() > 0);
        // An app without reviews has none to fetch.
        let list = match histogram {
            Some(_) => Some(
                self.store
                    .update(cx, |s, cx| s.reviews_of(&app.id, &version_of(app), cx)),
            ),
            None => None,
        };
        let (notice, can_write) = {
            let r = &self.store.read(cx).reviews;
            (r.notice.clone(), r.odrs.user_hash().is_some())
        };
        let mine = matches!(&list, Some(Load::Ready(l)) if l.iter().any(|r| r.mine));

        let write = (can_write && !mine).then(|| {
            let id = app.id.clone();
            widgets::button(
                "review-write",
                &emporio_core::fl!("reviews-write"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_review_dialog(&id, cx)))
            .into_any_element()
        });

        let mut section = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(widgets::section_header(
                &emporio_core::fl!("reviews-title"),
                write,
                t,
            ));
        match (histogram, list) {
            (Some(h), list) => {
                section = section.child(self.histogram_card(&h, t));
                if let Some(Load::Ready(list)) = list {
                    section = section.child(self.review_list(app, &list, t, cx));
                } else if let Some(Load::Loading) = list {
                    section = section.child(
                        widgets::skeleton("reviews-skeleton", px(640.), 120., 10., t).max_w_full(),
                    );
                }
            }
            (None, _) => {
                section = section.child(
                    div()
                        .px_4()
                        .py_3()
                        .rounded(px(metric::RADIUS_MD))
                        .bg(t.surface)
                        .text_size(text::BASE)
                        .text_color(t.muted)
                        .child(emporio_core::fl!("reviews-none")),
                );
            }
        }
        if let Some(n) = notice {
            section = section.child(
                div()
                    .text_size(text::SM)
                    .text_color(t.danger)
                    .child(emporio_core::fl!("reviews-failed", detail = n)),
            );
        }
        Some(
            section
                .child(
                    div()
                        .text_size(text::XS)
                        .text_color(t.meta)
                        .child(emporio_core::fl!("reviews-source")),
                )
                .into_any_element(),
        )
    }

    /// The average with its stars, and a bar for each number of stars.
    fn histogram_card(&self, h: &Histogram, t: &Theme) -> gpui::Div {
        let total = h.total().max(1) as f32;
        let avg = h.average().unwrap_or_default();
        let summary = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap_1()
            .child(
                div()
                    .text_size(text::XXXL)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .num()
                    .child(average_text(avg)),
            )
            .child(stars(avg.round() as u8, 16., t))
            .child(
                div()
                    .text_size(text::XS)
                    .text_color(t.muted)
                    .child(emporio_core::fl!(
                        "reviews-count",
                        count = u64::from(h.total())
                    )),
            );
        let bars = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(160.))
            .max_w(px(360.))
            .gap(px(6.))
            .children((1..=5u8).rev().map(|n| {
                let count = h.count(n);
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_size(text::XS)
                    .text_color(t.muted)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_end()
                            .gap(px(2.))
                            .w(px(28.))
                            .num()
                            .child(n.to_string())
                            .child(widgets::icon("star-filled", 10., t.meta)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h(px(6.))
                            .rounded_full()
                            .bg(t.surface_3)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(count as f32 / total))
                                    .rounded_full()
                                    .bg(t.accent),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(40.))
                            .text_right()
                            .num()
                            .child(count.to_string()),
                    )
            }));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(32.))
            .gap_y_4()
            .p_4()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .child(summary)
            .child(bars)
    }

    fn review_list(
        &mut self,
        app: &Arc<App>,
        list: &Arc<Vec<Review>>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        if list.is_empty() {
            return div();
        }
        let sort = self.reviews_ui.sort;
        let mut order: Vec<&Review> = list.iter().collect();
        if sort == Sort::Newest {
            order.sort_by_key(|r| std::cmp::Reverse(r.date));
        }
        let hidden = order.len().saturating_sub(SHOWN);
        let all = self.reviews_ui.all;
        let pending = self.store.read(cx).reviews.pending.clone();

        let sorter = widgets::segmented(
            "reviews-sort",
            &[
                &emporio_core::fl!("reviews-sort-helpful"),
                &emporio_core::fl!("reviews-sort-newest"),
            ],
            usize::from(sort == Sort::Newest),
            t,
            {
                let this = cx.entity();
                move |ix, _, cx| {
                    this.update(cx, |this, cx| {
                        this.reviews_ui.sort = if ix == 1 { Sort::Newest } else { Sort::Helpful };
                        cx.notify();
                    })
                }
            },
        );
        let mut column = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().flex().child(sorter));
        for (ix, review) in order
            .into_iter()
            .take(if all { usize::MAX } else { SHOWN })
            .enumerate()
        {
            column = column.child(self.review_card(
                ix,
                app,
                review,
                pending.contains(&review.id),
                t,
                cx,
            ));
        }
        if hidden > 0 {
            let label = if all {
                emporio_core::fl!("reviews-show-fewer")
            } else {
                emporio_core::fl!("reviews-show-all", count = (list.len() as u64))
            };
            column = column.child(div().flex().child(
                widgets::button("reviews-more", &label, Kind::Default, None, t).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.reviews_ui.all = !this.reviews_ui.all;
                        cx.notify();
                    }),
                ),
            ));
        }
        column
    }

    fn review_card(
        &mut self,
        ix: usize,
        app: &Arc<App>,
        review: &Review,
        busy: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut meta: Vec<String> = Vec::new();
        meta.extend(
            review
                .author
                .as_ref()
                .map(|a| emporio_core::fl!("reviews-by", author = a.as_str())),
        );
        meta.extend(review.date.map(widgets::date));
        meta.extend(
            review
                .version
                .as_ref()
                .map(|v| emporio_core::fl!("reviews-version", version = v.as_str())),
        );

        let busy_reason: Option<SharedString> =
            busy.then(|| emporio_core::fl!("reviews-working").into());
        let voted_reason: Option<SharedString> = review
            .voted
            .then(|| emporio_core::fl!("reviews-voted").into())
            .or(busy_reason.clone());
        let vote_button = |id: &'static str, label: String, vote: Vote, cx: &mut Context<Self>| {
            let (app_id, r) = (app.id.clone(), review.clone());
            widgets::button((id, ix), &label, Kind::Ghost, voted_reason.clone(), t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.update(cx, |s, cx| {
                        s.act_on_review(app_id.clone(), r.clone(), Some(vote), cx)
                    })
                }))
                .into_any_element()
        };

        let mut actions = div().flex().flex_wrap().items_center().gap_1().mt_1();
        if review.mine {
            let (app_id, r) = (app.id.clone(), review.clone());
            actions = actions
                .child(
                    div()
                        .px_2()
                        .text_size(text::SM)
                        .font_weight(weight::STRONG)
                        .text_color(t.accent_fg)
                        .child(emporio_core::fl!("reviews-yours")),
                )
                .child(
                    widgets::button(
                        ("review-remove", ix),
                        &emporio_core::fl!("reviews-remove"),
                        Kind::Danger,
                        busy_reason,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| {
                            s.act_on_review(app_id.clone(), r.clone(), None, cx)
                        })
                    })),
                );
        } else if review.actionable() {
            let helpful = if review.up > 0 {
                format!("{} ({})", emporio_core::fl!("reviews-helpful"), review.up)
            } else {
                emporio_core::fl!("reviews-helpful")
            };
            let unhelpful = if review.down > 0 {
                format!(
                    "{} ({})",
                    emporio_core::fl!("reviews-not-helpful"),
                    review.down
                )
            } else {
                emporio_core::fl!("reviews-not-helpful")
            };
            actions = actions
                .child(vote_button("review-up", helpful, Vote::Helpful, cx))
                .child(vote_button("review-down", unhelpful, Vote::NotHelpful, cx))
                .child(vote_button(
                    "review-report",
                    emporio_core::fl!("reviews-report"),
                    Vote::Report,
                    cx,
                ));
        }

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(stars(review.stars, 14., t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text::BASE)
                            .font_weight(weight::STRONG)
                            .text_color(t.fg)
                            .child(review.summary.clone()),
                    ),
            )
            .when_some(
                (!review.text.is_empty()).then(|| review.text.clone()),
                |d, body| {
                    d.child(
                        div()
                            .text_size(text::BASE)
                            .line_height(relative(1.6))
                            .text_color(t.fg_2)
                            .child(body),
                    )
                },
            )
            .child(
                div()
                    .text_size(text::XS)
                    .text_color(t.muted)
                    .num()
                    .child(meta.join(" · ")),
            )
            .child(actions)
    }

    /// Opens the dialog for a new review of `id`, empty but for the name.
    fn open_review_dialog(&mut self, id: &str, cx: &mut Context<Self>) {
        let name = self
            .store
            .read(cx)
            .reviews
            .odrs
            .default_name()
            .unwrap_or_default()
            .to_string();
        self.reviews_ui.stars = 0;
        for (field, content) in [
            (&self.reviews_ui.name, name.as_str()),
            (&self.reviews_ui.summary, ""),
            (&self.reviews_ui.text, ""),
        ] {
            field.update(cx, |i, cx| i.emplace(content, cx));
        }
        self.store.update(cx, |s, cx| {
            s.reviews.dialog = Some(id.to_string());
            s.reviews.sending = Submit::Idle;
            cx.notify();
        });
    }

    pub fn review_dialog_open(&self, id: &str, cx: &gpui::App) -> bool {
        self.store.read(cx).reviews.dialog.as_deref() == Some(id)
    }

    pub fn close_review_dialog(&mut self, cx: &mut Context<Self>) {
        self.store.update(cx, |s, cx| {
            // A review on its way is published whatever the dialog does.
            if s.reviews.sending != Submit::Busy {
                s.reviews.dialog = None;
                cx.notify();
            }
        });
    }

    /// The "Write a review" dialog of `app`, when it is open.
    pub fn review_dialog(
        &mut self,
        app: &Arc<App>,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (open, sending) = {
            let r = &self.store.read(cx).reviews;
            (
                r.dialog.as_deref() == Some(app.id.as_str()),
                r.sending.clone(),
            )
        };
        if !open {
            return None;
        }
        let ui = &self.reviews_ui;
        let draft = Draft {
            stars: ui.stars,
            name: ui.name.read(cx).as_str().to_string(),
            summary: ui.summary.read(cx).as_str().to_string(),
            text: ui.text.read(cx).as_str().to_string(),
        };
        let problem = NewReview {
            app_id: &app.id,
            version: "",
            stars: draft.stars,
            display_name: &draft.name,
            summary: &draft.summary,
            text: &draft.text,
        }
        .problem();

        let picker = div()
            .flex()
            .items_center()
            .gap_1()
            .children((1..=5u8).map(|n| {
                let on = n <= draft.stars;
                widgets::focusable(
                    div()
                        .id(("review-star", usize::from(n)))
                        .p_1()
                        .rounded(px(metric::RADIUS_XS))
                        .cursor_pointer()
                        .child(if on {
                            widgets::icon("star-filled", 24., t.accent_fg).into_any_element()
                        } else {
                            widgets::icon("star", 24., t.meta).into_any_element()
                        }),
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.reviews_ui.stars = n;
                    cx.notify();
                }))
            }));

        let label = |s: String| {
            div()
                .text_size(text::SM)
                .font_weight(weight::STRONG)
                .text_color(t.fg_2)
                .child(s)
        };
        let reason: Option<SharedString> = match (&sending, problem) {
            (Submit::Busy, _) => Some(emporio_core::fl!("reviews-sending").into()),
            (_, Some(p)) => Some(problem_text(p).into()),
            _ => None,
        };
        let (id, version, sent) = (app.id.clone(), version_of(app), draft.clone());
        let send = widgets::button(
            "review-send",
            &emporio_core::fl!("reviews-send"),
            Kind::Primary,
            reason,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.store.update(cx, |s, cx| {
                s.submit_review(id.clone(), version.clone(), sent.clone(), cx)
            })
        }));
        let cancel = widgets::button(
            "review-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| this.close_review_dialog(cx)));

        let dialog = div()
            .id("review-dialog")
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(520.))
            .p_5()
            .rounded(px(metric::RADIUS_LG))
            .bg(t.surface)
            .shadow(t.shadow_dialog.to_vec())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(text::LG)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(emporio_core::fl!(
                        "reviews-dialog-title",
                        name = app.name.as_str()
                    )),
            )
            .child(label(emporio_core::fl!("reviews-dialog-rating")))
            .child(picker)
            .child(label(emporio_core::fl!("reviews-dialog-name")))
            .child(input::framed(
                "review-name",
                &ui.name,
                emporio_core::fl!("reviews-dialog-name-placeholder"),
                window,
                t,
                cx,
            ))
            .child(label(emporio_core::fl!("reviews-dialog-summary")))
            .child(input::framed(
                "review-summary",
                &ui.summary,
                emporio_core::fl!("reviews-dialog-summary-placeholder"),
                window,
                t,
                cx,
            ))
            .child(label(emporio_core::fl!("reviews-dialog-text")))
            .child(input::framed(
                "review-text",
                &ui.text,
                emporio_core::fl!("reviews-dialog-text-placeholder"),
                window,
                t,
                cx,
            ))
            .child(
                div()
                    .text_size(text::SM)
                    .text_color(t.muted)
                    .child(emporio_core::fl!("reviews-dialog-note")),
            )
            .when_some(
                match &sending {
                    Submit::Failed(e) => Some(e.clone()),
                    _ => None,
                },
                |d, e| {
                    d.child(
                        div()
                            .text_size(text::SM)
                            .text_color(t.danger)
                            .child(emporio_core::fl!("reviews-failed", detail = e)),
                    )
                },
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .pt_2()
                    .child(cancel)
                    .child(send),
            );
        Some(
            deferred(
                anchored().position(point(px(0.), px(0.))).child(
                    widgets::dialog_scrim("review-scrim", window, t)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| this.close_review_dialog(cx)),
                        )
                        .child(dialog),
                ),
            )
            .priority(3)
            .into_any_element(),
        )
    }
}
