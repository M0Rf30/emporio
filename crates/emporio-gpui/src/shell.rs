//! Windows and the process lifetime: what the command line and D-Bus calls turn into.

use gpui::{
    App, AppContext, Bounds, Entity, Global, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowOptions, px, size,
};

use crate::{
    app::Emporio,
    daemon::{self, Command},
    store::Store,
};

/// The one store, shared by every window and the background services.
pub struct AppStore(pub Entity<Store>);

impl Global for AppStore {}

/// Whether the process was started with `--no-window`.
pub struct Background(pub bool);

impl Global for Background {}

/// The window, brought to the front; created when there is none.
pub fn show(cx: &mut App) -> Option<WindowHandle<Emporio>> {
    if let Some(handle) = cx
        .windows()
        .into_iter()
        .find_map(|w| w.downcast::<Emporio>())
    {
        handle.update(cx, |_, window, _| window.activate()).ok();
        return Some(handle);
    }
    let store = cx.global::<AppStore>().0.clone();
    let options = WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("emporio".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1100.0), px(720.0)),
            cx,
        ))),
        // Narrow enough to reach the Compact layout.
        window_min_size: Some(size(px(360.0), px(560.0))),
        app_id: Some(daemon::NAME.into()),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        cx.new(|cx| Emporio::new(store, window, cx))
    })
    .inspect_err(|e| log::error!("could not open the window: {e}"))
    .ok()
}

fn with_window(
    cx: &mut App,
    act: impl FnOnce(&mut Emporio, &mut Window, &mut gpui::Context<Emporio>),
) {
    if let Some(handle) = show(cx) {
        handle
            .update(cx, |this, window, cx| act(this, window, cx))
            .ok();
    }
    cx.activate(true);
}

pub fn dispatch(command: Command, cx: &mut App) {
    match command {
        Command::Activate => with_window(cx, |_, _, _| {}),
        Command::OpenRef(reference) => {
            with_window(cx, |this, _, cx| this.open_reference(&reference, cx))
        }
        Command::OpenApp(id) => with_window(cx, |this, _, cx| this.open_external(&id, cx)),
        Command::Search(query) => {
            with_window(cx, |this, window, cx| this.search_for(&query, window, cx))
        }
    }
}

/// Quits when the last window closed, unless the process is meant to stay: it was started
/// with `--no-window`, or the configuration says `run-in-background`.
pub fn window_closed(cx: &mut App) {
    if !cx.windows().is_empty() {
        return;
    }
    let background = cx.global::<Background>().0
        || cx
            .global::<AppStore>()
            .0
            .read(cx)
            .dist
            .config
            .run_in_background;
    if !background {
        cx.quit();
    }
}
