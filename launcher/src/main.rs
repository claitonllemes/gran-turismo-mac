//! Launcher do Gran Turismo 4 em GPUI: escolhe o ISO, prepara com o crate
//! `prep`, ajusta e abre o `gt4-run`.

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

actions!(launcher, [Quit, OpenLogs, ExportLogs]);

fn main() {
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
                MenuItem::action("Abrir a pasta de logs", OpenLogs),
                MenuItem::action("Exportar logs…", ExportLogs),
                MenuItem::separator(),
                MenuItem::action("Sair do Gran Turismo 4", Quit),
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
        .expect("não abriu a janela do launcher");
        cx.activate(true);
    });
}
