//! The Firmware pages: the computer's devices as fwupd manages them. The list of devices
//! (with the security of the host and the update history as tabs), one page per device with
//! its releases and actions, and the dialogs they share with the rest of the window (a
//! confirmation before installing, what fwupd asks during an update, installing a `.cab`).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use emporio_core::{
    appstream::description_blocks,
    fwupd::{
        self, Device, HistoryEntry, HsiLevel, HsiResult, Release, SecurityAttr, UpdateState,
        Urgency, device_problems_text,
    },
    transaction::Op,
};
use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, StatefulInteractiveElement, Styled, StyledImage, Window, anchored,
    deferred, div, img, point, px,
};

use crate::{
    app::{Emporio, Page},
    page::{blocks, cell, menu_item, strip_value},
    perms::{setting_row, settings_group},
    store::{
        Detail, DeviceDetail, FileCheck, FirmwareRequest, FirmwareState, InstallKind, TreeRow,
        device_tree, install_kind, is_plain_install,
    },
    system::{date, mono_value, strip_row, when},
    theme::{FiguresExt, Theme, WidthClass, metric, text, weight},
    widgets::{self, Kind, TagSize, TagState, Tone},
};

/// Releases listed on a device page before "Show all".
const RELEASES_SHOWN: usize = 5;

/// What the user is told about an install besides its flags: that it goes back or repeats,
/// and the message of the release or device.
fn install_message_notes(device: &Device, release: &Release, t: &Theme) -> Vec<AnyElement> {
    let mut body = Vec::new();
    let kind = install_kind(device, release);
    match kind {
        InstallKind::Downgrade => body.push(dialog_text(
            emporio_core::fl!(
                "fw-confirm-downgrade-body",
                version = device.version.as_str()
            ),
            t,
        )),
        InstallKind::Reinstall => body.push(dialog_text(
            emporio_core::fl!("fw-confirm-reinstall-body"),
            t,
        )),
        InstallKind::Update => {}
    }
    let message = if release.update_message.is_empty() {
        device.update_message.clone()
    } else {
        release.update_message.clone()
    };
    if !message.is_empty() {
        body.push(dialog_text(message, t));
    }
    body
}

/// The warnings an install carries: community source, disk encryption, power, restart.
fn install_flag_notes(device: &Device, release: &Release, t: &Theme) -> Vec<AnyElement> {
    let mut body = Vec::new();
    if release.flags.is_community() {
        body.push(dialog_note(
            "info",
            emporio_core::fl!("fw-confirm-community"),
            Tone::Warn,
            t,
        ));
    }
    if device.flags.affects_fde() {
        body.push(dialog_note(
            "key",
            emporio_core::fl!("fw-confirm-fde"),
            Tone::Warn,
            t,
        ));
    }
    if device.flags.requires_ac() {
        body.push(dialog_note(
            "info",
            emporio_core::fl!("fw-confirm-ac"),
            Tone::Neutral,
            t,
        ));
    }
    if device.flags.needs_reboot() {
        body.push(dialog_note(
            "refresh",
            emporio_core::fl!("fw-confirm-reboot"),
            Tone::Info,
            t,
        ));
    } else if device.flags.needs_shutdown() {
        body.push(dialog_note(
            "refresh",
            emporio_core::fl!("fw-confirm-shutdown"),
            Tone::Info,
            t,
        ));
    }
    body
}

/// Whether `path` is a firmware archive.
pub fn is_firmware_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cab"))
}

/// The icon for a device: the first of fwupd's icon names we have a picture for.
pub fn device_icon(device: &Device) -> &'static str {
    device
        .icons
        .iter()
        .find_map(|name| icon_for(name))
        .unwrap_or("chip")
}

fn icon_for(name: &str) -> Option<&'static str> {
    let is = |prefix: &str| name.starts_with(prefix);
    Some(if is("input-keyboard") {
        "keyboard"
    } else if is("input-gaming") || is("input-mouse") || is("input-tablet") {
        "gamepad"
    } else if is("drive-removable") || is("usb") || is("thunderbolt") || is("dock") {
        "usb"
    } else if is("drive") || is("media") || is("nvme") {
        "drive"
    } else if is("camera") || is("video-") && !is("video-display") {
        "camera"
    } else if is("computer") || is("video-display") || is("display") || is("laptop") {
        "monitor"
    } else if is("network") || is("modem") || is("wifi") || is("bluetooth") {
        "globe"
    } else if is("security") || is("tpm") || is("auth") || is("fingerprint") {
        "lock"
    } else if is("preferences") || is("chip") || is("cpu") {
        "chip"
    } else {
        return None;
    })
}

/// How the HSI level reads: failed, passing, or well protected.
fn hsi_tone(level: u8) -> Tone {
    match level {
        0 => Tone::Danger,
        1 | 2 => Tone::Warn,
        _ => Tone::Success,
    }
}

fn hsi_text(level: u8) -> String {
    match level {
        0 => emporio_core::fl!("fw-hsi-0"),
        1 => emporio_core::fl!("fw-hsi-1"),
        2 => emporio_core::fl!("fw-hsi-2"),
        3 => emporio_core::fl!("fw-hsi-3"),
        _ => emporio_core::fl!("fw-hsi-4"),
    }
}

/// What the check found, in words; `None` when it found nothing to name.
fn result_label(result: HsiResult) -> Option<String> {
    Some(match result {
        HsiResult::Unknown => return None,
        HsiResult::Enabled => emporio_core::fl!("fw-result-enabled"),
        HsiResult::NotEnabled => emporio_core::fl!("fw-result-not-enabled"),
        HsiResult::Valid => emporio_core::fl!("fw-result-valid"),
        HsiResult::NotValid => emporio_core::fl!("fw-result-not-valid"),
        HsiResult::Locked => emporio_core::fl!("fw-result-locked"),
        HsiResult::NotLocked => emporio_core::fl!("fw-result-not-locked"),
        HsiResult::Encrypted => emporio_core::fl!("fw-result-encrypted"),
        HsiResult::NotEncrypted => emporio_core::fl!("fw-result-not-encrypted"),
        HsiResult::Tainted => emporio_core::fl!("fw-result-tainted"),
        HsiResult::NotTainted => emporio_core::fl!("fw-result-not-tainted"),
        HsiResult::Found => emporio_core::fl!("fw-result-found"),
        HsiResult::NotFound => emporio_core::fl!("fw-result-not-found"),
        HsiResult::Supported => emporio_core::fl!("fw-result-supported"),
        HsiResult::NotSupported => emporio_core::fl!("fw-result-not-supported"),
    })
}

fn urgency_label(urgency: Urgency) -> Option<(String, Tone)> {
    match urgency {
        Urgency::Unknown | Urgency::Low => None,
        Urgency::Medium => Some((emporio_core::fl!("fw-urgency-medium"), Tone::Neutral)),
        Urgency::High => Some((emporio_core::fl!("fw-urgency-high"), Tone::Warn)),
        Urgency::Critical => Some((emporio_core::fl!("fw-urgency-critical"), Tone::Danger)),
    }
}

/// The word for what installing does.
fn kind_label(kind: InstallKind) -> String {
    match kind {
        InstallKind::Update => emporio_core::fl!("fw-kind-update"),
        InstallKind::Downgrade => emporio_core::fl!("fw-kind-downgrade"),
        InstallKind::Reinstall => emporio_core::fl!("fw-kind-reinstall"),
    }
}

/// Which attributes a security group lists.
type Pick = fn(&SecurityAttr) -> bool;

/// The tabs of the Firmware page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Devices,
    Security,
    History,
}

/// Installing a release waits for the user's confirmation.
#[derive(Clone)]
pub struct InstallConfirm {
    pub device: Device,
    pub release: Release,
}

/// Page-local state: the tab, what is open, the dialogs that ask.
#[derive(Default)]
pub struct FirmwareUi {
    tab: Tab,
    /// The ⋯ menu of the device page.
    menu: bool,
    /// Devices whose identifiers are listed.
    guids: HashSet<String>,
    /// Every release of the device page, not only the newest few.
    all_releases: bool,
    /// Security attributes that are expanded, by appstream id.
    attrs: HashSet<String>,
    pub confirm: Option<InstallConfirm>,
    /// A remote with an agreement waits to be enabled.
    pub agreement: Option<fwupd::Remote>,
}

impl FirmwareUi {
    /// Closes the ⋯ menu; says whether it was open.
    pub fn close_menu(&mut self) -> bool {
        std::mem::take(&mut self.menu)
    }
}

/// The firmware dialog [`Emporio::firmware_dialogs`] shows, most urgent first.
#[derive(Clone, Copy)]
enum FwDialog {
    Request,
    Confirm,
    ConfirmAll,
    Agreement,
    File,
}

impl Emporio {
    fn fw_dialog(&self, cx: &gpui::App) -> Option<FwDialog> {
        let fw = &self.store.read(cx).firmware;
        if fw.shown_request().is_some() {
            Some(FwDialog::Request)
        } else if self.firmware_ui.confirm.is_some() {
            Some(FwDialog::Confirm)
        } else if !fw.confirm_all.is_empty() {
            Some(FwDialog::ConfirmAll)
        } else if self.firmware_ui.agreement.is_some() {
            Some(FwDialog::Agreement)
        } else if fw.file.is_some() {
            Some(FwDialog::File)
        } else {
            None
        }
    }

