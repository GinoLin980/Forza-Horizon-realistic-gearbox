use super::connection::field;
use super::output::key_row;
use crate::shell::Shell;
use crate::widgets::{Choice, Look, button, help, page, section, segmented, switch};
use fhrg_runtime::{Command, DriveMode, KeySlot, Language, REPOSITORY, Units, VERSION};
use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let lang = shell.lang();
    let w = lang.words();
    let set = &shell.s.settings;
    let languages = [
        (Language::System, w.system),
        // Whoever is lost in the wrong language still finds their own.
        (Language::English, "English"),
        (Language::TraditionalChinese, "繁體中文"),
    ];
    let languages = languages.map(|(l, name)| {
        Choice::new(
            name,
            set.language == l,
            cx.listener(move |this: &mut Shell, _, _, cx| {
                this.configure(cx, |s| s.language = l);
            }),
        )
    });
    let units = [(Units::Metric, w.metric), (Units::Imperial, w.imperial)].map(|(u, name)| {
        Choice::new(
            name,
            set.units == u,
            cx.listener(move |this: &mut Shell, _, _, cx| {
                this.configure(cx, |s| s.units = u);
            }),
        )
    });
    let slots = DriveMode::ALL.map(KeySlot::Mode).into_iter().chain([KeySlot::Toggle]);
    let slots = slots.map(|slot| key_row(shell, slot, cx)).collect::<Vec<_>>();
    let content = vec![
        div()
            .flex()
            .gap_8()
            .child(section(w.language).child(segmented("language", w.language, languages.into())))
            .child(section(w.units).child(segmented("units", w.units, units.into())))
            .into_any_element(),
        section(w.hotkeys)
            .max_w(px(480.))
            .child(help(w.hotkeys_help))
            .children(slots)
            .into_any_element(),
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(switch(
                "on-top",
                w.always_on_top,
                set.always_on_top,
                cx.processor(|this: &mut Shell, on, _, cx| {
                    this.configure(cx, |s| s.always_on_top = on)
                }),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        switch(
                            "updates",
                            w.updates,
                            set.check_for_updates,
                            cx.processor(|this: &mut Shell, on, _, cx| {
                                this.configure(cx, |s| s.check_for_updates = on);
                            }),
                        )
                        .self_center(),
                    )
                    .child(button(
                        "check-now",
                        w.check_now,
                        Look::Quiet,
                        cx.listener(|this, _, _, _| this.send(Command::CheckForUpdates)),
                    ))
                    // The banner may be taken by something more important.
                    .children(shell.s.update.as_ref().map(|v| div().child(lang.update(v)))),
            )
            .into_any_element(),
        section(w.game_exe)
            .child(field(
                "apply-exe",
                w.game_exe,
                &shell.game_exe,
                260.,
                shell,
                cx,
                Shell::apply_game_exe,
            ))
            .child(help(w.game_exe_help))
            .into_any_element(),
        section(w.about)
            .child(format!("{} {VERSION}", w.app_name))
            .child(lang.cars_known(shell.s.cars_known))
            .child(help(w.license))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(button("github", "GitHub", Look::Plain, |_, _, cx| {
                        cx.open_url(REPOSITORY)
                    }))
                    .child(button("report", w.report_problem, Look::Plain, |_, _, cx| {
                        cx.open_url(&format!("{REPOSITORY}/issues"));
                    })),
            )
            .into_any_element(),
    ];
    page("settings", w.settings, content)
}
