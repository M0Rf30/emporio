//! The app page's "Default app for" section: for each group of file types and links an
//! installed app can open (web links, email, images, ...), whether it is the default now,
//! which app is otherwise, and a button that makes it the default in the user's
//! `mimeapps.list`. Choosing another app (there or elsewhere) is how it is set back.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use emporio_core::{
    App, InstalledRef, Scope,
    mime::{self, Category, Row},
};
use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, px,
};

use crate::{
    app::Emporio,
    store::{Load, Store},
    theme::{Theme, metric, text, weight},
    widgets::{self, Kind},
};

/// A page shown again after this long reads the files again, so a default changed with
/// another tool shows up.
const REFRESH_AFTER: Duration = Duration::from_secs(10);

/// (installation, app id).
type AppKey = (Scope, String);

struct Slot {
    /// The installed commit: an update may change what the app opens.
    commit: String,
    read_at: Instant,
    loading: bool,
    state: Load<Arc<Vec<Row>>>,
}

#[derive(Default)]
pub struct Mime {
    slots: HashMap<AppKey, Slot>,
    /// Groups being written.
    saving: HashSet<(AppKey, Category)>,
}

fn key_of(installed: &InstalledRef) -> AppKey {
    (installed.scope, installed.id.clone())
}

impl Store {
    /// The groups `installed` can be the default for, read in the background when first
    /// asked, when the app was updated, and again after [`REFRESH_AFTER`]. Until the first
    /// read is done, and after a failed one, the section is not shown.
    fn mime_rows(
        &mut self,
        installed: &InstalledRef,
        cx: &mut Context<Self>,
    ) -> Load<Arc<Vec<Row>>> {
        let key = key_of(installed);
        let slot = self.mime.slots.get(&key);
        let stale = slot.is_none_or(|s| {
            s.commit != installed.commit || (!s.loading && s.read_at.elapsed() > REFRESH_AFTER)
        });
        if stale {
            self.read_mime(installed, None, cx);
        }
        self.mime
            .slots
            .get(&key)
            .map_or(Load::Loading, |s| s.state.clone())
    }