    pub fn firmware_dialog_open(&self, cx: &gpui::App) -> bool {
        self.fw_dialog(cx).is_some()
    }

    /// Closes the shown firmware dialog, as a click beside it does.
    pub fn close_firmware_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.fw_dialog(cx) {
            Self::fw_closer(dialog)(self, cx);
        }
    }

    fn fw_closer(dialog: FwDialog) -> fn(&mut Self, &mut Context<Self>) {
        match dialog {
            FwDialog::Request => |this, cx| {
                this.store.update(cx, |s, cx| {
                    s.firmware.dismiss_request();
                    cx.notify();
                })
            },
            FwDialog::Confirm => |this, cx| {
                this.firmware_ui.confirm = None;
                cx.notify();
            },
            FwDialog::ConfirmAll => |this, cx| {
                this.store.update(cx, |s, cx| {
                    s.firmware.confirm_all.clear();
                    cx.notify();
                })
            },
            FwDialog::Agreement => |this, cx| {
                this.firmware_ui.agreement = None;
                cx.notify();
            },
            FwDialog::File => |this, cx| {
                this.store.update(cx, |s, cx| {
                    s.firmware.file = None;
                    cx.notify();
                })
            },
        }
    }
}

/// What the device says about itself, as `(icon, label, tone)`.
fn device_tags(device: &Device) -> Vec<(Option<&'static str>, String, Tone)> {
    let f = device.flags;
    let mut tags = Vec::new();
    if f.needs_reboot() {
        tags.push((
            Some("refresh"),
            emporio_core::fl!("fw-tag-reboot"),
            Tone::Info,
        ));
    }
    if f.needs_shutdown() {
        tags.push((
            Some("refresh"),
            emporio_core::fl!("fw-tag-shutdown"),
            Tone::Info,
        ));
    }
    if f.requires_ac() {
        tags.push((Some("info"), emporio_core::fl!("fw-tag-ac"), Tone::Neutral));
    }
    if f.locked() {
        tags.push((
            Some("lock"),
            emporio_core::fl!("fw-tag-locked"),
            Tone::Neutral,
        ));
    }
    if f.affects_fde() {
        tags.push((Some("key"), emporio_core::fl!("fw-tag-fde"), Tone::Warn));
    }
    if f.emulated() {
        tags.push((
            Some("code"),
            emporio_core::fl!("fw-tag-emulated"),
            Tone::Neutral,
        ));
    }
    if f.end_of_life() {
        tags.push((
            Some("warning"),
            emporio_core::fl!("fw-tag-eol"),
            Tone::Danger,
        ));
    }
    if problem_text(device).is_some() {
        tags.push((
            Some("warning"),
            emporio_core::fl!("fw-tag-problem"),
            Tone::Warn,
        ));
    }
    if matches!(
        device.update_state,
        UpdateState::Failed | UpdateState::FailedTransient
    ) {
        tags.push((
            Some("shield-alert"),
            emporio_core::fl!("fw-tag-failed"),
            Tone::Danger,
        ));
    }
    tags
}

fn tag_badges(device: &Device, t: &Theme) -> Vec<AnyElement> {
    device_tags(device)
        .into_iter()
        .map(|(icon, label, tone)| widgets::status_badge(icon, &label, tone, t).into_any_element())
        .collect()
}

/// A tile with a device's icon.
pub(crate) fn device_tile(icon: &'static str, size: f32, t: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(size * metric::RADIUS_ICON))
        .bg(t.surface_3)
        .child(widgets::icon(icon, size * 0.5, t.fg_2))
        .into_any_element()
}

/// `old → new` in the version face, or just `v`.
fn version_pair(old: &str, new: Option<&str>, t: &Theme) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(text::XS)
        .mono()
        .child(
            div()
                .truncate()
                .text_color(if new.is_some() { t.muted } else { t.fg_2 })
                .child(if old.is_empty() {
                    "—".to_string()
                } else {
                    old.to_string()
                }),
        );
    if let Some(new) = new {
        row = row
            .child(widgets::icon("chevron-right", 11., t.meta))
            .child(div().truncate().text_color(t.fg).child(new.to_string()));
    }
    row.into_any_element()
}

/// The device's reason it cannot be updated now, in words; `None` for a device that never can.
fn problem_text(device: &Device) -> Option<String> {
    if !device.flags.updatable() && !device.flags.updatable_hidden() {
        return None;
    }
    device_problems_text(device.problems).into_iter().next()
}

/// The tint and word of how an update ended.
fn update_outcome(state: UpdateState) -> Option<(&'static str, String, Tone)> {
    Some(match state {
        UpdateState::Unknown => return None,
        UpdateState::Pending => ("clock", emporio_core::fl!("fw-state-pending"), Tone::Info),
        UpdateState::Success => (
            "check",
            emporio_core::fl!("fw-state-success"),
            Tone::Success,
        ),
        UpdateState::Failed | UpdateState::FailedTransient => (
            "shield-alert",
            emporio_core::fl!("fw-state-failed"),
            Tone::Danger,
        ),
        UpdateState::NeedsReboot => (
            "refresh",
            emporio_core::fl!("fw-state-needs-reboot"),
            Tone::Info,
        ),
    })
}

/// One label/value line of a details card.
fn detail_row(label: String, value: impl IntoElement, first: bool, t: &Theme) -> gpui::Div {
    let mut row = div()
        .flex()
        .items_start()
        .gap_4()
        .min_h(px(36.))
        .py(px(8.))
        .px_3()
        .text_size(text::SM)
        .child(
            div()
                .flex_none()
                .w(px(132.))
                .text_color(t.muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().text_color(t.fg).child(value));
    if !first {
        row = row.border_t_1().border_color(t.border_soft);
    }
    row
}

/// A dialog: title, body, and the buttons on the right.
fn dialog_box(
    id: &'static str,
    title: String,
    body: Vec<AnyElement>,
    actions: Vec<AnyElement>,
    t: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .gap_3()
        .w_full()
        .max_w(px(520.))
        .max_h(px(640.))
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
                .child(title),
        )
        .children(body)
        .child(div().flex().justify_end().gap_2().pt_2().children(actions))
}

fn dialog_text(text_: String, t: &Theme) -> AnyElement {
    div()
        .text_size(text::BASE)
        .line_height(gpui::relative(1.5))
        .text_color(t.fg_2)
        .child(text_)
        .into_any_element()
}

/// A line with an icon: a warning before installing.
fn dialog_note(icon: &'static str, text_: String, tone: Tone, t: &Theme) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap_2()
        .text_size(text::SM)
        .text_color(t.fg_2)
        .child(
            div()
                .pt(px(2.))
                .child(widgets::icon(icon, 14., tone.color(t))),
        )
        .child(div().flex_1().min_w_0().child(text_))
        .into_any_element()
}

impl Emporio {
    // ───────────────────────────── the Firmware page ─────────────────────────────

