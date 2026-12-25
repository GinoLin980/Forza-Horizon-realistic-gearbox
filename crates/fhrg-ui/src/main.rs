#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use fhrg_runtime::{DemoChoice, Options, Runtime};
use fhrg_ui::Shell;
use gpui::{AppContext as _, TaskExt as _, TitlebarOptions, WindowBounds, WindowOptions, px, size};
use gpui_component::Root;
use std::cell::RefCell;
use std::rc::Rc;

fn main() -> anyhow::Result<()> {
    // Repairs start this program again as administrator, only for the repair.
    let args: Vec<_> = std::env::args().collect();
    if let Some(code) = fhrg_runtime::run_elevated_helper(&args) {
        std::process::exit(code);
    }
    env_logger::init();

    let demo = args.iter().any(|a| a == "--demo").then(DemoChoice::default);
    // Only the newest snapshot matters. The gearbox never waits for the window.
    let (publish, snapshots) = async_channel::bounded(1);
    let runtime = Runtime::start(Options { dir: None, demo }, move |snapshot| {
        let _ = publish.force_send(snapshot);
    })?;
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
            titlebar: Some(TitlebarOptions {
                title: Some("Realistic Gearbox".into()),
                ..Default::default()
            }),
            app_id: Some("forza-gearbox".into()),
            ..Default::default()
        };
        cx.spawn(async move |cx| {
            // The first one comes at once and spares the window an empty state.
            let first = snapshots.recv().await?;
            let send: fhrg_ui::Send = Rc::new(move |command| {
                if let Some(runtime) = &*runtime.borrow() {
                    runtime.send(command);
                }
            });
            cx.open_window(options, |window, cx| {
                let shell = cx.new(|cx| Shell::new(first, send, window, cx));
                shell.update(cx, |shell, cx| shell.follow(snapshots, cx));
                cx.new(|cx| Root::new(shell, window, cx))
            })
            .await?;
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
    });
    Ok(())
}
