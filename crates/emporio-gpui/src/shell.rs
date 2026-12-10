//! Windows and the process lifetime: what the command line and D-Bus calls turn into.

use gpui::{
    App, AppContext, Bounds, Entity, Global, TitlebarOptions, Window, WindowBounds, WindowOptions,
    px, size,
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

type Action = Box<dyn FnOnce(&mut Emporio, &mut Window, &mut gpui::Context<Emporio>)>;

/// Actions waiting for the window that is being opened.
#[derive(Default)]
struct Opening(Option<Vec<Action>>);

impl Global for Opening {}

/// Runs `act` in the window, brought to the front. Opens the window when there is none; it
/// appears asynchronously, so actions arriving meanwhile wait for it.
fn with_window(
    cx: &mut App,
    act: impl FnOnce(&mut Emporio, &mut Window, &mut gpui::Context<Emporio>) + 'static,
) {
    cx.activate(true);
    if let Some(handle) = cx
        .windows()
        .into_iter()
        .find_map(|w| w.downcast::<Emporio>())
    {
        handle
            .update(cx, |this, window, cx| {
                window.activate_window();
                act(this, window, cx)
            })
            .ok();
        return;
    }
    if let Some(queue) = &mut cx.default_global::<Opening>().0 {
        queue.push(Box::new(act));
        return;
    }
    cx.global_mut::<Opening>().0 = Some(vec![Box::new(act)]);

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
    let opening = cx.open_window(options, |window, cx| {
        cx.new(|cx| Emporio::new(store, window, cx))
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let queue = cx.global_mut::<Opening>().0.take().unwrap_or_default();
            match opened {
                Ok(handle) => {
                    for act in queue {
                        handle
                            .update(cx, |this, window, cx| act(this, window, cx))
                            .ok();
                    }
                }
                Err(e) => {
                    log::error!("could not open the window: {e}");
                    if !stays_running(cx) {
                        // Not a service: without a window there is nothing to run. Exiting
                        // releases the D-Bus name instead of leaving a headless owner.
                        eprintln!("emporio: could not open the window: {e}");
                        std::process::exit(1);
                    }
                }
            }
        });
    })
    .detach();
}

pub fn dispatch(command: Command, cx: &mut App) {
    match command {
        Command::Activate => with_window(cx, |_, _, _| {}),
        Command::OpenRef(reference) => {
            with_window(cx, move |this, _, cx| this.open_reference(&reference, cx))
        }
        Command::OpenApp(id) => with_window(cx, move |this, _, cx| this.open_external(&id, cx)),
        Command::Search(query) => with_window(cx, move |this, window, cx| {
            this.search_for(&query, window, cx)
        }),
    }
}

/// Whether the process is meant to stay without a window: it was started with
/// `--no-window`, or the configuration says `run-in-background`.
fn stays_running(cx: &App) -> bool {
    cx.global::<Background>().0
        || cx
            .global::<AppStore>()
            .0
            .read(cx)
            .dist
            .config
            .run_in_background
}

/// Quits when the last window closed, unless the process is meant to stay.
pub fn window_closed(cx: &mut App) {
    if cx.windows().is_empty() && !stays_running(cx) {
        cx.quit();
    }
}