    pub fn render_firmware(
        &mut self,
        window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let (state, error) = {
            let s = &self.store.read(cx).firmware;
            (s.state.clone(), s.error.clone())
        };
        let banner = self.firmware_banner(class, t, cx);
        let content = match &state {
            Some(st) => self.firmware_body(st, class, t, cx),
            None if error.is_none() => self.firmware_skeleton(class, t),
            None => self
                .page_column(
                    class,
                    widgets::empty_state(
                        "chip",
                        &emporio_core::fl!("fw-empty-title"),
                        &emporio_core::fl!("fw-empty-hint"),
                        None,
                        t,
                    ),
                )
                .into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(banner)
            .child(
                div()
                    .id("firmware-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .into_any_element()
    }

    /// The most pressing thing to say about the firmware as a whole, one at a time.
    fn firmware_banner(
        &mut self,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pad = class.page_pad();
        let (error, refresh_error, battery, missing, checking) = {
            let s = self.store.read(cx);
            let busy = s
                .jobs
                .iter()
                .any(|j| j.active() && matches!(j.op, Op::FirmwareRefresh { .. }));
            (
                s.firmware.error.clone(),
                s.firmware.refresh_error.clone(),
                s.firmware
                    .state
                    .as_ref()
                    .is_some_and(|st| st.daemon.battery_low()),
                s.firmware_metadata_missing(),
                busy,
            )
        };
        let retry_read = |cx: &mut Context<Self>| {
            widgets::button(
                "fw-retry",
                &emporio_core::fl!("fw-retry"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.store.update(cx, |s, cx| s.reload_firmware(false, cx))
            }))
            .into_any_element()
        };
        let check = |label: String, cx: &mut Context<Self>| {
            widgets::button(
                "fw-banner-check",
                &label,
                Kind::Default,
                checking.then(|| emporio_core::fl!("fw-checking").into()),
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.store
                    .update(cx, |s, cx| s.refresh_firmware_metadata(cx))
            }))
            .into_any_element()
        };
        if let Some(e) = error {
            let action = retry_read(cx);
            return Some(
                widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("fw-error-title"),
                    &e,
                    vec![action],
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        if let Some(e) = refresh_error {
            let action = check(emporio_core::fl!("fw-retry"), cx);
            return Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("fw-refresh-failed"),
                    &e,
                    vec![action],
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        if battery {
            return Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("fw-battery-low"),
                    &emporio_core::fl!("fw-battery-low-body"),
                    Vec::new(),
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        if missing {
            let action = check(emporio_core::fl!("fw-check-now"), cx);
            return Some(
                widgets::banner(
                    Tone::Info,
                    &emporio_core::fl!("fw-no-metadata"),
                    &emporio_core::fl!("fw-no-metadata-body"),
                    vec![action],
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        None
    }

    fn firmware_skeleton(&self, class: WidthClass, t: &Theme) -> AnyElement {
        let header = div()
            .flex()
            .gap(px(24.))
            .child(widgets::skeleton(
                "sk-fw-mark",
                px(metric::ICON_LG),
                metric::ICON_LG,
                metric::ICON_LG * metric::RADIUS_ICON,
                t,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(widgets::skeleton("sk-fw-name", px(220.), 28., 4., t))
                    .child(widgets::skeleton("sk-fw-line", px(320.), 12., 4., t)),
            );
        let rows = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_3()
            .children((0..6).map(|ix| widgets::skeleton_row(ix, t.surface, t)));
        self.page_column(
            class,
            div()
                .flex()
                .flex_col()
                .gap(px(metric::PAGE_PAD))
                .child(header)
                .child(rows),
        )
        .into_any_element()
    }

    fn firmware_body(
        &mut self,
        st: &FirmwareState,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tabs = widgets::segmented(
            "fw-tab",
            &[
                &emporio_core::fl!("fw-tab-devices"),
                &emporio_core::fl!("fw-tab-security"),
                &emporio_core::fl!("fw-tab-history"),
            ],
            match self.firmware_ui.tab {
                Tab::Devices => 0,
                Tab::Security => 1,
                Tab::History => 2,
            },
            t,
            {
                let this = cx.entity();
                move |ix, _, cx| {
                    this.update(cx, |this, cx| {
                        this.firmware_ui.tab = match ix {
                            1 => Tab::Security,
                            2 => Tab::History,
                            _ => Tab::Devices,
                        };
                        cx.notify();
                    })
                }
            },
        );
        let tab = match self.firmware_ui.tab {
            Tab::Devices => self.devices_tab(st, class, t, cx),
            Tab::Security => self.security_tab(st, t, cx),
            Tab::History => self.history_tab(st, t),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(metric::PAGE_PAD))
            .child(self.firmware_header(st, class, t, cx))
            .child(div().flex().child(tabs))
            .child(tab);
        self.page_column(class, body).into_any_element()
    }

    /// The machine's name, fwupd's version, the HSI level and the page's actions.
    fn firmware_header(
        &mut self,
        st: &FirmwareState,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = class == WidthClass::Compact;
        let (updates, checking, checked) = {
            let s = self.store.read(cx);
            let busy = s
                .jobs
                .iter()
                .any(|j| j.active() && matches!(j.op, Op::FirmwareRefresh { .. }));
            let newest = st
                .remotes
                .iter()
                .filter(|r| r.enabled && r.is_download())
                .filter_map(|r| r.mtime)
                .max();
            (s.firmware_update_count(), busy, newest)
        };
        let name = [st.daemon.vendor.as_str(), st.daemon.product.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let name = if name.is_empty() {
            emporio_core::fl!("fw-this-computer")
        } else {
            name
        };
        let mut sub = vec![emporio_core::fl!(
            "fw-fwupd-version",
            version = st.daemon.version.as_str()
        )];
        sub.push(match checked {
            Some(at) => emporio_core::fl!("fw-checked", when = when(at as i64)),
            None => emporio_core::fl!("fw-never-checked"),
        });
        let check = widgets::button(
            "fw-check",
            &if checking {
                emporio_core::fl!("fw-checking")
            } else {
                emporio_core::fl!("fw-check-now")
            },
            Kind::Default,
            checking.then(|| emporio_core::fl!("fw-checking").into()),
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.store
                .update(cx, |s, cx| s.refresh_firmware_metadata(cx))
        }));
        let mut actions = div().flex().items_center().gap_2().flex_wrap();
        if updates > 0 {
            actions = actions.child(
                widgets::button(
                    "fw-update-all",
                    &emporio_core::fl!("lists-update-all"),
                    Kind::Primary,
                    None,
                    t,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.store.update(cx, |s, cx| s.install_all_firmware(cx))
                })),
            );
        }
        actions = actions.child(check);
        let hsi = st.security.summary();
        let mut meta = div().flex().items_center().gap_2().flex_wrap();
        if let Some(h) = &hsi {
            let badge = div()
                .id("fw-hsi")
                .cursor_pointer()
                .child(widgets::status_badge(
                    Some(if h.level == 0 {
                        "shield-alert"
                    } else {
                        "shield-check"
                    }),
                    &emporio_core::fl!("fw-hsi-badge", level = i64::from(h.level)),
                    hsi_tone(h.level),
                    t,
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.firmware_ui.tab = Tab::Security;
                    cx.notify();
                }));
            meta = meta.child(badge);
        }
        if hsi.as_ref().is_some_and(|h| h.runtime_issue) {
            meta = meta.child(widgets::status_badge(
                Some("warning"),
                &emporio_core::fl!("fw-hsi-issue"),
                Tone::Danger,
                t,
            ));
        }
        let text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .truncate()
                    .text_size(if compact { text::XL } else { text::XXL })
                    .line_height(gpui::relative(1.15))
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(name),
            )
            .child(
                div()
                    .truncate()
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .child(sub.join(" · ")),
            )
            .child(meta)
            .child(div().pt_2().child(actions));
        div()
            .flex()
            .items_start()
            .gap(px(if compact { 16. } else { 24. }))
            .child(device_tile(
                "chip",
                if compact { 56. } else { metric::ICON_LG },
                t,
            ))
            .child(text_col)
            .into_any_element()
    }

    /// The devices: the computer's own, then what is plugged in.
    fn devices_tab(
        &mut self,
        st: &FirmwareState,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offered = |d: &Device| {
            d.flags.updatable() && st.upgrades.get(&d.id).is_some_and(|l| !l.is_empty())
        };
        let mut col = div().flex().flex_col().gap(px(metric::PAGE_PAD));
        let mut any = false;
        for internal in [true, false] {
            let rows = device_tree(&st.devices, offered, internal);
            if rows.is_empty() {
                continue;
            }
            any = true;
            let title = if internal {
                emporio_core::fl!("fw-group-internal")
            } else {
                emporio_core::fl!("fw-group-external")
            };
            let last = rows.len() - 1;
            let mut card = div()
                .flex()
                .flex_col()
                .rounded(px(metric::RADIUS_MD))
                .bg(t.surface)
                .px_3();
            for (ix, row) in rows.iter().enumerate() {
                let el = self.device_row(*row, class, t, cx);
                card = card.child(if ix == last {
                    el
                } else {
                    el.border_b_1().border_color(t.border_soft)
                });
            }
            col = col.child(self.block(&title, card, t));
        }
        if !any {
            col = col.child(widgets::empty_state(
                "chip",
                &emporio_core::fl!("fw-no-devices"),
                &emporio_core::fl!("fw-no-devices-hint"),
                None,
                t,
            ));
        }
        col.into_any_element()
    }

    fn device_row(
        &mut self,
        row: TreeRow,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let d = row.device;
        let (tag, offer, failure) = {
            let s = self.store.read(cx);
            (
                s.firmware_tag(&d.id, false),
                s.firmware_offer(&d.id).map(|r| r.version.clone()),
                s.firmware_failure(&d.id).map(str::to_owned),
            )
        };
        let note = problem_text(d)
            .map(|problem| (problem, t.warn))
            .or(failure.map(|why| (why, t.danger)));
        let sub = match note {
            Some((note, color)) => div()
                .truncate()
                .text_size(text::SM)
                .text_color(color)
                .child(note),
            None => {
                let line = [d.vendor.as_str(), d.summary.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                div()
                    .truncate()
                    .text_size(text::SM)
                    .text_color(t.muted)
                    .child(line)
            }
        };
        let id = d.id.clone();
        let tag_el: AnyElement = match tag {
            Some(state) => {
                let device_id = d.id.clone();
                widgets::tag(
                    ("fw-tag", row_key(&d.id)),
                    state,
                    TagSize::Sm,
                    t.surface,
                    None,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.press_firmware_tag(&device_id, cx);
                }))
                .into_any_element()
            }
            None => div().into_any_element(),
        };
        let mut el = div()
            .id(("fw-dev", row_key(&d.id)))
            .flex()
            .items_center()
            .gap_3()
            .h(px(64.))
            .pl(px(row.depth as f32 * 28.))
            .cursor_pointer()
            .child(device_tile(
                device_icon(d),
                if row.depth > 0 { 32. } else { metric::ICON_SM },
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
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(text::BASE)
                                    .font_weight(weight::STRONG)
                                    .text_color(t.fg)
                                    .child(d.name.clone()),
                            )
                            .children((class != WidthClass::Compact).then(|| {
                                // One line in the room the name leaves: a badge that does not
                                // fit wraps out of sight, whole, and the name stays. The empty
                                // child lets the first badge wrap too; its gap is the space
                                // after the name.
                                div()
                                    .flex()
                                    .flex_1()
                                    .flex_wrap()
                                    .gap_2()
                                    .min_w_0()
                                    .h(px(18.))
                                    .overflow_hidden()
                                    .child(div().h(px(18.)))
                                    .children(tag_badges(d, t))
                            })),
                    )
                    .child(sub),
            );
        if class != WidthClass::Compact {
            el = el.child(div().flex_none().w(px(190.)).child(version_pair(
                &d.version,
                offer.as_deref(),
                t,
            )));
        }
        el.child(
            div()
                .flex()
                .flex_none()
                .justify_end()
                .min_w(px(96.))
                .child(tag_el),
        )
        .child(widgets::icon("chevron-right", 14., t.meta))
        .on_click(cx.listener(move |this, _, _, cx| this.open_firmware_device(&id, cx)))
    }

    /// Opens the page of a device.
    pub fn open_firmware_device(&mut self, id: &str, cx: &mut Context<Self>) {
        self.firmware_ui.menu = false;
        self.firmware_ui.guids.clear();
        self.firmware_ui.all_releases = false;
        self.push(Page::FirmwareDevice(id.to_string()), cx);
    }

    /// The tag of a device was pressed: a restart asks first, a running job opens Activity,
    /// an update is confirmed when it needs to be, else it runs.
    pub fn press_firmware_tag(&mut self, device_id: &str, cx: &mut Context<Self>) {
        let (tag, pick) = {
            let s = self.store.read(cx);
            let pick = s.firmware_offer(device_id).and_then(|r| {
                let d = s
                    .firmware
                    .state
                    .as_ref()?
                    .devices
                    .iter()
                    .find(|d| d.id == device_id)?;
                Some((d.clone(), r.clone()))
            });
            (s.firmware_tag(device_id, false), pick)
        };
        match tag {
            Some(TagState::Restart { .. }) => {
                self.system_ui.restart_confirm = true;
                cx.notify();
            }
            Some(TagState::Installing { .. } | TagState::Queued { .. } | TagState::Removing) => {
                self.navigate(Page::Queue, cx)
            }
            Some(TagState::Update { .. } | TagState::Failed) => {
                if let Some((device, release)) = pick {
                    self.request_firmware_install(device, release, cx);
                }
            }
            _ => {}
        }
    }

    /// Installs a release: straight away for a plain update, after the user confirms when it
    /// goes back, repeats, carries a message, or touches what encrypts the disk.
    pub fn request_firmware_install(
        &mut self,
        device: Device,
        release: Release,
        cx: &mut Context<Self>,
    ) {
        if is_plain_install(&device, &release) {
            self.store
                .update(cx, |s, cx| s.install_firmware(&device, &release, cx));
        } else {
            self.firmware_ui.confirm = Some(InstallConfirm { device, release });
            cx.notify();
        }
    }

    // ───────────────────────────── Security ─────────────────────────────

    fn security_tab(
        &mut self,
        st: &FirmwareState,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut col = div().flex().flex_col().gap(px(28.));
        let hsi = st.security.summary();
        if let Some(h) = &hsi {
            let mut lines = vec![hsi_text(h.level)];
            if h.runtime_updates {
                lines.push(emporio_core::fl!("fw-hsi-runtime-updates"));
            }
            if h.runtime_attestation {
                lines.push(emporio_core::fl!("fw-hsi-runtime-attestation"));
            }
            if h.runtime_issue {
                lines.push(emporio_core::fl!("fw-hsi-runtime-issue"));
            }
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .p_4()
                    .rounded(px(metric::RADIUS_MD))
                    .bg(t.surface)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(metric::ICON_SM))
                            .rounded(px(metric::ICON_SM * metric::RADIUS_ICON))
                            .bg(hsi_tone(h.level).tint(t))
                            .child(widgets::icon(
                                if h.level == 0 {
                                    "shield-alert"
                                } else {
                                    "shield-check"
                                },
                                22.,
                                hsi_tone(h.level).color(t),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(text::MD)
                                    .font_weight(weight::STRONG)
                                    .text_color(t.fg)
                                    .child(emporio_core::fl!(
                                        "fw-hsi-title",
                                        level = i64::from(h.level)
                                    )),
                            )
                            .child(
                                div()
                                    .text_size(text::BASE)
                                    .text_color(t.fg_2)
                                    .child(lines.join(" ")),
                            ),
                    ),
            );
        }
        if st.security.attrs.is_empty() {
            col = col.child(widgets::empty_state(
                "shield-check",
                &emporio_core::fl!("fw-security-empty"),
                &emporio_core::fl!("fw-security-empty-hint"),
                None,
                t,
            ));
        }
        let groups: [(&str, Pick); 5] = [
            ("fw-level-1", |a| a.level == HsiLevel::Critical),
            ("fw-level-2", |a| a.level == HsiLevel::Important),
            ("fw-level-3", |a| a.level == HsiLevel::Theoretical),
            ("fw-level-4", |a| a.level == HsiLevel::SystemProtection),
            ("fw-level-runtime", |a| {
                matches!(a.level, HsiLevel::None | HsiLevel::SystemAttestation)
            }),
        ];
        for (key, pick) in groups {
            let attrs: Vec<&SecurityAttr> = st.security.attrs.iter().filter(|a| pick(a)).collect();
            if attrs.is_empty() {
                continue;
            }
            let title = match key {
                "fw-level-1" => emporio_core::fl!("fw-level-1"),
                "fw-level-2" => emporio_core::fl!("fw-level-2"),
                "fw-level-3" => emporio_core::fl!("fw-level-3"),
                "fw-level-4" => emporio_core::fl!("fw-level-4"),
                _ => emporio_core::fl!("fw-level-runtime"),
            };
            let passed = attrs.iter().filter(|a| a.passed()).count();
            let note = emporio_core::fl!(
                "fw-level-passed",
                passed = i64::try_from(passed).unwrap_or(0),
                total = i64::try_from(attrs.len()).unwrap_or(0)
            );
            let rows = attrs.into_iter().map(|a| self.attr_row(a, t, cx)).collect();
            col = col.child(settings_group(&title, Some(&note), rows, t));
        }
        // What changed since the last boot.
        let events: Vec<AnyElement> = st
            .events
            .iter()
            .map(|e| {
                let (icon, label, tone) = if e.passed() {
                    ("check", emporio_core::fl!("fw-sec-pass"), Tone::Success)
                } else {
                    (
                        "shield-alert",
                        emporio_core::fl!("fw-sec-fail"),
                        Tone::Danger,
                    )
                };
                let hint = (e.created > 0).then(|| when(e.created as i64));
                setting_row(
                    e.title.clone(),
                    hint,
                    false,
                    false,
                    widgets::status_badge(Some(icon), &label, tone, t).into_any_element(),
                    t,
                )
                .into_any_element()
            })
            .collect();
        if !events.is_empty() {
            col = col.child(settings_group(
                &emporio_core::fl!("fw-events"),
                Some(&emporio_core::fl!("fw-events-hint")),
                events,
                t,
            ));
        }
        col.into_any_element()
    }

    /// One security attribute: title, summary and pass or fail; it opens to its description.
    fn attr_row(&mut self, a: &SecurityAttr, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let key = if a.appstream_id.is_empty() {
            a.name.clone()
        } else {
            a.appstream_id.clone()
        };
        let open = self.firmware_ui.attrs.contains(&key);
        let (icon, label, tone) = if a.flags.missing_data() {
            (None, emporio_core::fl!("fw-sec-unknown"), Tone::Neutral)
        } else if a.passed() {
            (
                Some("check"),
                emporio_core::fl!("fw-sec-pass"),
                Tone::Success,
            )
        } else {
            (
                Some("shield-alert"),
                emporio_core::fl!("fw-sec-fail"),
                Tone::Danger,
            )
        };
        let mut badges = div().flex().flex_none().items_center().gap_2();
        if let Some(result) = result_label(a.result) {
            badges = badges.child(widgets::status_badge(None, &result, Tone::Neutral, t));
        }
        badges = badges.child(widgets::status_badge(icon, &label, tone, t));
        let mut body = div().flex().flex_col().gap_2().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(40.))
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
                                .font_weight(weight::MEDIUM)
                                .text_color(t.fg)
                                .child(a.title.clone()),
                        )
                        .children((!a.summary.is_empty()).then(|| {
                            div()
                                .truncate()
                                .text_size(text::SM)
                                .text_color(t.muted)
                                .child(a.summary.clone())
                        })),
                )
                .child(badges)
                .child(widgets::icon(
                    if open { "chevron-up" } else { "chevron-down" },
                    14.,
                    t.meta,
                )),
        );
        if open {
            let mut more = div().flex().flex_col().gap_2().pb_3();
            if !a.description.is_empty() {
                more = more.child(
                    div()
                        .max_w(px(metric::MEASURE))
                        .text_size(text::SM)
                        .line_height(gpui::relative(1.5))
                        .text_color(t.fg_2)
                        .child(a.description.clone()),
                );
            }
            if !a.uri.is_empty() {
                let uri = a.uri.clone();
                more = more.child(
                    div().flex().child(
                        widgets::button(
                            ("fw-attr-link", row_key(&key)),
                            &emporio_core::fl!("fw-learn-more"),
                            Kind::Ghost,
                            None,
                            t,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            crate::markdown::open_external(&uri, cx);
                        })),
                    ),
                );
            }
            body = body.child(more);
        }
        let toggle = key.clone();
        div()
            .id(("fw-attr", row_key(&key)))
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(t.border_soft)
            .cursor_pointer()
            .child(body)
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.firmware_ui.attrs.remove(&toggle) {
                    this.firmware_ui.attrs.insert(toggle.clone());
                }
                cx.notify();
            }))
            .into_any_element()
    }

    // ───────────────────────────── History ─────────────────────────────

    fn history_tab(&mut self, st: &FirmwareState, t: &Theme) -> AnyElement {
        if st.history.is_empty() {
            return widgets::empty_state(
                "clock",
                &emporio_core::fl!("fw-history-empty"),
                &emporio_core::fl!("fw-history-empty-hint"),
                None,
                t,
            )
            .into_any_element();
        }
        let mut entries: Vec<&HistoryEntry> = st.history.iter().collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.device.modified));
        let rows = entries
            .into_iter()
            .enumerate()
            .map(|(ix, e)| history_row(ix, e, t).into_any_element())
            .collect();
        settings_group(&emporio_core::fl!("fw-history"), None, rows, t)
    }
}

