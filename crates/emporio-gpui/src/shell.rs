//! Windows and the process lifetime: what the command line and D-Bus calls turn into.

use std::sync::atomic::{AtomicBool, Ordering};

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
/// `--no-window`, or the user's setting says so, or without one the configuration says
/// `run-in-background`.
fn stays_running(cx: &App) -> bool {
    cx.global::<Background>().0 || background_enabled(cx)
}

/// Whether to keep running without a window: the user's setting, else the distributor's
/// configuration.
pub fn background_enabled(cx: &App) -> bool {
    cx.global::<crate::settings::UserPrefs>()
        .0
        .run_in_background
        .unwrap_or_else(|| {
            cx.global::<AppStore>()
                .0
                .read(cx)
                .dist
                .config
                .run_in_background
        })
}

/// Whether the queue has a job that quitting would cut short.
fn busy(cx: &App) -> bool {
    cx.global::<AppStore>().0.read(cx).has_active_jobs()
}

/// Quits when the last window closed, unless the process is meant to stay or a job is running:
/// then it stays until the queue is empty, and quits after that.
pub fn window_closed(cx: &mut App) {
    if !cx.windows().is_empty() {
        return;
    }
    if busy(cx) {
        request_background();
        if !stays_running(cx) {
            quit_when_idle(cx);
        }
    } else if !stays_running(cx) {
        cx.quit();
    } else {
        request_background();
    }
}

/// Called once at startup: a process without a window asks to be allowed to run on.
pub fn started(cx: &mut App) {
    if stays_running(cx) && cx.windows().is_empty() {
        request_background();
    }
}

/// Quits as soon as no window is open and the queue has no job left.
fn quit_when_idle(cx: &mut App) {
    if cx.try_global::<WaitingForJobs>().is_some() {
        return;
    }
    let store = cx.global::<AppStore>().0.clone();
    let watch = cx.observe(&store, |store, cx| {
        if cx.windows().is_empty() && !store.read(cx).has_active_jobs() && !stays_running(cx) {
            cx.quit();
        }
    });
    cx.set_global(WaitingForJobs { _watch: watch });
}

/// Keeps the observer of [`quit_when_idle`] alive.
struct WaitingForJobs {
    _watch: gpui::Subscription,
}

impl Global for WaitingForJobs {}

/// Asks the Background portal to let the process run without a window, once. A sandboxed
/// app that has no window can be stopped by the desktop otherwise; the answer does not matter
/// here, the portal remembers it.
fn request_background() {
    static REQUESTED: AtomicBool = AtomicBool::new(false);
    if REQUESTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        if let Err(e) = futures::executor::block_on(daemon::request_background(emporio_core::fl!(
            "shell-background-reason"
        ))) {
            log::debug!("background portal: {e}");
        }
    });
}
