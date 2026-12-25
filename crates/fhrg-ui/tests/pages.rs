//! Draws every page without a screen, from a short simulated drive.
//!
//! The pictures end up in `CARGO_TARGET_TMPDIR`. `FHRG_WARM_UP` is the length of
//! the drive in seconds; longer ones show more gears learned. `FHRG_SIZE` is the
//! size of the window, such as `920x600`.
//! GPUI has no renderer without a screen for Windows.
#![cfg(not(windows))]

use fhrg_runtime::{Command, DemoChoice, Language, Options, Runtime, Snapshot};
use fhrg_ui::{Page, Shell};
use gpui::{AppContext as _, HeadlessAppContext, Pixels, Size, px, size};
use gpui_component::Root;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

fn drive(demo: Option<DemoChoice>, dir: &Path) -> Vec<Snapshot> {
    let seconds = std::env::var("FHRG_WARM_UP").ok().and_then(|s| s.parse().ok()).unwrap_or(3.0);
    let seconds = if demo.is_some() { seconds } else { 0.6 };
    let (tx, rx) = mpsc::channel();
    let options = Options { dir: Some(dir.to_owned()), demo, ..Options::default() };
    let runtime = Runtime::start(options, move |s| drop(tx.send(s))).unwrap();
    let end = Instant::now() + Duration::from_secs_f32(seconds);
    let mut all = Vec::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        all.extend(rx.recv_timeout(left));
    }
    drop(runtime);
    all.split_off(all.len().saturating_sub(100))
}

/// One drive and one wait for the game, shared because both use the same port.
fn snapshots() -> &'static [(&'static str, Vec<Snapshot>)] {
    static ALL: OnceLock<Vec<(&str, Vec<Snapshot>)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let settings = Path::new(env!("CARGO_TARGET_TMPDIR")).join("settings");
        std::fs::create_dir_all(&settings).unwrap();
        let driving = drive(Some(DemoChoice::default()), &settings);
        vec![("driving", driving), ("waiting", drive(None, &settings))]
    })
}

fn window_size() -> Size<Pixels> {
    let text = std::env::var("FHRG_SIZE").unwrap_or_default();
    let parsed = text.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
    let (w, h): (f32, f32) = parsed.unwrap_or((1140.0, 760.0));
    size(px(w), px(h))
}

#[test]
fn every_page_draws_in_english() -> anyhow::Result<()> {
    draw(Language::English, "en")
}

#[test]
fn every_page_draws_in_chinese() -> anyhow::Result<()> {
    draw(Language::TraditionalChinese, "zh")
}

fn draw(language: Language, code: &str) -> anyhow::Result<()> {
    let out = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let text = gpui_platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(()), || {
        gpui_platform::current_headless_renderer()
    });
    cx.update(fhrg_ui::init)?;

    for (name, snapshots) in snapshots() {
        let mut snapshots = snapshots.clone();
        for s in &mut snapshots {
            Arc::make_mut(&mut s.settings).language = language;
        }
        let mut shell = None;
        let window = cx.open_window(window_size(), |window, cx| {
            let send: fhrg_ui::Send = Rc::new(|_: Command| {});
            let first = snapshots[0].clone();
            let view = cx.new(|cx| Shell::new(first, send, window, cx));
            shell = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        })?;
        let shell = shell.unwrap();
        cx.update(|cx| {
            shell.update(cx, |shell, cx| snapshots.drain(..).for_each(|s| shell.show(s, cx)));
        });
        for page in Page::ALL {
            cx.update(|cx| shell.update(cx, |shell, cx| shell.go(page, cx)));
            cx.run_until_parked();
            let image = cx.capture_screenshot(window.into())?;
            let bright = image.pixels().filter(|p| p.0[0] > 200).count();
            assert!(bright > 1000, "{page:?} is empty");
            image.save(out.join(format!("{code}-{name}-{page:?}.png")))?;
        }
    }
    Ok(())
}