/// A key for element ids from a string.
fn row_key(s: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish() as usize
}

fn history_row(ix: usize, e: &HistoryEntry, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let d = &e.device;
    let release = e.releases.first();
    let mut sub = Vec::new();
    if let Some(r) = release {
        sub.push(r.version.clone());
    }
    if d.modified > 0 {
        sub.push(when(d.modified as i64));
    }
    let outcome = update_outcome(d.update_state);
    let mut text_col = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(
            div()
                .truncate()
                .text_size(text::BASE)
                .font_weight(weight::MEDIUM)
                .text_color(t.fg)
                .child(d.name.clone()),
        )
        .child(
            div()
                .truncate()
                .text_size(text::SM)
                .text_color(t.muted)
                .child(sub.join(" · ")),
        );
    if !d.update_error.is_empty() {
        text_col = text_col.child(
            div()
                .text_size(text::SM)
                .text_color(t.danger)
                .child(d.update_error.clone()),
        );
    }
    div()
        .id(("fw-history", ix))
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(56.))
        .px_4()
        .py_2()
        .border_t_1()
        .border_color(t.border_soft)
        .child(device_tile(device_icon(d), 32., t))
        .child(text_col)
        .children(outcome.map(|(icon, label, tone)| {
            widgets::status_badge(Some(icon), &label, tone, t).into_any_element()
        }))
}

