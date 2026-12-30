//! GPUI launcher for Gran Turismo 4: picks the ISO, prepares with the
//! `prep` crate, adjusts the settings and opens `gt4-run`.

mod achievements;
mod app;
mod art;
mod data;
mod earned;
mod logs;
mod looks;
mod luts;
mod memcard;
mod options;
mod overlay;
mod pad;
mod prepare;
mod report;
mod screens;
mod settings;
mod speed_tests;
mod state;
mod theme;
mod tools;
mod ui;
mod updates;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, actions,
    point, prelude::*, px, size,
};
use gpui_component::Root;
use prep::i18n::t;

actions!(launcher, [Quit, OpenLogs, ExportLogs, ReportProblem]);

/// Portuguese or English, from the languages in macOS System Settings, in
/// order of preference; the bundle declares the same two, so the system
/// dialogs (save, open) match the launcher. `GT4_LANG` forces one.
fn language() -> prep::i18n::Lang {
    if let Some(forced) = prep::i18n::forced() {
        return forced;
    }
    let languages = objc2_foundation::NSLocale::preferredLanguages();
    let tags: Vec<String> = languages.iter().map(|tag| tag.to_string()).collect();
    prep::i18n::from_tags(tags.iter().map(String::as_str))
}

fn main() {
    prep::i18n::set(language());
    if let Some(root) = prep::pipeline::default_root() {
        logs::init(&root);
    } else {
        env_logger::init();
    }
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        theme::load_fonts(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &OpenLogs, cx| app::with_launcher(cx, |this, cx| this.open_logs(cx)));
        cx.on_action(|_: &ExportLogs, cx| app::with_launcher(cx, |this, cx| this.export_logs(cx)));
        cx.on_action(|_: &ReportProblem, cx| {
            app::with_launcher(cx, |this, cx| this.report(report::About::Other, cx))
        });
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "Gran Turismo 4".into(),
            items: vec![
                MenuItem::action(t("Relatar um problema", "Report a Problem"), ReportProblem),
                MenuItem::action(t("Abrir a pasta de logs", "Open Logs Folder"), OpenLogs),
                MenuItem::action(t("Exportar logs", "Export Logs"), ExportLogs),
                MenuItem::separator(),
                MenuItem::action(t("Sair do Gran Turismo 4", "Quit Gran Turismo 4"), Quit),
            ],
            disabled: false,
        }]);
        let bounds = Bounds::centered(None, size(px(1200.), px(780.)), cx);
        let main = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(760.), px(520.))),
                    // The photos run up to the top edge: the title bar is transparent, with the
                    // traffic lights over the studio backdrop. `app::DRAG_H` is where the window
                    // drags from.
                    titlebar: Some(TitlebarOptions {
                        title: Some("Gran Turismo 4".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(
                            px(screens::settings::LIGHTS.0),
                            px(screens::settings::LIGHTS.1),
                        )),
                    }),
                    app_id: Some("com.github.claitonllemes.gt4".into()),
                    ..Default::default()
                },
                |window, cx| {
                    theme::sync(window, cx);
                    let view = cx.new(|cx| app::Launcher::new(window, cx));
                    cx.set_global(app::Handle(view.downgrade()));
                    cx.new(|cx| Root::new(view, window, cx))
                },
            )
            .expect("could not open the launcher window");
        // Closing the launcher's window quits it: the dialogs' overlay is still there, hidden.
        let main = main.window_id();
        cx.on_window_closed(move |cx, closed| {
            if closed == main {
                cx.quit();
            }
        })
        .detach();
        cx.activate(true);
    });
}
