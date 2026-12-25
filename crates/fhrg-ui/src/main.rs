#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use fhrg_runtime::{DemoChoice, Language, Options, RELAUNCH_FLAG, Runtime};
use fhrg_ui::text::Lang;
use fhrg_ui::{Shell, system};
use gpui::{AppContext as _, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TITLE: &str = "Realistic Gearbox";

fn main() {
    // Repairs start this program again as administrator, only for the repair.
    let args: Vec<_> = std::env::args().collect();
    if let Some(code) = fhrg_runtime::run_elevated_helper(&args) {
        std::process::exit(code);
    }
    env_logger::init();

    let has = |flag: &str| args.iter().any(|a| a == flag);
    let demo = has("--demo").then(DemoChoice::default);
    // The copy that asked for more rights still has to save and leave.
    let patience = Duration::from_secs(if has(RELAUNCH_FLAG) { 15 } else { 1 });
    // Only the newest snapshot matters. The gearbox never waits for the window.
    let (publish, snapshots) = async_channel::bounded(1);
    let runtime = Runtime::start(Options { dir: None, demo, patience }, move |snapshot| {
        let _ = publish.force_send(snapshot);
    });
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(e) => {
            let lang = Lang::of(Language::System);
            let is_running = e.kind() == std::io::ErrorKind::AlreadyExists;
            if is_running && system::show_window(TITLE) {
                return;
            }
            let text =
                if is_running { lang.already_running() } else { lang.no_start(&e.to_string()) };
            system::complain(TITLE, &text);
            std::process::exit(1);
        }
    };
    let runtime = Rc::new(RefCell::new(Some(runtime)));

    gpui_platform::application().run(move |cx| {
        if let Err(e) = fhrg_ui::init(cx) {
            log::error!("cannot load the fonts: {e}");
        }
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        // Saves what was learned and releases every key.
        let last = runtime.clone();
        cx.on_app_quit(move |_| {
            drop(last.borrow_mut().take());
            async {}
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1140.), px(760.)), cx)),
            window_min_size: Some(size(px(920.), px(600.))),
            titlebar: Some(TitlebarOptions { title: Some(TITLE.into()), ..Default::default() }),
            app_id: Some("forza-gearbox".into()),
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            // The first one comes at once and spares the window an empty state.
            let Ok(first) = snapshots.recv().await else { return };
            let lang = Lang::of(first.settings.language);
            let send: fhrg_ui::Send = Rc::new(move |command| {
                if let Some(runtime) = &*runtime.borrow() {
                    runtime.send(command);
                }
            });
            let window = cx.open_window(options, |window, cx| {
                let shell = cx.new(|cx| Shell::new(first, send, window, cx));
                shell.update(cx, |shell, cx| shell.follow(snapshots, cx));
                cx.new(|cx| Root::new(shell, window, cx))
            });
            if let Err(e) = window.await {
                log::error!("cannot open the window: {e:#}");
                system::complain(TITLE, &lang.no_window(&e.to_string()));
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}