// ───────────────────────────── the device page ─────────────────────────────

impl Emporio {
    pub fn render_firmware_device(
        &mut self,
        id: &str,
        window: &mut Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let class = WidthClass::of(window);
        let (device, detail, metadata_missing, state_loaded) = {
            let s = self.store.read(cx);
            (
                s.firmware
                    .state
                    .as_ref()
                    .and_then(|st| st.devices.iter().find(|d| d.id == id))
                    .cloned(),
                match s.firmware.details.get(id) {
                    Some(Detail::Ready(d)) => Some(Ok(d.clone())),
                    Some(Detail::Failed(e)) => Some(Err(e.clone())),
                    Some(Detail::Loading) => None,
                    None => None,
                },
                s.firmware_metadata_missing(),
                s.firmware.state.is_some(),
            )
        };
        if !self.store.read(cx).firmware.details.contains_key(id) && state_loaded {
            let id = id.to_string();
            self.store
                .update(cx, |s, cx| s.load_firmware_detail(&id, cx));
        }
        let Some(device) = device else {
            let back = widgets::button(
                "fw-back",
                &emporio_core::fl!("fw-back"),
                Kind::Default,
                None,
                t,
            )
            .on_click(cx.listener(|this, _, _, cx| this.navigate(Page::Firmware, cx)))
            .into_any_element();
            return div()
                .id("firmware-device")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(self.page_column(
                    class,
                    if state_loaded {
                        widgets::empty_state(
                            "chip",
                            &emporio_core::fl!("fw-device-gone"),
                            &emporio_core::fl!("fw-device-gone-hint"),
                            Some(back),
                            t,
                        )
                    } else {
                        div().child(widgets::skeleton("sk-fw-dev", px(240.), 28., 4., t))
                    },
                ))
                .into_any_element();
        };
        let mut banner = self.device_banner(&device, class, t, cx);
        if banner.is_none()
            && let Some(Err(e)) = &detail
        {
            banner = Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("fw-releases-failed"),
                    e,
                    Vec::new(),
                    class.page_pad(),
                    t,
                )
                .into_any_element(),
            );
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(metric::PAGE_PAD))
            .child(self.device_header(&device, class, t, cx))
            .child(device_strip(&device, class, t))
            .child(self.device_details(&device, t, cx));
        if let Some(Ok(detail)) = &detail {
            if let Some(last) = self.last_result(&device, detail, t, cx) {
                body = body.child(last);
            }
            body = body.child(self.releases_section(&device, detail, metadata_missing, t, cx));
        } else if detail.is_none() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(metric::RADIUS_MD))
                    .bg(t.surface)
                    .px_3()
                    .children((0..3).map(|ix| widgets::skeleton_row(ix, t.surface, t))),
            );
        }
        div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(banner)
            .child(
                div()
                    .id("firmware-device")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.page_column(class, body)),
            )
            .into_any_element()
    }

    /// What needs doing before the device can be updated: a lock, a pending activation, a
    /// reason it cannot be updated now; else why the last update failed.
    fn device_banner(
        &mut self,
        device: &Device,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pad = class.page_pad();
        let busy = self.store.read(cx).firmware_job(&device.id).is_some();
        if device.flags.locked() {
            let d = device.clone();
            let unlock = widgets::button(
                "fw-unlock",
                &emporio_core::fl!("fw-unlock"),
                Kind::Default,
                busy.then(|| emporio_core::fl!("fw-busy").into()),
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |s, cx| s.unlock_firmware(&d, cx))
            }));
            return Some(
                widgets::banner(
                    Tone::Info,
                    &emporio_core::fl!("fw-locked"),
                    &emporio_core::fl!("fw-locked-body"),
                    vec![unlock.into_any_element()],
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        if device.flags.needs_activation() {
            let d = device.clone();
            let activate = widgets::button(
                "fw-activate",
                &emporio_core::fl!("fw-activate"),
                Kind::Default,
                busy.then(|| emporio_core::fl!("fw-busy").into()),
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.update(cx, |s, cx| s.activate_firmware(&d, cx))
            }));
            return Some(
                widgets::banner(
                    Tone::Info,
                    &emporio_core::fl!("fw-needs-activation"),
                    &emporio_core::fl!("fw-needs-activation-body"),
                    vec![activate.into_any_element()],
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        if let Some(problem) = problem_text(device) {
            return Some(
                widgets::banner(
                    Tone::Warn,
                    &emporio_core::fl!("fw-cannot-update"),
                    &problem,
                    Vec::new(),
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        if let Some(why) = self.store.read(cx).firmware_failure(&device.id) {
            return Some(
                widgets::banner(
                    Tone::Danger,
                    &emporio_core::fl!("fw-update-failed"),
                    why,
                    Vec::new(),
                    pad,
                    t,
                )
                .into_any_element(),
            );
        }
        None
    }

    fn device_header(
        &mut self,
        device: &Device,
        class: WidthClass,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let compact = class == WidthClass::Compact;
        let tag = self.store.read(cx).firmware_tag(&device.id, true);
        let id = device.id.clone();
        let tag_el: Option<AnyElement> = tag.map(|state| {
            widgets::tag("fw-dev-tag", state, TagSize::Lg, t.panel, None, t)
                .on_click(cx.listener(move |this, _, _, cx| this.press_firmware_tag(&id, cx)))
                .into_any_element()
        });
        let mut actions = div().flex().items_center().gap_2().children(tag_el);
        actions = actions.child(self.device_menu(device, t, cx));
        let sub = [device.vendor.as_str(), device.summary.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .truncate()
                    .text_size(if compact { text::XL } else { text::XXL })
                    .line_height(gpui::relative(1.15))
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(device.name.clone()),
            )
            .children((!sub.is_empty()).then(|| {
                div()
                    .truncate()
                    .text_size(text::BASE)
                    .text_color(t.fg_2)
                    .child(sub)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .children(tag_badges(device, t)),
            )
            .child(div().pt_2().child(actions));
        div()
            .flex()
            .items_start()
            .gap(px(if compact { 16. } else { 24. }))
            .child(device_tile(
                device_icon(device),
                if compact { 56. } else { metric::ICON_LG },
                t,
            ))
            .child(text_col)
            .into_any_element()
    }

    /// The ⋯ menu: verify, store checksums, forget the last result, copy the device id.
    fn device_menu(&mut self, device: &Device, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let button =
            widgets::icon_button("fw-more", "dots", &emporio_core::fl!("page-more"), None, t);
        let button = Self::menu_trigger(button, self.firmware_ui.menu, cx, |this, show, _| {
            this.firmware_ui.menu = show;
        });
        let mut wrap = div().relative().child(button);
        if !self.firmware_ui.menu {
            return wrap.into_any_element();
        }
        let busy = self.store.read(cx).firmware_job(&device.id).is_some();
        let has_result = matches!(
            self.store.read(cx).firmware.details.get(&device.id),
            Some(Detail::Ready(d)) if d.results.as_ref().is_some_and(|r| r.update_state != UpdateState::Unknown)
        );
        let mut menu = div()
            .flex()
            .flex_col()
            .min_w(px(256.))
            .p_1()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface_2)
            .shadow(t.shadow_pop.to_vec())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.firmware_ui.menu = false;
                cx.notify();
            }));
        if device.flags.can_verify() && !busy {
            let d = device.clone();
            menu = menu.child(
                menu_item(
                    "fw-menu-verify",
                    "verified",
                    &emporio_core::fl!("fw-menu-verify"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.firmware_ui.menu = false;
                    this.store
                        .update(cx, |s, cx| s.verify_firmware(&d, false, cx));
                })),
            );
            let d = device.clone();
            menu = menu.child(
                menu_item(
                    "fw-menu-store",
                    "check",
                    &emporio_core::fl!("fw-menu-store-checksums"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.firmware_ui.menu = false;
                    this.store
                        .update(cx, |s, cx| s.verify_firmware(&d, true, cx));
                })),
            );
        }
        if has_result && !busy {
            let d = device.clone();
            menu = menu.child(
                menu_item(
                    "fw-menu-clear",
                    "close",
                    &emporio_core::fl!("fw-menu-clear-results"),
                    t.fg,
                    t,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.firmware_ui.menu = false;
                    this.store
                        .update(cx, |s, cx| s.clear_firmware_results(&d, cx));
                })),
            );
        }
        let version = device.version.clone();
        menu = menu.child(
            menu_item(
                "fw-menu-copy-version",
                "copy",
                &emporio_core::fl!("os-menu-copy-version"),
                t.fg,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.firmware_ui.menu = false;
                cx.write_to_clipboard(ClipboardItem::new_string(version.clone()));
                cx.notify();
            })),
        );
        let device_id = device.id.clone();
        menu = menu.child(
            menu_item(
                "fw-menu-copy-id",
                "copy",
                &emporio_core::fl!("fw-menu-copy-id"),
                t.fg,
                t,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.firmware_ui.menu = false;
                cx.write_to_clipboard(ClipboardItem::new_string(device_id.clone()));
                cx.notify();
            })),
        );
        // Deferred, so the page below does not paint over it.
        wrap = wrap.child(
            div()
                .absolute()
                .left_0()
                .top(px(metric::H_CONTROL + 4.))
                .child(deferred(
                    anchored()
                        .anchor(Anchor::TopLeft)
                        .snap_to_window()
                        .child(menu),
                )),
        );
        wrap.into_any_element()
    }

    /// Serial, identifiers and what the daemon knows besides the strip.
    fn device_details(&mut self, device: &Device, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<(String, AnyElement)> = Vec::new();
        let mono = |s: &str| {
            div()
                .text_size(text::SM)
                .mono()
                .child(s.to_string())
                .into_any_element()
        };
        if !device.serial.is_empty() {
            rows.push((emporio_core::fl!("fw-detail-serial"), mono(&device.serial)));
        }
        if !device.protocols.is_empty() {
            rows.push((
                emporio_core::fl!("fw-detail-protocol"),
                mono(&device.protocols.join(", ")),
            ));
        }
        if !device.branch.is_empty() {
            rows.push((emporio_core::fl!("fw-detail-branch"), mono(&device.branch)));
        }
        if device.install_duration > 0 {
            rows.push((
                emporio_core::fl!("fw-detail-duration"),
                div()
                    .child(duration_text(device.install_duration))
                    .into_any_element(),
            ));
        }
        rows.push((emporio_core::fl!("fw-detail-id"), mono(&device.id)));
        if !device.guids.is_empty() {
            let open = self.firmware_ui.guids.contains(&device.id);
            let key = device.id.clone();
            let toggle = div()
                .id("fw-guids")
                .flex()
                .items_center()
                .gap_1()
                .cursor_pointer()
                .text_color(t.fg)
                .child(div().child(emporio_core::fl!(
                    "fw-detail-guids-count",
                    count = i64::try_from(device.guids.len()).unwrap_or(0)
                )))
                .child(widgets::icon(
                    if open { "chevron-up" } else { "chevron-down" },
                    14.,
                    t.meta,
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.firmware_ui.guids.remove(&key) {
                        this.firmware_ui.guids.insert(key.clone());
                    }
                    cx.notify();
                }));
            let mut value = div().flex().flex_col().gap_1().child(toggle);
            if open {
                value = value.children(device.guids.iter().map(|g| {
                    div()
                        .text_size(text::XS)
                        .mono()
                        .text_color(t.muted)
                        .child(g.clone())
                }));
            }
            rows.push((
                emporio_core::fl!("fw-detail-guids"),
                value.into_any_element(),
            ));
        }
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface);
        for (ix, (label, value)) in rows.into_iter().enumerate() {
            card = card.child(detail_row(label, value, ix == 0, t));
        }
        self.block(&emporio_core::fl!("fw-details"), card, t)
            .into_any_element()
    }

    /// How the last update of the device went, from `GetResults`.
    fn last_result(
        &mut self,
        device: &Device,
        detail: &DeviceDetail,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let result = detail.results.as_ref()?;
        let (icon, label, tone) = update_outcome(result.update_state)?;
        let busy = self.store.read(cx).firmware_job(&device.id).is_some();
        let mut sub = Vec::new();
        if result.modified > 0 {
            sub.push(when(result.modified as i64));
        }
        let mut text_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(widgets::status_badge(Some(icon), &label, tone, t)),
            );
        if !sub.is_empty() {
            text_col = text_col.child(
                div()
                    .text_size(text::SM)
                    .text_color(t.muted)
                    .child(sub.join(" · ")),
            );
        }
        if !result.update_error.is_empty() {
            text_col = text_col.child(
                div()
                    .text_size(text::SM)
                    .text_color(t.danger)
                    .child(result.update_error.clone()),
            );
        }
        let d = device.clone();
        let clear = widgets::button(
            "fw-clear-result",
            &emporio_core::fl!("fw-menu-clear-results"),
            Kind::Ghost,
            busy.then(|| emporio_core::fl!("fw-busy").into()),
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.store
                .update(cx, |s, cx| s.clear_firmware_results(&d, cx));
        }));
        let card = div()
            .flex()
            .items_center()
            .gap_3()
            .p_4()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .child(text_col)
            .child(clear);
        Some(
            self.block(&emporio_core::fl!("fw-last-update"), card, t)
                .into_any_element(),
        )
    }

    fn releases_section(
        &mut self,
        device: &Device,
        detail: &DeviceDetail,
        metadata_missing: bool,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if detail.releases.is_empty() {
            let (title, hint) = if metadata_missing {
                (
                    emporio_core::fl!("fw-no-metadata"),
                    emporio_core::fl!("fw-no-metadata-body"),
                )
            } else {
                (
                    emporio_core::fl!("fw-releases-empty"),
                    emporio_core::fl!("fw-releases-empty-hint"),
                )
            };
            return self
                .block(
                    &emporio_core::fl!("fw-releases"),
                    div()
                        .rounded(px(metric::RADIUS_MD))
                        .bg(t.surface)
                        .child(widgets::empty_state("chip", &title, &hint, None, t)),
                    t,
                )
                .into_any_element();
        }
        let shown = if self.firmware_ui.all_releases {
            detail.releases.len()
        } else {
            RELEASES_SHOWN.min(detail.releases.len())
        };
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(metric::RADIUS_MD))
            .bg(t.surface)
            .px_4();
        for (ix, release) in detail.releases.iter().take(shown).enumerate() {
            let notes = detail.notes.get(ix).map_or(&[][..], Vec::as_slice);
            let row = self.release_row(ix, device, release, notes, t, cx);
            card = card.child(if ix == 0 {
                row
            } else {
                row.border_t_1().border_color(t.border_soft)
            });
        }
        let mut section = div().flex().flex_col().gap_3().child(self.block(
            &emporio_core::fl!("fw-releases"),
            card,
            t,
        ));
        if detail.releases.len() > RELEASES_SHOWN {
            let all = self.firmware_ui.all_releases;
            section = section.child(
                div().flex().child(
                    widgets::button(
                        "fw-all-releases",
                        &if all {
                            emporio_core::fl!("fw-show-fewer")
                        } else {
                            emporio_core::fl!(
                                "fw-show-all",
                                count = i64::try_from(detail.releases.len()).unwrap_or(0)
                            )
                        },
                        Kind::Ghost,
                        None,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.firmware_ui.all_releases = !this.firmware_ui.all_releases;
                        cx.notify();
                    })),
                ),
            );
        }
        section.into_any_element()
    }

    fn release_row(
        &mut self,
        ix: usize,
        device: &Device,
        r: &Release,
        notes: &[emporio_core::Block],
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let kind = install_kind(device, r);
        let current = r.version == device.version;
        let mut tags = div().flex().flex_wrap().items_center().gap_1();
        let mut tag = |icon, label: String, tone| {
            tags = std::mem::replace(&mut tags, div())
                .child(widgets::status_badge(icon, &label, tone, t));
        };
        if current {
            tag(
                Some("check"),
                emporio_core::fl!("fw-release-installed"),
                Tone::Success,
            );
        } else if kind == InstallKind::Downgrade {
            tag(None, emporio_core::fl!("fw-release-older"), Tone::Neutral);
        } else {
            tag(None, emporio_core::fl!("fw-release-newer"), Tone::Info);
        }
        if let Some((label, tone)) = urgency_label(r.urgency) {
            tag(Some("warning"), label, tone);
        }
        if r.flags.blocked() {
            tag(
                Some("lock"),
                emporio_core::fl!("fw-release-blocked"),
                Tone::Danger,
            );
        } else if r.flags.is_community() {
            tag(
                Some("info"),
                emporio_core::fl!("fw-release-community"),
                Tone::Warn,
            );
        } else if r.flags.trusted() {
            tag(
                Some("verified"),
                emporio_core::fl!("fw-release-trusted"),
                Tone::Success,
            );
        } else {
            tag(
                Some("warning"),
                emporio_core::fl!("fw-release-untrusted"),
                Tone::Warn,
            );
        }
        if r.flags.is_alternate_branch() && !r.branch.is_empty() {
            tag(None, r.branch.clone(), Tone::Info);
        }

        let mut meta = Vec::new();
        if r.created > 0 {
            meta.push(date(r.created as i64));
        }
        if r.size > 0 {
            meta.push(widgets::bytes(r.size));
        }
        if !r.vendor.is_empty() {
            meta.push(r.vendor.clone());
        }
        if !r.remote_id.is_empty() {
            meta.push(r.remote_id.clone());
        }
        let busy = self.store.read(cx).firmware_job(&device.id).is_some();
        let reason: Option<String> = if let Some(p) = problem_text(device) {
            Some(p)
        } else if !device.flags.updatable() {
            Some(emporio_core::fl!("fw-not-updatable"))
        } else if r.flags.blocked() {
            Some(emporio_core::fl!("fw-release-blocked"))
        } else if busy {
            Some(emporio_core::fl!("fw-busy"))
        } else {
            None
        };
        let (d, rel) = (device.clone(), r.clone());
        let install = widgets::button(
            ("fw-install", ix),
            &emporio_core::fl!("fw-install-version"),
            if ix == 0 && kind == InstallKind::Update {
                Kind::Default
            } else {
                Kind::Ghost
            },
            reason.map(Into::into),
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.request_firmware_install(d.clone(), rel.clone(), cx)
        }));

        let mut head = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_none()
                    .text_size(text::MD)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .mono()
                    .child(r.version.clone()),
            )
            .child(tags)
            .child(div().flex_1());
        if !current {
            head = head.child(install);
        }
        let mut col = div().flex().flex_col().gap_2().py_3().child(head);
        if !meta.is_empty() {
            col = col.child(
                div()
                    .text_size(text::SM)
                    .text_color(t.muted)
                    .child(meta.join(" · ")),
            );
        }
        if !r.summary.is_empty() {
            col = col.child(
                div()
                    .text_size(text::BASE)
                    .text_color(t.fg)
                    .child(r.summary.clone()),
            );
        }
        if !notes.is_empty() {
            col = col.child(blocks(notes, t));
        }
        if !r.issues.is_empty() {
            col = col.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_size(text::SM)
                            .text_color(t.muted)
                            .child(emporio_core::fl!("fw-release-fixes")),
                    )
                    .children(r.issues.iter().enumerate().map(|(i, issue)| {
                        let issue = issue.clone();
                        let url = issue_url(&issue);
                        let chip = div()
                            .id(("fw-issue", ix * 1000 + i))
                            .flex()
                            .items_center()
                            .h(px(18.))
                            .px(px(6.))
                            .rounded(px(metric::RADIUS_XS))
                            .bg(t.surface_3)
                            .text_size(text::MICRO)
                            .text_color(t.fg_2)
                            .mono()
                            .child(issue);
                        match url {
                            Some(url) => chip
                                .cursor_pointer()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    crate::markdown::open_external(&url, cx)
                                }))
                                .into_any_element(),
                            None => chip.into_any_element(),
                        }
                    })),
            );
        }
        col
    }

    // ───────────────────────────── dialogs ─────────────────────────────

    /// A dialog over a scrim; clicking the scrim runs `close`.
    fn firmware_modal(
        &mut self,
        id: &'static str,
        dialog: gpui::Stateful<gpui::Div>,
        close: fn(&mut Self, &mut Context<Self>),
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                self.modal_scrim(id, window, t)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| close(this, cx)),
                    )
                    .child(dialog),
            ),
        )
        .priority(3)
        .into_any_element()
    }

    /// The firmware dialogs, the most urgent one: what fwupd asks right now, then the
    /// confirmations.
    pub fn firmware_dialogs(
        &mut self,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(dialog) = self.fw_dialog(cx) else {
            return Vec::new();
        };
        const SHOWN: &str = "fw_dialog checked it";
        let shown = match dialog {
            FwDialog::Request => {
                let request = self
                    .store
                    .read(cx)
                    .firmware
                    .shown_request()
                    .cloned()
                    .expect(SHOWN);
                self.request_dialog(&request, window, t, cx)
            }
            FwDialog::Confirm => {
                let confirm = self.firmware_ui.confirm.clone().expect(SHOWN);
                self.install_dialog(&confirm, window, t, cx)
            }
            FwDialog::ConfirmAll => {
                let all = self.store.read(cx).firmware.confirm_all.clone();
                self.install_all_dialog(&all, window, t, cx)
            }
            FwDialog::Agreement => {
                let remote = self.firmware_ui.agreement.clone().expect(SHOWN);
                self.agreement_dialog(&remote, window, t, cx)
            }
            FwDialog::File => {
                let file = self.store.read(cx).firmware.file.clone().expect(SHOWN);
                self.file_dialog(&file, window, t, cx)
            }
        };
        vec![shown]
    }

    /// The picture of a request or release: a file, or a URL fetched into the cache.
    fn firmware_image(&mut self, image: &str, cx: &mut Context<Self>) -> Option<PathBuf> {
        if image.starts_with('/') {
            Some(PathBuf::from(image))
        } else if image.starts_with("http://") || image.starts_with("https://") {
            self.store.update(cx, |s, cx| s.image(image, cx))
        } else {
            None
        }
    }

    fn dialog_picture(
        &mut self,
        image: &str,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if image.is_empty() {
            return None;
        }
        let path = self.firmware_image(image, cx);
        Some(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w_full()
                .h(px(180.))
                .rounded(px(metric::RADIUS_MD))
                .bg(t.art)
                .overflow_hidden()
                .children(path.map(|p| img(p).size_full().object_fit(ObjectFit::Contain)))
                .into_any_element(),
        )
    }

    /// What fwupd asks the user to do during an update.
    fn request_dialog(
        &mut self,
        request: &FirmwareRequest,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = Self::fw_closer(FwDialog::Request);
        let mut body = vec![dialog_text(request.message.clone(), t)];
        if let Some(pic) = request
            .image
            .as_deref()
            .and_then(|i| self.dialog_picture(i, t, cx))
        {
            body.push(pic);
        }
        let ok = widgets::button(
            "fw-request-ok",
            &emporio_core::fl!("fw-request-ok"),
            Kind::Primary,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)));
        let dialog = dialog_box(
            "fw-request",
            request.title.clone(),
            body,
            vec![ok.into_any_element()],
            t,
        );
        self.firmware_modal("fw-request-scrim", dialog, close, window, t, cx)
    }

    /// Before an install that goes back, repeats, or carries a message.
    fn install_dialog(
        &mut self,
        confirm: &InstallConfirm,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = Self::fw_closer(FwDialog::Confirm);
        let (device, release) = (&confirm.device, &confirm.release);
        let kind = install_kind(device, release);
        let title = match kind {
            InstallKind::Update => emporio_core::fl!(
                "fw-confirm-update",
                name = device.name.as_str(),
                version = release.version.as_str()
            ),
            InstallKind::Downgrade => {
                emporio_core::fl!("fw-confirm-downgrade", name = device.name.as_str())
            }
            InstallKind::Reinstall => emporio_core::fl!(
                "fw-confirm-reinstall",
                name = device.name.as_str(),
                version = release.version.as_str()
            ),
        };
        let mut body = install_message_notes(device, release, t);
        let image = if release.update_image.is_empty() {
            device.update_image.clone()
        } else {
            release.update_image.clone()
        };
        if let Some(pic) = self.dialog_picture(&image, t, cx) {
            body.push(pic);
        }
        body.extend(install_flag_notes(device, release, t));
        let cancel = widgets::button(
            "fw-confirm-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)));
        let (d, r) = (device.clone(), release.clone());
        let go = widgets::button("fw-confirm-go", &kind_label(kind), Kind::Primary, None, t)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.firmware_ui.confirm = None;
                this.store
                    .update(cx, |s, cx| s.install_firmware(&d, &r, cx));
                cx.notify();
            }));
        let dialog = dialog_box(
            "fw-confirm",
            title,
            body,
            vec![cancel.into_any_element(), go.into_any_element()],
            t,
        );
        self.firmware_modal("fw-confirm-scrim", dialog, close, window, t, cx)
    }

    /// Before "Update all" installs updates that a single install would ask about: one
    /// dialog with what each of them says.
    fn install_all_dialog(
        &mut self,
        all: &[(Device, Release)],
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = Self::fw_closer(FwDialog::ConfirmAll);
        let mut body = vec![dialog_text(emporio_core::fl!("fw-confirm-all-body"), t)];
        for (device, release) in all {
            let mut item = div().flex().flex_col().gap_2().child(
                div()
                    .text_size(text::BASE)
                    .font_weight(weight::STRONG)
                    .text_color(t.fg)
                    .child(emporio_core::fl!(
                        "fw-confirm-all-item",
                        name = device.name.as_str(),
                        version = release.version.as_str()
                    )),
            );
            for note in install_message_notes(device, release, t)
                .into_iter()
                .chain(install_flag_notes(device, release, t))
            {
                item = item.child(note);
            }
            body.push(item.into_any_element());
        }
        let cancel = widgets::button(
            "fw-confirm-all-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)));
        let go = widgets::button(
            "fw-confirm-all-go",
            &emporio_core::fl!("fw-confirm-all-go"),
            Kind::Primary,
            None,
            t,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.store
                .update(cx, |s, cx| s.confirm_install_all_firmware(cx));
        }));
        let dialog = dialog_box(
            "fw-confirm-all",
            emporio_core::fl!("fw-confirm-all-title", count = (all.len() as i64)),
            vec![
                div()
                    .id("fw-confirm-all-body")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .children(body)
                    .into_any_element(),
            ],
            vec![cancel.into_any_element(), go.into_any_element()],
            t,
        );
        self.firmware_modal("fw-confirm-all-scrim", dialog, close, window, t, cx)
    }

    /// Enabling a remote whose agreement the user has to accept.
    fn agreement_dialog(
        &mut self,
        remote: &fwupd::Remote,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = Self::fw_closer(FwDialog::Agreement);
        let parsed = description_blocks(&remote.agreement);
        let body: Vec<AnyElement> = vec![
            div()
                .id("fw-agreement-text")
                .max_h(px(360.))
                .overflow_y_scroll()
                .child(if parsed.is_empty() {
                    dialog_text(remote.agreement.clone(), t)
                } else {
                    blocks(&parsed, t).into_any_element()
                })
                .into_any_element(),
        ];
        let cancel = widgets::button(
            "fw-agreement-cancel",
            &emporio_core::fl!("page-cancel"),
            Kind::Default,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)));
        let r = remote.clone();
        let agree = widgets::button(
            "fw-agreement-agree",
            &emporio_core::fl!("fw-agreement-agree"),
            Kind::Primary,
            None,
            t,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.firmware_ui.agreement = None;
            this.store
                .update(cx, |s, cx| s.set_firmware_remote(&r, true, cx));
            cx.notify();
        }));
        let dialog = dialog_box(
            "fw-agreement",
            emporio_core::fl!("fw-agreement-title", name = remote.title.as_str()),
            body,
            vec![cancel.into_any_element(), agree.into_any_element()],
            t,
        );
        self.firmware_modal("fw-agreement-scrim", dialog, close, window, t, cx)
    }

    /// A `.cab`: the devices it is for, or why it cannot be used.
    fn file_dialog(
        &mut self,
        check: &FileCheck,
        window: &Window,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close = Self::fw_closer(FwDialog::File);
        let (title, body, actions): (String, Vec<AnyElement>, Vec<AnyElement>) = match check {
            FileCheck::Failed { file, error } => (
                emporio_core::fl!("fw-file-failed"),
                vec![
                    dialog_text(file_name(file), t),
                    dialog_note("shield-alert", error.clone(), Tone::Danger, t),
                ],
                vec![
                    widgets::button(
                        "fw-file-close",
                        &emporio_core::fl!("fw-file-close"),
                        Kind::Default,
                        None,
                        t,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| close(this, cx)))
                    .into_any_element(),
                ],
            ),
            FileCheck::Ready { file, entries } => {
                let mut body = vec![dialog_text(
                    emporio_core::fl!("fw-file-body", file = file_name(file)),
                    t,
                )];
                let list = div()
                    .flex()
                    .flex_col()
                    .rounded(px(metric::RADIUS_MD))
                    .bg(t.surface_2)
                    .px_3()
                    .children(entries.iter().enumerate().map(|(ix, (device, releases))| {
                        let release = releases.first();
                        let kind = release.map(|r| install_kind(device, r));
                        let row = div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .min_h(px(52.))
                            .child(device_tile(device_icon(device), 32., t))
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
                                            .child(device.name.clone()),
                                    )
                                    .child(div().child(version_pair(
                                        &device.version,
                                        release.map(|r| r.version.as_str()),
                                        t,
                                    ))),
                            )
                            .children(kind.map(|k| {
                                let label = kind_label(k);
                                widgets::status_badge(
                                    None,
                                    &label,
                                    if k == InstallKind::Update {
                                        Tone::Info
                                    } else {
                                        Tone::Warn
                                    },
                                    t,
                                )
                                .into_any_element()
                            }));
                        if ix == 0 {
                            row
                        } else {
                            row.border_t_1().border_color(t.border_soft)
                        }
                    }));
                body.push(list.into_any_element());
                if entries.iter().any(|(d, _)| d.flags.affects_fde()) {
                    body.push(dialog_note(
                        "key",
                        emporio_core::fl!("fw-confirm-fde"),
                        Tone::Warn,
                        t,
                    ));
                }
                let (path, devices) = (file.clone(), entries.clone());
                (
                    emporio_core::fl!("fw-file-title"),
                    body,
                    vec![
                        widgets::button(
                            "fw-file-cancel",
                            &emporio_core::fl!("page-cancel"),
                            Kind::Default,
                            None,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| close(this, cx)))
                        .into_any_element(),
                        widgets::button(
                            "fw-file-install",
                            &emporio_core::fl!("fw-file-install"),
                            Kind::Primary,
                            None,
                            t,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let (path, devices) = (path.clone(), devices.clone());
                            this.store
                                .update(cx, |s, cx| s.install_firmware_file(path, &devices, cx));
                        }))
                        .into_any_element(),
                    ],
                )
            }
        };
        let dialog = dialog_box("fw-file", title, body, actions, t);
        self.firmware_modal("fw-file-scrim", dialog, close, window, t, cx)
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The page that tells about an issue id: a CVE.
fn issue_url(issue: &str) -> Option<String> {
    issue
        .starts_with("CVE-")
        .then(|| format!("https://nvd.nist.gov/vuln/detail/{issue}"))
}

