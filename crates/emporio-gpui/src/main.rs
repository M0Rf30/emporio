//! emporio: a Flatpak app store on gpui.

mod account;
mod addons;
mod app;
mod assets;
mod autostart;
mod chrome;
mod colour;
mod curated;
mod daemon;
mod details;
mod explore;
mod extensions;
mod firmware;
mod fonts;
mod input;
mod lists;
mod markdown;
mod mime_ui;
mod page;
mod perms;
mod portal_store;
mod preinstall;
mod remotes;
mod reviews;
mod safety;
mod settings;
mod shell;
mod shortcuts;
mod store;
mod system;
mod system_look;
mod theme;
mod uninstall;
mod widgets;

use futures::StreamExt;
use gpui::{App, AppContext};
use gpui_platform::application;
use tracing_subscriber::EnvFilter;

use crate::{
    daemon::{Acquired, Cli, Handle, Parsed},
    shell::{AppStore, Background},
    store::Store,
    theme::Theme,
};

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,wgpu=warn,naga=warn")),
        )
        .init();

    // Before anything is printed, so that the usage and the errors are localised.
    let prefs = emporio_core::prefs::Prefs::load();
    emporio_core::i18n::select(prefs.language.as_deref());
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    let cli = match Cli::parse(std::env::args().skip(1), &cwd) {
        Ok(Parsed::Run(cli)) => cli,
        Ok(Parsed::Help) => return print!("{}", emporio_core::fl!("shell-cli-usage")),
        Ok(Parsed::Version) => return println!("emporio {}", env!("CARGO_PKG_VERSION")),
        Err(message) => {
            eprintln!(
                "{}",
                emporio_core::fl!("shell-cli-error", message = message)
            );
            std::process::exit(2);
        }
    };
    if cli.status {
        println!("{}", daemon::Pending::read().json());
        return;
    }
    let commands = cli.commands();

    // One instance per session: hand the arguments to the one that has the name.
    let service = match daemon::acquire() {
        Acquired::Owner(service) => Some(service),
        Acquired::Taken(connection) => {
            if let Err(e) = daemon::forward(&connection, &commands) {
                eprintln!(
                    "{}",
                    emporio_core::fl!("shell-cli-forward-failed", error = e.to_string())
                );
                std::process::exit(1);
            }
            return;
        }
        Acquired::Unavailable(e) => {
            log::warn!(
                "no session bus, running without the search provider and single-instance: {e}"
            );
            None
        }
    };

    application()
        .with_assets(assets::source())
        .run(move |cx: &mut App| {
            fonts::install(cx);
            cx.set_global(settings::UserPrefs(prefs));
            system_look::start(cx);
            Theme::refresh(cx.window_appearance(), cx);
            input::bind_keys(cx);
            app::bind_keys(cx);
            cx.on_action(|_: &app::Quit, cx| cx.quit());
            cx.on_window_closed(|cx, _| shell::window_closed(cx))
                .detach();
            cx.set_global(Background(cli.no_window));

            let handle = service.as_ref().map(|s| Handle {
                shared: s.shared.clone(),
                notifier: s.notifier(),
                notify_initial: cli.no_window,
            });
            let store = cx.new(|cx| Store::new(handle, cx));
            cx.set_global(AppStore(store));

            for command in commands {
                shell::dispatch(command, cx);
            }
            shell::started(cx);
            if let Some(mut service) = service {
                // Calls from other processes and the shell, for as long as the app runs.
                cx.spawn(async move |cx| {
                    while let Some(command) = service.commands.next().await {
                        cx.update(|cx| shell::dispatch(command, cx));
                    }
                })
                .detach();
            }
        });
}
