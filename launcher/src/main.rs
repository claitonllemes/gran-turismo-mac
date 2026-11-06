//! GPUI launcher for Gran Turismo 4: picks the ISO, prepares with the
//! `prep` crate, adjusts the settings and opens `gt4-run`.

mod app;
mod logs;
mod memcard;
mod prepare;
mod screens;
mod settings;
mod state;
mod theme;
mod tools;
mod ui;

use gpui::{
    App, Bounds, KeyBinding, Menu, MenuItem, TitlebarOptions, WindowBounds, WindowOptions, actions,
    prelude::*, px, size,
};
use gpui_component::Root;
use prep::i18n::t;

actions!(launcher, [Quit, OpenLogs, ExportLogs]);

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
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &OpenLogs, cx| app::with_launcher(cx, |this, cx| this.open_logs(cx)));
        cx.on_action(|_: &ExportLogs, cx| app::with_launcher(cx, |this, cx| this.export_logs(cx)));
        cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
        cx.set_menus(vec![Menu {
            name: "Gran Turismo 4".into(),
            items: vec![
                MenuItem::action(t("Abrir a pasta de logs", "Open Logs Folder"), OpenLogs),
                MenuItem::action(t("Exportar logs…", "Export Logs…"), ExportLogs),
                MenuItem::separator(),
                MenuItem::action(t("Sair do Gran Turismo 4", "Quit Gran Turismo 4"), Quit),
            ],
            disabled: false,
        }]);
        // Closing the window quits the launcher.
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(880.), px(600.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(760.), px(520.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Gran Turismo 4".into()),
                    ..Default::default()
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
        cx.activate(true);
    });
}