/// `about 3 minutes`, in the unit that reads best.
fn duration_text(seconds: u32) -> String {
    if seconds < 90 {
        emporio_core::fl!("fw-duration-seconds", count = i64::from(seconds))
    } else {
        emporio_core::fl!(
            "fw-duration-minutes",
            count = i64::from((seconds + 30) / 60)
        )
    }
}

/// The metadata strip of a device: versions, vendor and plugin.
fn device_strip(device: &Device, class: WidthClass, t: &Theme) -> AnyElement {
    let dash = || mono_value("—", t).text_color(t.meta);
    let value = |v: &str| {
        if v.is_empty() {
            dash()
        } else {
            mono_value(v.to_string(), t)
        }
    };
    let mut cells = Vec::new();
    cells.push(cell(
        &emporio_core::fl!("fw-strip-version"),
        value(&device.version).into_any_element(),
        (!device.branch.is_empty()).then(|| device.branch.clone()),
        t,
    ));
    cells.push(cell(
        &emporio_core::fl!("fw-strip-lowest"),
        value(&device.version_lowest).into_any_element(),
        None,
        t,
    ));
    cells.push(cell(
        &emporio_core::fl!("fw-strip-bootloader"),
        value(&device.version_bootloader).into_any_element(),
        None,
        t,
    ));
    cells.push(cell(
        &emporio_core::fl!("fw-strip-vendor"),
        if device.vendor.is_empty() {
            dash().into_any_element()
        } else {
            strip_value(device.vendor.clone(), t.fg).into_any_element()
        },
        (!device.vendor_ids.is_empty()).then(|| device.vendor_ids.join(", ")),
        t,
    ));
    cells.push(cell(
        &emporio_core::fl!("fw-strip-plugin"),
        value(&device.plugin).into_any_element(),
        None,
        t,
    ));
    strip_row(cells, class, t)
}

#[cfg(test)]
mod tests {
    use emporio_core::fwupd::{DeviceFlags, DeviceProblems};

    use super::*;

    #[test]
    fn a_problem_is_told_although_fwupd_hides_updatable() {
        let device = |flags| Device {
            flags,
            problems: DeviceProblems::REQUIRE_AC_POWER,
            ..Device::default()
        };
        let plug_in = emporio_core::fl!("core-firmware-problem-require-ac-power");
        assert_eq!(
            problem_text(&device(DeviceFlags::UPDATABLE_HIDDEN)),
            Some(plug_in)
        );
        assert_eq!(problem_text(&device(DeviceFlags::INTERNAL)), None);
    }
}
