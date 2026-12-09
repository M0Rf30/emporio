//! The search field: gpui-ce's editable text element (selection, clipboard, IME, undo) with
//! the styling and key bindings the sidebar needs.

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, IntoElement, Styled, Window, px,
    rgb_to_hsla,
};
use gpui_ce_elements::editable_text::{
    StringStorage,
    actions::{DEFAULT_INPUT_CONTEXT, default_bindings},
    text_input,
};

pub use gpui_ce_elements::editable_text::{EditableTextState as InputState, TextChanged};

use crate::theme::{Theme, text};

/// Registers the editing key bindings; call once at startup.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(default_bindings().as_keybindings(Some(DEFAULT_INPUT_CONTEXT)));
}

pub fn new_state<T: 'static>(cx: &mut Context<T>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(StringStorage::default(), cx))
}

/// The single-line field `id` bound to `state`.
pub fn field(
    id: &'static str,
    state: &Entity<InputState>,
    placeholder: &'static str,
    theme: &Theme,
) -> impl IntoElement {
    text_input(id)
        .state(state.downgrade())
        .placeholder(placeholder)
        .placeholder_color(rgb_to_hsla(theme.meta))
        .caret_color(rgb_to_hsla(theme.fg))
        .caret_blink_interval_500ms()
        .selection_color(rgb_to_hsla(theme.accent_tint_2))
        .w_full()
        .min_h_auto()
        .max_h_auto()
        .whitespace_nowrap()
        .text_size(px(text::BASE))
        .text_color(theme.fg)
}

pub fn focus_handle(state: &Entity<InputState>, cx: &App) -> FocusHandle {
    state.read(cx).focus_handle(cx)
}

pub fn is_focused(state: &Entity<InputState>, window: &Window, cx: &App) -> bool {
    focus_handle(state, cx).is_focused(window)
}

pub fn focus(state: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    window.focus(&focus_handle(state, cx), cx);
}