    /// Reads the rows of `installed` on the background executor, after writing `change`
    /// (the row to make the default) when there is one.
    fn read_mime(&mut self, installed: &InstalledRef, change: Option<Row>, cx: &mut Context<Self>) {
        let key = key_of(installed);
        let Some(exports) = self
            .installations
            .iter()
            .find(|i| i.scope == installed.scope)
            .map(mime::exports_dir)
        else {
            return;
        };
        let slot = self.mime.slots.entry(key.clone()).or_insert_with(|| Slot {
            commit: installed.commit.clone(),
            read_at: Instant::now(),
            loading: true,
            state: Load::Loading,
        });
        slot.loading = true;
        slot.commit = installed.commit.clone();
        let category = change.as_ref().map(|r| r.category);
        if let Some(category) = category {
            self.mime.saving.insert((key.clone(), category));
        }
        let id = installed.id.clone();
        cx.spawn(async move |this, cx| {
            let (written, read) = cx
                .background_executor()
                .spawn(async move {
                    let written = match &change {
                        Some(row) => mime::set_default(&row.desktop_id, &row.types),
                        None => Ok(()),
                    };
                    (written, mime::rows(&id, &exports))
                })
                .await;
            this.update(cx, |s, cx| {
                if let Some(category) = category {
                    s.mime.saving.remove(&(key.clone(), category));
                }
                if let Err(e) = written {
                    log::warn!("making the default app: {e}");
                    s.notice = Some(emporio_core::fl!("mime-error", detail = e.to_string()));
                }
                if let Err(e) = &read {
                    log::debug!("reading the default apps: {e}");
                }
                if let Some(slot) = s.mime.slots.get_mut(&key) {
                    slot.loading = false;
                    slot.read_at = Instant::now();
                    slot.state = match read {
                        Ok(rows) => Load::Ready(Arc::new(rows)),
                        Err(e) => Load::Failed(e.to_string()),
                    };
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes the app `installed` the default for the types of `row`.
    fn make_mime_default(&mut self, installed: &InstalledRef, row: Row, cx: &mut Context<Self>) {
        if self
            .mime
            .saving
            .contains(&(key_of(installed), row.category))
        {
            return;
        }
        self.read_mime(installed, Some(row), cx);
    }
}

fn title(category: Category) -> String {
    match category {
        Category::Browser => emporio_core::fl!("mime-browser"),
        Category::Email => emporio_core::fl!("mime-email"),
        Category::Pdf => emporio_core::fl!("mime-pdf"),
        Category::Documents => emporio_core::fl!("mime-documents"),
        Category::Images => emporio_core::fl!("mime-images"),
        Category::Video => emporio_core::fl!("mime-video"),
        Category::Audio => emporio_core::fl!("mime-audio"),
        Category::Text => emporio_core::fl!("mime-text"),
        Category::Archives => emporio_core::fl!("mime-archives"),
        Category::Other => emporio_core::fl!("mime-other"),
    }
}

fn icon(category: Category) -> &'static str {
    match category {
        Category::Browser => "globe",
        Category::Email => "external",
        Category::Pdf | Category::Documents => "book",
        Category::Images => "image",
        Category::Video | Category::Audio => "play",
        Category::Text => "code",
        Category::Archives => "package",
        Category::Other => "sliders",
    }
}

/// The line under the title: where the group stands now.
fn status(row: &Row) -> String {
    let count = row.types.len() as u64;
    let apps = row.others.join(", ");
    if row.is_default() {
        emporio_core::fl!("mime-status-default", count = count)
    } else if row.defaults > 0 && !row.others.is_empty() {
        emporio_core::fl!(
            "mime-status-partial-others",
            set = (row.defaults as u64),
            count = count,
            apps = apps
        )
    } else if row.defaults > 0 {
        emporio_core::fl!(
            "mime-status-partial",
            set = (row.defaults as u64),
            count = count
        )
    } else if !row.others.is_empty() {
        emporio_core::fl!("mime-status-others", apps = apps)
    } else {
        emporio_core::fl!("mime-status-none")
    }
}

impl Emporio {
    /// `None` for an app that is not installed, one that opens nothing, and while the
    /// files are being read.
    pub fn mime_section(
        &mut self,
        app: &Arc<App>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let installed = {
            let store = self.store.read(cx);
            store.installed_app(&store.page_key(app))?.clone()
        };
        let Load::Ready(rows) = self.store.update(cx, |s, cx| s.mime_rows(&installed, cx)) else {
            return None;
        };
        if rows.is_empty() {
            return None;
        }
        let key = key_of(&installed);
        let saving = self.store.read(cx).mime.saving.clone();

        let mut list = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .overflow_hidden();
        for (ix, row) in rows.iter().enumerate() {
            let action: AnyElement = if row.is_default() {
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(text::SM)
                    .font_weight(weight::MEDIUM)
                    .text_color(t.success)
                    .child(widgets::icon("check", 14., t.success))
                    .child(emporio_core::fl!("mime-is-default"))
                    .into_any_element()
            } else if saving.contains(&(key.clone(), row.category)) {
                widgets::button(
                    ("mime-default", ix),
                    &emporio_core::fl!("mime-make-default"),
                    Kind::Default,
                    Some(SharedString::from(emporio_core::fl!("mime-saving"))),
                    t,
                )
                .into_any_element()
            } else {
                let (installed, row) = (installed.clone(), row.clone());
                widgets::button(
                    ("mime-default", ix),
                    &emporio_core::fl!("mime-make-default"),
                    Kind::Default,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (installed, row) = (installed.clone(), row.clone());
                    this.store
                        .update(cx, |s, cx| s.make_mime_default(&installed, row, cx));
                }))
                .into_any_element()
            };
            let mut line = div()
                .flex()
                .items_center()
                .gap_3()
                .px_4()
                .h(px(metric::H_ROW_APP))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .size(px(metric::ICON_XS))
                        .rounded(px(metric::ICON_XS * metric::RADIUS_ICON))
                        .bg(t.art)
                        .child(widgets::icon(icon(row.category), 16., t.art_fg)),
                )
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
                                .child(title(row.category)),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(text::SM)
                                .text_color(t.muted)
                                .child(status(row)),
                        ),
                )
                .child(div().flex_none().child(action));
            if ix > 0 {
                line = line.border_t_1().border_color(t.border_soft);
            }
            list = list.child(line);
        }
        Some(
            self.block(&emporio_core::fl!("mime-title"), list, t)
                .into_any_element(),
        )
    }
}
