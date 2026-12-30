//! The window: Home with the car and Play, the achievements, and Settings with its sections under a header with
//! its photo and a way back to Home. The installation's details open as a modal over either.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Context, FocusHandle, FontWeight, Global, InteractiveElement, IntoElement,
    KeyUpEvent, Keystroke, MouseButton, ObjectFit, ParentElement, PlatformInput, Render,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledImage, WeakEntity,
    Window, canvas, div, img, prelude::FluentBuilder, px,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::tooltip::Tooltip;

use prep::i18n::t;
use prep::tr;

use crate::art::Photo;
use crate::pad::{self, Nav};
use crate::prepare::Prep;
use crate::report::{About, Report};
use crate::screens;
use crate::state::{Backend, Busy, GameExit, Status};
use crate::theme::{self, Palette, Tone};
use crate::ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The hero: the car, the game's state and Play.
    Home,
    /// Every achievement, with what was earned (#378).
    Achievements,
    /// The career's cars, events and diary, from the save and the disc (#427, #429, #430).
    Career,
    /// Everything else, in sections: video, controls, memory card, game, support.
    Settings,
}

pub struct Launcher {
    pub backend: Backend,
    pub screen: Screen,
    pub status: Status,
    /// The red banner at the top of the screen.
    pub error: Option<SharedString>,
    /// The green banner at the top of the screen, like "Logs exportados". Set it with
    /// [`Launcher::show_notice`], which takes it away after a while.
    pub notice: Option<SharedString>,
    /// Counts the notices shown, so a timer only takes away the notice it was started for.
    notice_seq: u64,
    /// The pointer is over the notice: its timer waits, so a long text can be read in the
    /// tooltip.
    notice_hovered: bool,
    pub last_exit: Option<GameExit>,
    /// The report's .zip is being written: a second click waits for it.
    reporting: bool,
    /// Shows the end of the game's log.
    pub show_tail: bool,
    /// The preparation in progress, or the last one.
    pub prep: Prep,
    /// Each screen's own state, in `screens/`; `prepare_screen` is the installation's modal.
    pub prepare_screen: screens::prepare::State,
    /// The window the installation's modal opens in, over this one, so the screen behind blurs.
    pub overlay: crate::overlay::State,
    pub controls: screens::controls::State,
    /// Controls' Keyboard panel, folded at start.
    pub controls_keyboard: screens::settings::Fold,
    pub card: screens::card::State,
    pub slideshow: screens::home::Slideshow,
    pub achievements: screens::achievements::State,
    pub career: screens::career::State,
    /// The newer release found on GitHub, What's new and the installation of it (#383).
    pub updates: screens::updates::State,
    /// The open section of Settings.
    pub settings_tab: screens::settings::Tab,
    /// When the Settings sidebar last collapsed or expanded: it eases for a moment after.
    pub sidebar_moved: Option<Instant>,
    /// Video's Quality, Display and Advanced panels, folded at start; at most one is open.
    pub video_quality: screens::settings::Fold,
    pub video_display: screens::settings::Fold,
    pub video_advanced: screens::settings::Fold,
    /// Video's Colour panel (#246), folded at start, and the `.cube` files of `luts/`, read when
    /// Video opens and when the window comes back to the front.
    pub video_color: screens::settings::Fold,
    pub luts: Vec<crate::luts::Lut>,
    /// Video's Effects panel (#252), folded at start.
    pub video_effects: screens::settings::Fold,
    /// Game's Gameplay and Advanced panels (folded at start), the Every course in Arcade, Skip the
    /// intro and Real car data lines of `options.txt` (read when the section opens) and the space its storage
    /// bar shows, `None` until the first measure.
    pub game_gameplay: screens::settings::Fold,
    pub game_data: screens::settings::Fold,
    pub game_advanced: screens::settings::Fold,
    pub arcade_courses: bool,
    pub skip_intro: bool,
    pub car_data: bool,
    /// The race length lines (#420): the lap multiplier, the shorter championships and Arcade's 99 laps.
    pub race_laps: u32,
    pub short_series: bool,
    pub arcade_laps: bool,
    /// The event rules lines (#423): classic events up to 1979 and any car in a race already won.
    pub classics_1979: bool,
    pub won_any_car: bool,
    /// The Garage button on an event's page (#426).
    pub event_garage: bool,
    /// The mark on the cars already owned, in the shops (#436).
    pub owned_cars: bool,
    pub game_usage: Option<crate::data::Usage>,
    /// What Game's Manage data panel lists (#264), measured with the storage bar.
    pub game_manage: Option<crate::data::Manage>,
    /// Support's Logs, Tools (shown open on its own when a tool is missing) and Advanced panels,
    /// all folded at start.
    pub support_logs: screens::settings::Fold,
    pub support_tools: screens::settings::Fold,
    pub support_updates: screens::settings::Fold,
    pub support_advanced: screens::settings::Fold,
    pub support_credits: screens::settings::Fold,
    /// Grows with each status check; only the latest check's result is kept.
    status_generation: u64,
    /// Home's main button (Play, Install), where the controller's focus starts on Home (#273).
    pub home_focus: FocusHandle,
    /// Settings' scrolling content, which follows the controller's focus.
    screen_scroll: ScrollHandle,
    /// The controller's A sent Enter down: its release sends Enter up, which clicks.
    accept_down: bool,
}

/// The widest the screen's content gets: on a large window the panels stay readable instead of
/// stretching across it.
const CONTENT_MAX_W: f32 = 860.;

/// The secondary screens' header, with the photo on its right: lower than the 224 points it
/// had over the tabs, so the first panel starts higher.
const HEADER_H: f32 = 176.;

/// The strip at the top that stands in for the transparent title bar: dragging it moves the
/// window and a double click zooms it. Nothing clickable sits in it.
pub const DRAG_H: f32 = 40.;

impl Launcher {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Launcher {
        cx.observe_window_appearance(window, |_, window, cx| theme::sync(window, cx))
            .detach();
        cx.observe_window_bounds(window, |this, _, cx| crate::overlay::follow(this, cx))
            .detach();
        // Coming back to the window checks again: the Command Line Tools may have been installed
        // or the ISO moved in the meantime.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh(cx);
                // The player may have put LUTs in the folder in the Finder meanwhile.
                if this.screen == Screen::Settings
                    && this.settings_tab == screens::settings::Tab::Video
                {
                    this.luts = crate::luts::list(&this.backend.root);
                }
                if this.screen == Screen::Achievements {
                    screens::achievements::read(this);
                }
                if this.screen == Screen::Career {
                    screens::career::read(this, cx);
                }
            }
        })
        .detach();
        // Quitting during an installation stops its tools instead of leaving them running.
        cx.on_app_quit(|this, _| {
            this.backend.cancel_prepare();
            async {}
        })
        .detach();
        screens::home::start_slideshow(cx);
        crate::overlay::prepare(cx);
        // The controller, for the whole window (#273).
        let navigation = pad::navigation();
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(nav) = navigation.recv().await {
                // Three steps, so the window's listeners never run while the launcher is being
                // updated: read the window, update the launcher, then act on the window.
                let Ok((menu, focused)) =
                    cx.update(|window, cx| (in_menu(window), window.focused(cx).is_some()))
                else {
                    break;
                };
                let Ok(step) = this.update(cx, |this, cx| this.on_pad(nav, menu, focused, cx))
                else {
                    break;
                };
                if let Some(step) = step
                    && cx.update(|window, cx| step.run(window, cx)).is_err()
                {
                    break;
                }
            }
        })
        .detach();
        if crate::updates::checks_at_start() {
            // After the launcher exists: the check answers into it.
            cx.defer(|cx| {
                with_launcher(cx, |this, cx| screens::updates::check(this, false, cx));
            });
        }
        let backend = Backend::new();
        // The first check runs before the window shows, so Home never draws an empty state.
        let status = crate::state::status(&backend.status_inputs());
        Launcher {
            backend,
            screen: Screen::Home,
            status,
            error: None,
            notice: None,
            notice_seq: 0,
            notice_hovered: false,
            last_exit: None,
            reporting: false,
            show_tail: false,
            prep: Prep::default(),
            prepare_screen: Default::default(),
            overlay: crate::overlay::State::new(window.window_handle()),
            controls: Default::default(),
            controls_keyboard: screens::settings::Fold::new(false),
            card: Default::default(),
            slideshow: Default::default(),
            achievements: Default::default(),
            career: Default::default(),
            updates: Default::default(),
            settings_tab: Default::default(),
            sidebar_moved: None,
            video_quality: screens::settings::Fold::new(false),
            video_display: screens::settings::Fold::new(false),
            video_advanced: screens::settings::Fold::new(false),
            video_color: screens::settings::Fold::new(false),
            video_effects: screens::settings::Fold::new(false),
            luts: Vec::new(),
            game_gameplay: screens::settings::Fold::new(false),
            game_data: screens::settings::Fold::new(false),
            game_advanced: screens::settings::Fold::new(false),
            arcade_courses: false,
            skip_intro: false,
            car_data: false,
            race_laps: 1,
            short_series: false,
            arcade_laps: false,
            classics_1979: false,
            won_any_car: false,
            event_garage: false,
            owned_cars: false,
            game_usage: None,
            game_manage: None,
            support_logs: screens::settings::Fold::new(false),
            support_tools: screens::settings::Fold::new(false),
            support_updates: screens::settings::Fold::new(false),
            support_advanced: screens::settings::Fold::new(false),
            support_credits: screens::settings::Fold::new(false),
            status_generation: 0,
            home_focus: cx.focus_handle(),
            screen_scroll: ScrollHandle::new(),
            accept_down: false,
        }
    }

    /// One controller event (#273), mapped onto GPUI's own focus: a direction moves between the
    /// tab stops (or through an open menu), A is Enter, B goes back, LB and RB change the
    /// Settings section and Start plays. `menu` says a menu has the focus and `focused` that
    /// something has it. What it does to the window comes back as a [`PadStep`], run once the
    /// launcher is no longer being updated: a key sent to the window may click a button whose
    /// listener updates the launcher.
    fn on_pad(
        &mut self,
        nav: Nav,
        menu: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Option<PadStep> {
        // Not the launcher's turn: another app or a native dialog is in front, or the game runs
        // (gilrs on macOS still sees the controller in the background).
        if cx.active_window().is_none() || self.backend.busy == Busy::Playing {
            self.accept_down = false;
            return None;
        }
        if pad::set_visible(true) {
            theme::show_focus(true, cx);
        }
        cx.notify();
        // The installation's details sit in the overlay window: B closes them. One that is
        // leaving no longer takes anything.
        let leaving = self.overlay.leaving();
        if self.prepare_screen.open && !leaving {
            if nav == Nav::Back {
                screens::prepare::close(self, cx);
            }
            return None;
        }
        // What's new sits there too: A is its main button (Update or Close), B goes back.
        if self.updates.is_open() && !leaving {
            match nav {
                Nav::Back => screens::updates::back(self, cx),
                Nav::Accept(true) => screens::updates::accept(self, cx),
                _ => {}
            }
            return None;
        }
        // Controls waits for a key: B gives up, the rest waits.
        if screens::controls::capturing(self) {
            if nav == Nav::Back {
                screens::controls::on_leave(self);
            }
            return None;
        }
        match nav {
            Nav::Move(dir) if menu => Some(PadStep::Key(dir.key())),
            Nav::Move(dir) => {
                pad::request_follow();
                Some(if !focused {
                    self.first_focus()
                } else if dir.forward() {
                    PadStep::Next
                } else {
                    PadStep::Prev
                })
            }
            Nav::Accept(true) if !focused => {
                pad::request_follow();
                Some(self.first_focus())
            }
            Nav::Accept(true) => {
                self.accept_down = true;
                Some(PadStep::Key("enter"))
            }
            Nav::Accept(false) => {
                std::mem::take(&mut self.accept_down).then_some(PadStep::KeyUp("enter"))
            }
            Nav::Back if menu => Some(PadStep::Key("escape")),
            Nav::Back => (self.screen != Screen::Home).then(|| {
                self.go(Screen::Home, cx);
                PadStep::Blur
            }),
            Nav::Start => {
                if self.screen == Screen::Home
                    && self.status.ready
                    && self.backend.busy == Busy::Idle
                {
                    self.play(cx);
                }
                None
            }
            Nav::Section(step) => (self.screen == Screen::Settings && !menu).then(|| {
                screens::settings::step(self, step, cx);
                PadStep::Blur
            }),
        }
    }

    /// Where the controller's focus starts: Home's main button, the first achievement
    /// or the first item of the Settings section.
    fn first_focus(&self) -> PadStep {
        match self.screen {
            Screen::Home => PadStep::Focus(self.home_focus.clone()),
            Screen::Achievements | Screen::Career | Screen::Settings => PadStep::Next,
        }
    }

    /// Checks the tools, the disc and the preparation again, on the background executor: it
    /// reads `CORE.GT4` and runs `xcode-select`. Only what can change the status calls it (the
    /// ISO, a preparation, the game closing, the window coming back), not every click.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_then(cx, |_, _| {});
    }

    /// [`Self::refresh`], then `after` with the new status in place (skipped when a newer
    /// check started meanwhile).
    fn refresh_then(
        &mut self,
        cx: &mut Context<Self>,
        after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.status_generation += 1;
        let generation = self.status_generation;
        let inputs = self.backend.status_inputs();
        let check = cx
            .background_executor()
            .spawn(async move { crate::state::status(&inputs) });
        cx.spawn(async move |this, cx| {
            let status = check.await;
            let _ = this.update(cx, |this, cx| {
                if this.status_generation == generation {
                    this.status = status;
                    // An install, an uninstall or the game closing changed the files: Game's
                    // storage bar measures them again while it is on screen.
                    if this.screen == Screen::Settings
                        && this.settings_tab == screens::settings::Tab::Game
                    {
                        screens::game::measure(this, cx);
                    }
                    after(this, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn go(&mut self, screen: Screen, cx: &mut Context<Self>) {
        if self.screen == Screen::Settings && screen != Screen::Settings {
            screens::settings::on_leave(self);
        }
        self.screen = screen;
        self.error = None;
        self.notice = None;
        match screen {
            Screen::Home => {}
            Screen::Achievements => screens::achievements::on_enter(self),
            Screen::Career => screens::career::on_enter(self, cx),
            Screen::Settings => screens::settings::on_enter(self, cx),
        }
        cx.notify();
    }

    /// Shows `text` on the green banner for [`NOTICE_TIME`], longer while the pointer is over
    /// it; a newer notice or the × takes it away sooner.
    pub fn show_notice(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(text.into());
        self.notice_seq += 1;
        self.notice_hovered = false;
        let seq = self.notice_seq;
        cx.spawn(async move |this, cx| {
            let mut wait = NOTICE_TIME;
            loop {
                cx.background_executor().timer(wait).await;
                let done = this.update(cx, |this, cx| {
                    if this.notice_seq != seq || this.notice.is_none() {
                        return true;
                    }
                    if this.notice_hovered {
                        return false;
                    }
                    this.notice = None;
                    cx.notify();
                    true
                });
                if done.unwrap_or(true) {
                    break;
                }
                wait = NOTICE_HOVER_RECHECK;
            }
        })
        .detach();
        cx.notify();
    }

    /// Shows an action's result: an error becomes the red banner, success clears it.
    pub fn attempt(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        if let Err(error) = &result {
            log::warn!("error on {:?}: {error}", self.screen);
        }
        self.error = result.err().map(SharedString::from);
        cx.notify();
    }

    /// Opens the logs folder in Finder.
    pub fn open_logs(&mut self, cx: &mut Context<Self>) {
        let result = crate::logs::open_folder(&self.backend.root);
        self.attempt(result, cx);
    }

    /// Asks where to save and writes the `.zip` with the logs; then shows the
    /// file in Finder.
    pub fn export_logs(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(t("Exportar logs", "Export Logs"))
            .set_file_name(crate::logs::file_name())
            .add_filter(t("Arquivo zip", "Zip archive"), &["zip"]);
        let root = self.backend.root.clone();
        let summary = self.summary();
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.save_file().await else {
                return;
            };
            let dest: PathBuf = file.path().to_path_buf();
            let result = {
                let dest = dest.clone();
                cx.background_executor()
                    .spawn(async move { crate::logs::export(&root, &summary, &dest) })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                if result.is_ok() {
                    let _ = std::process::Command::new("open").arg("-R").arg(&dest).spawn();
                    this.show_notice(
                        tr!("Logs exportados para {}. Mande esse arquivo junto com o relato do problema.", "Logs exported to {}. Attach this file to your problem report.",
                            dest.display()
                        ),
                        cx,
                    );
                }
                this.attempt(result, cx);
            });
        })
        .detach();
    }

    /// Report a Problem: writes the logs' .zip, opens the bug form on GitHub with everything the launcher knows
    /// typed in and shows the .zip in Finder, to be dragged to the form. The player reads and submits it.
    pub fn report(&mut self, about: About, cx: &mut Context<Self>) {
        if self.reporting {
            return;
        }
        self.reporting = true;
        let root = self.backend.root.clone();
        let summary = self.summary();
        let mut report = self.report_about(about);
        cx.spawn(async move |this, cx| {
            let (report, zip) = cx
                .background_executor()
                .spawn(async move {
                    report.title = crate::logs::redact(&report.title);
                    report.happened = crate::logs::redact(&report.happened);
                    report.error = crate::logs::redact(&report.error);
                    report.details = crate::logs::details(&summary);
                    let zip = crate::logs::report_file()
                        .and_then(|dest| crate::logs::export(&root, &summary, &dest).map(|()| dest));
                    (report, zip)
                })
                .await;
            let opened = this.update(cx, |this, cx| {
                this.reporting = false;
                cx.open_url(&report.url());
                if zip.is_ok() {
                    this.show_notice(
                        t(
                            "O formulário abriu no navegador, já preenchido. Arraste para ele o .zip que o Finder mostra e envie.",
                            "The form opened in your browser, already filled in. Drag the .zip shown in Finder to it and submit.",
                        ),
                        cx,
                    );
                }
                let zip = zip.map_err(|error| {
                    tr!("o .zip dos logs não foi criado: {error}", "the logs' .zip was not created: {error}")
                });
                let file = zip.as_ref().ok().cloned();
                this.attempt(zip.map(|_| ()), cx);
                file
            });
            if let Ok(Some(file)) = opened {
                // After the browser, so Finder's window ends up over it and the file can be dragged.
                cx.background_executor().timer(FINDER_AFTER_BROWSER).await;
                let _ = std::process::Command::new("open").arg("-R").arg(file).spawn();
            }
        })
        .detach();
    }

    /// The parts of the report that depend on what went wrong, in English like the repository.
    fn report_about(&self, about: About) -> Report {
        match about {
            About::Installation => {
                let step = self.prep.failed_step().map_or(String::new(), |step| {
                    format!(" at step {} ({})", step.number(), step.id())
                });
                Report {
                    title: format!("Installation fails{step}"),
                    happened: format!("The installation stopped{step}. The error is below.\n\n"),
                    error: self.prep.failure().unwrap_or_default().into(),
                    ..Report::default()
                }
            }
            About::Game => {
                let Some(exit) = &self.last_exit else {
                    return Report::default();
                };
                let why = exit.reason.clone().unwrap_or_else(|| {
                    exit.code
                        .map_or("no reason in the log".into(), |code| format!("code {code}"))
                });
                Report {
                    title: format!("Game stops: {why}"),
                    happened: format!(
                        "The game stopped after {}: {why}.\n\nWhat I was doing (screen, car, track): ",
                        crate::state::duration(exit.seconds)
                    ),
                    error: exit.tail.clone(),
                    ..Report::default()
                }
            }
            About::Other => Report::default(),
        }
    }

    /// What the launcher knows now, for the log bundle's `system.txt` and the report's form.
    fn summary(&self) -> String {
        let s = &self.status;
        let disc = match (&s.disc, &s.disc_error) {
            (Some(disc), _) => format!("{} ({})", disc.serial, disc.region),
            (None, Some(error)) => format!("error: {error}"),
            (None, None) => "none".into(),
        };
        let exit = self.last_exit.as_ref().map_or("none".to_string(), |exit| {
            format!(
                "{} after {}, code {:?}",
                exit.reason.as_deref().unwrap_or("no reason"),
                crate::state::duration(exit.seconds),
                exit.code
            )
        });
        let prep = self
            .prep
            .finished
            .map_or("none in this run".to_string(), |f| {
                format!(
                    "{} in {}",
                    if f.ok {
                        "ok"
                    } else if f.cancelled {
                        "cancelled"
                    } else {
                        "failed"
                    },
                    crate::state::duration(f.seconds)
                )
            });
        format!(
            "engine: {:?}\n\
             engine build: {}\n\
             game prepared with: {}\n\
             disc: {disc}\n\
             prepared: {}{}\n\
             pending: {} functions, {} VU1 microprograms\n\
             tools: {:?}\n\
             settings: {}\n\
             last preparation: {prep}\n\
             last game session: {exit}\n\
             error on screen: {}",
            self.backend.engine,
            self.backend
                .build
                .as_ref()
                .map_or("unknown".into(), |b| b.to_text()),
            match (&s.game_build, s.prepared) {
                (Some(build), _) => build.to_text(),
                (None, true) => "unknown (stamp without build)".into(),
                (None, false) => "not installed".into(),
            },
            if s.ready { "yes" } else { "no" },
            s.reason
                .as_ref()
                .map(|r| format!(" ({r})"))
                .unwrap_or_default(),
            s.pending.functions,
            s.pending.programs,
            s.tools,
            self.backend.settings.describe(),
            self.error.as_deref().unwrap_or("none"),
        )
    }

    /// Opens the macOS dialog and changes the ISO. With `install`, a disc that is not installed
    /// yet starts installing right away: on Home, choosing the ISO is the first step of Install.
    pub fn choose_iso(&mut self, install: bool, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(t(
                "Escolher o ISO do Gran Turismo 4",
                "Choose the Gran Turismo 4 ISO",
            ))
            .add_filter(t("Imagem de disco", "Disc image"), &["iso"]);
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let disc = {
                let path = path.clone();
                cx.background_executor()
                    .spawn(async move { crate::state::inspect(&path) })
                    .await
            };
            let _ = this.update(cx, |this, cx| {
                let result = this.backend.choose_iso(path, disc);
                if result.is_ok() {
                    this.last_exit = None;
                    this.refresh_then(cx, move |this, cx| {
                        let s = &this.status;
                        let installable = s.disc.is_some() && s.tools.ready() && !s.ready;
                        if install && installable && this.backend.busy == Busy::Idle {
                            this.start_prepare(false, cx);
                        }
                    });
                }
                this.attempt(result, cx);
            });
        })
        .detach();
    }

    /// Starts the installation and shows its progress on Home. Each `prep` event
    /// arrives through the channel and redraws the screen; there is no polling. `quick` skips
    /// the exploration.
    pub fn start_prepare(&mut self, quick: bool, cx: &mut Context<Self>) {
        let receiver = match self.backend.prepare(quick) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.refresh(cx);
                return self.attempt(Err(error), cx);
            }
        };
        self.error = None;
        self.notice = None;
        self.prep = Prep::start();
        self.go(Screen::Home, cx);
        screens::prepare::on_start(self, cx);
        cx.spawn(async move |this, cx| {
            while let Ok(message) = receiver.recv().await {
                let finished = matches!(message, crate::prepare::Message::Finished(_));
                let alive = this.update(cx, |this, cx| {
                    screens::prepare::before_message(this);
                    this.prep.apply(message);
                    if finished {
                        this.backend.release();
                        this.refresh(cx);
                    } else {
                        cx.notify();
                    }
                });
                if alive.is_err() || finished {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Stops the running installation; Home goes back to the state before it once the
    /// `prep` thread reports the end.
    pub fn cancel_prepare(&mut self, cx: &mut Context<Self>) {
        if self.backend.busy == Busy::Preparing && !self.prep.cancelling {
            self.prep.cancelling = true;
            self.backend.cancel_prepare();
            cx.notify();
        }
    }

    /// Asks, with the space it frees, and removes what `what` names on the background
    /// executor (#172). Only while nothing runs: an install or the game keeps its files.
    pub fn remove_data(&mut self, what: Removal, cx: &mut Context<Self>) {
        if self.backend.busy != Busy::Idle {
            return self.attempt(
                Err(t(
                    "espere a instalação ou o jogo terminar",
                    "wait for the installation or the game to finish",
                )
                .into()),
                cx,
            );
        }
        self.error = None;
        self.notice = None;
        let root = self.backend.root.clone();
        cx.spawn(async move |this, cx| {
            let (paths, size) = cx
                .background_executor()
                .spawn(async move {
                    let paths = what.paths(&root);
                    let size = crate::data::size(&paths);
                    (paths, size)
                })
                .await;
            if size == 0 {
                let _ = this.update(cx, |this, cx| {
                    this.show_notice(what.nothing(), cx);
                });
                return;
            }
            let freed = crate::data::bytes(size);
            let ok = what.ok();
            if !screens::card::confirm(what.title(), what.question(&freed), ok).await {
                return;
            }
            let idle = this
                .update(cx, |this, _| this.backend.busy == Busy::Idle)
                .unwrap_or(false);
            if !idle {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { crate::data::remove(&paths) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(()) => log::info!("{what:?} removed, {freed} freed"),
                    Err(error) => log::warn!("{what:?} not fully removed: {error}"),
                }
                if result.is_ok() {
                    this.show_notice(what.done(&freed), cx);
                    if matches!(what, Removal::Game | Removal::Everything) {
                        this.prep = Prep::default();
                    }
                    if what == Removal::Everything {
                        this.backend.forget();
                        this.last_exit = None;
                    }
                }
                this.attempt(result, cx);
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Asks, then moves save states to the Trash (#264): they are the player's own, so the
    /// Trash can still give them back. The space is free once the Trash is emptied. Only while
    /// nothing runs: the game may be writing a slot.
    pub fn trash_states(&mut self, files: Vec<crate::data::StateFile>, cx: &mut Context<Self>) {
        if self.backend.busy != Busy::Idle {
            return self.attempt(
                Err(t(
                    "espere a instalação ou o jogo terminar",
                    "wait for the installation or the game to finish",
                )
                .into()),
                cx,
            );
        }
        if files.is_empty() {
            return;
        }
        self.error = None;
        self.notice = None;
        let size = crate::data::bytes(files.iter().map(|file| file.bytes).sum());
        let question = match files.as_slice() {
            [one] => tr!(
                "Mover {} ({size}) para a Lixeira? Esvazie a Lixeira para liberar o espaço.",
                "Move {} ({size}) to the Trash? Empty the Trash to free the space.",
                screens::game::state_label(one)
            ),
            many => tr!(
                "Mover {} save states ({size}) para a Lixeira? Esvazie a Lixeira para liberar o \
                 espaço.",
                "Move {} save states ({size}) to the Trash? Empty the Trash to free the space.",
                many.len()
            ),
        };
        cx.spawn(async move |this, cx| {
            let title = t("Excluir save states", "Delete Save States");
            let ok = t("Mover para a Lixeira", "Move to Trash");
            if !screens::card::confirm(title, question, ok).await {
                return;
            }
            let idle = this
                .update(cx, |this, _| this.backend.busy == Busy::Idle)
                .unwrap_or(false);
            if !idle {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    for path in files.iter().flat_map(|file| &file.paths) {
                        crate::memcard::trash(path)?;
                    }
                    Ok(())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                match &result {
                    Ok(()) => log::info!("save states moved to the Trash, {size}"),
                    Err(error) => log::warn!("save states not moved to the Trash: {error}"),
                }
                if result.is_ok() {
                    this.show_notice(
                        tr!(
                            "Movido para a Lixeira: {size}. Esvazie a Lixeira para liberar o \
                             espaço.",
                            "Moved to the Trash: {size}. Empty the Trash to free the space."
                        ),
                        cx,
                    );
                }
                this.attempt(result, cx);
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Opens the game. With no current sharp fonts it makes them first (seconds, in the
    /// background); if that fails the game opens without them.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        let (iso, out, set) = match self.backend.begin_fonts() {
            Ok(None) => return self.play_game(cx),
            Ok(Some(job)) => job,
            Err(error) => return self.attempt(Err(error), cx),
        };
        let making = cx.background_executor().spawn(async move {
            prep::fonts::generate_from_disc(&iso, &out, set)
                .map(|fonts| fonts.len())
                .map_err(|error| error.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = making.await;
            let _ = this.update(cx, |this, cx| {
                this.backend.release();
                if let Err(error) = result {
                    log::warn!("sharp text not made: {error}");
                    this.show_notice(
                        tr!(
                            "texto nítido não preparado, o jogo abre sem ele: {error}",
                            "sharp text not prepared, the game opens without it: {error}"
                        ),
                        cx,
                    );
                }
                this.play_game(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens `gt4-run` and hides the launcher until the game closes.
    fn play_game(&mut self, cx: &mut Context<Self>) {
        let (child, log) = match self.backend.play() {
            Ok(game) => game,
            Err(error) => {
                // The error may be a stale stamp: Home shows why from the new status.
                self.refresh(cx);
                return self.attempt(Err(error), cx);
            }
        };
        self.error = None;
        self.show_tail = false;
        cx.hide();
        let started = Instant::now();
        let waiting = cx
            .background_executor()
            .spawn(async move { crate::state::wait(child, log, started) });
        cx.spawn(async move |this, cx| {
            let exit = waiting.await;
            let _ = this.update(cx, |this, cx| {
                this.backend.release();
                this.last_exit = Some(exit);
                this.screen = Screen::Home;
                unhide();
                cx.activate(true);
                screens::card::on_game_exit(this, cx);
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// The open dialog, as the overlay's window draws it ([`crate::overlay`]).
    pub fn overlay_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let p = Palette::current(cx);
        let dialog = self.dialog(&p, window, cx);
        div()
            .size_full()
            .text_color(p.text)
            .text_size(px(14.))
            .children(dialog)
    }

    /// The open dialog: the installation's details or What's new.
    fn dialog(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        screens::prepare::render(self, p, window, cx)
            .or_else(|| screens::updates::render(self, p, window, cx))
    }

    fn body(
        &mut self,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match self.screen {
            Screen::Home | Screen::Achievements | Screen::Career => Vec::new(),
            Screen::Settings => screens::settings::render(self, p, window, cx),
        }
    }

    /// Settings' header: the open section (the screen's name is in the breadcrumb above it), under
    /// the toolbar, and the rear photo on the right, which fades into the same grey as the window.
    fn header(&self, p: &Palette) -> gpui::Div {
        let height = HEADER_H;
        let text = div()
            .text_size(px(34.))
            .font_weight(FontWeight::LIGHT)
            .child(self.settings_tab.label());
        // The photo is drawn taller than the header and cropped, so the car fills it: the
        // studio floor above and below the car is empty.
        let photo_h = height * 1.6;
        let photo_w = photo_h * crate::art::REAR_ASPECT;
        div()
            .relative()
            .flex_none()
            .h(px(height))
            .w_full()
            .overflow_hidden()
            .bg(p.bg)
            .child(
                img(crate::art::image(Photo::Rear))
                    .absolute()
                    .top(px(-(photo_h - height) * 0.55))
                    .right(px(-photo_w * 0.08))
                    .w(px(photo_w))
                    .h(px(photo_h))
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                // The text lines up with the panels below: same centred column.
                content_column()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h_full()
                    .justify_end()
                    .pb(px(22.))
                    .child(text),
            )
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        pad::begin_frame();
        let p = Palette::current(cx);
        let error = self.error.clone().map(|error| {
            banner(
                &p,
                Tone::Error,
                "error",
                error,
                cx,
                |this| this.error = None,
                None,
            )
        });
        let notice = self.notice.clone().map(|notice| {
            banner(
                &p,
                Tone::Ok,
                "notice",
                notice,
                cx,
                |this| {
                    this.notice = None;
                    this.notice_hovered = false;
                },
                Some(|this: &mut Launcher, hovered| this.notice_hovered = hovered),
            )
        });
        let banners: Vec<gpui::Stateful<gpui::Div>> = error.into_iter().chain(notice).collect();
        let root = div()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .text_size(px(14.))
            // The mouse takes over from the controller: the focus stops showing.
            .on_mouse_move(cx.listener(|_, _, _, cx| {
                if pad::set_visible(false) {
                    theme::show_focus(false, cx);
                    cx.notify();
                }
            }));
        let drag = div()
            .id("drag")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(DRAG_H))
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            });
        // The installation's details sit over the screen, under the drag strip so the window
        // still moves.
        // In the launcher's own window only when there is no overlay to show it.
        let details = if self.overlay.draws_dialogs() {
            None
        } else {
            self.dialog(&p, window, cx)
        };
        if self.screen == Screen::Home {
            return root
                .relative()
                .child(screens::home::render(self, &p, banners, cx))
                .children(details)
                .child(drag);
        }
        // Over the drag strip, so its button takes clicks; the installation's details cover it.
        let fullscreen = window.is_fullscreen();
        if self.screen == Screen::Achievements {
            let toolbar = if details.is_some() {
                Vec::new()
            } else {
                screens::achievements::toolbar(&p, fullscreen, cx)
            };
            return root
                .relative()
                .child(screens::achievements::page(self, &p, banners, window, cx))
                .children(details)
                .child(drag)
                .children(toolbar);
        }
        if self.screen == Screen::Career {
            let toolbar = if details.is_some() {
                Vec::new()
            } else {
                screens::career::toolbar(&p, fullscreen, cx)
            };
            return root
                .relative()
                .child(screens::career::page(self, &p, banners, window, cx))
                .children(details)
                .child(drag)
                .children(toolbar);
        }
        if screens::settings::sidebar_moving(self) {
            window.request_animation_frame();
        }
        let any_banner = !banners.is_empty();
        // Each panel is a row the scroll can follow the controller's focus to.
        let body: Vec<AnyElement> = self
            .body(&p, window, cx)
            .into_iter()
            .enumerate()
            .map(|(i, panel)| ui::any(pad::reveal(format!("panel-{i}"), panel, cx)))
            .collect();
        let screen_scroll = self.screen_scroll.clone();
        let scroll = screen_scroll.clone();
        let follow = canvas(
            move |_, window, _| pad::follow(&scroll, window),
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        // The banners stay above the scrolling content, so an error shows even when the screen
        // is scrolled down (the end of the Controls table).
        let column = content_column;
        let main = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.header(&p))
            .when(any_banner, |screen| {
                screen.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .child(column().gap(px(8.)).children(banners)),
                )
            })
            .child(
                div()
                    .id("screen")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&screen_scroll)
                    .child(
                        column()
                            .pt(px(14.))
                            .pb(px(32.))
                            .gap(px(14.))
                            .children(body)
                            // Drawn after every panel, so it sees where the focused row is.
                            .child(follow),
                    ),
            );
        let toolbar = if details.is_some() {
            Vec::new()
        } else {
            screens::settings::toolbar(self, &p, fullscreen, cx)
        };
        root.relative()
            .flex()
            .flex_row()
            .child(screens::settings::sidebar(self, &p, cx))
            .child(main)
            .children(details)
            .child(drag)
            .children(toolbar)
    }
}

/// Settings' centred column, shared by the header text and the panels, so they start at the same
/// left edge.
fn content_column() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(CONTENT_MAX_W))
        .mx_auto()
        .px(px(28.))
}

/// How long a notice stays, and how often its timer looks again while the pointer is over it.
const NOTICE_TIME: Duration = Duration::from_secs(6);

/// How long the report waits for the browser to come forward before it opens Finder over it.
const FINDER_AFTER_BROWSER: Duration = Duration::from_millis(1500);
const NOTICE_HOVER_RECHECK: Duration = Duration::from_secs(1);

/// A one-line banner with a × that closes it. A text longer than the line is cut in the
/// middle (a message usually ends in a file name) and shows whole in a tooltip. `hover` hears
/// the pointer entering and leaving.
fn banner(
    p: &Palette,
    tone: Tone,
    id: &'static str,
    text: SharedString,
    cx: &mut Context<Launcher>,
    close: fn(&mut Launcher),
    hover: Option<fn(&mut Launcher, bool)>,
) -> gpui::Stateful<gpui::Div> {
    let tip = text.clone();
    let tip_color = p.text;
    let entity = cx.entity().downgrade();
    ui::note_box(p, tone)
        .my(px(0.))
        .py(px(6.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.))
        .id(SharedString::from(format!("banner-{id}")))
        .on_hover(move |hovered, _, cx| {
            if let Some(hover) = hover {
                let _ = entity.update(cx, |this, _| hover(this, *hovered));
            }
        })
        .child(
            div()
                .id(SharedString::from(format!("banner-{id}-text")))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .child(text)
                .tooltip(move |window, cx| {
                    let tip = tip.clone();
                    Tooltip::element(move |_, _| {
                        div()
                            .max_w(px(560.))
                            .text_size(px(12.))
                            .text_color(tip_color)
                            .child(tip.clone())
                    })
                    .build(window, cx)
                }),
        )
        .child(
            Button::new(SharedString::from(format!("dismiss-{id}")))
                .ghost()
                .compact()
                .accessibility_label(t("Fechar", "Dismiss"))
                .tooltip(t("Fechar", "Dismiss"))
                .rounded(px(6.))
                .child(div().text_size(px(15.)).child("×"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this);
                    cx.notify();
                })),
        )
}

/// What [`Launcher::remove_data`] removes (#172).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    /// The installed game; the player's data stays.
    Game,
    /// The logs, but the running session's.
    Logs,
    /// The whole GT4 folder and the shader cache.
    Everything,
    /// The renderer's old shader archives, but the newest of each kind (#264).
    StaleShaders,
    /// The whole renderer cache (#264).
    Shaders,
}

impl Removal {
    fn paths(self, root: &std::path::Path) -> Vec<PathBuf> {
        match self {
            Removal::Game => crate::data::installed(root),
            Removal::Logs => crate::data::logs(root),
            Removal::Everything => crate::data::everything(root),
            Removal::StaleShaders => crate::data::shader_cache()
                .map(|dir| crate::data::stale_shader_archives(&dir))
                .unwrap_or_default(),
            Removal::Shaders => crate::data::shaders(),
        }
    }

    fn title(self) -> &'static str {
        match self {
            Removal::Game => t("Desinstalar o jogo?", "Uninstall the game?"),
            Removal::Logs => t("Limpar os logs?", "Clear the logs?"),
            Removal::Everything => t("Apagar todos os dados?", "Delete all data?"),
            Removal::StaleShaders => t("Limpar os shaders antigos?", "Clear the old shader files?"),
            Removal::Shaders => t("Limpar o cache de shaders?", "Clear the shader cache?"),
        }
    }

    fn question(self, size: &str) -> String {
        match self {
            Removal::Game => tr!(
                "Apaga o jogo instalado ({size}): o código traduzido, a compilação e o cache \
                 de shaders. O memory card, os save states, as capturas e os ajustes ficam, e \
                 Instalar traz o jogo de volta.",
                "Removes the installed game ({size}): the translated code, the build and the \
                 shader cache. Your memory card, save states, captures and settings stay, and \
                 Install brings the game back."
            ),
            Removal::Logs => tr!(
                "Apaga os logs da instalação e do jogo e os de sessões anteriores ({size}). O \
                 log desta sessão fica.",
                "Removes the installation and game logs and those of earlier sessions \
                 ({size}). This session's log stays."
            ),
            Removal::Everything => tr!(
                "Apaga tudo o que o launcher guarda neste Mac ({size}): o jogo instalado, o \
                 memory card com os seus saves do GT4, os save states, as capturas, os backups, \
                 os ajustes e os logs. Não dá para desfazer. O seu ISO não é apagado.",
                "Removes everything the launcher keeps on this Mac ({size}): the installed \
                 game, the memory card with your GT4 saves, save states, captures, backups, \
                 settings and logs. This cannot be undone. Your ISO is not deleted."
            ),
            Removal::StaleShaders => tr!(
                "Apaga os arquivos de shader de versões anteriores ({size}). O mais recente de \
                 cada tipo, o que o jogo usa agora, fica, então o jogo abre como antes.",
                "Removes the shader files of earlier versions ({size}). The newest of each \
                 kind, the one the game uses now, stays, so the game starts as before."
            ),
            Removal::Shaders => tr!(
                "Apaga todo o cache de shaders ({size}). O próximo início do jogo compila tudo \
                 de novo, o que leva alguns minutos.",
                "Removes the whole shader cache ({size}). The next game start compiles it all \
                 again, which takes a few minutes."
            ),
        }
    }

    fn ok(self) -> &'static str {
        match self {
            Removal::Game => t("Desinstalar", "Uninstall"),
            Removal::Logs => t("Limpar", "Clear"),
            Removal::Everything => t("Apagar tudo", "Delete All"),
            Removal::StaleShaders | Removal::Shaders => t("Limpar", "Clear"),
        }
    }

    fn done(self, size: &str) -> String {
        match self {
            Removal::Game => tr!(
                "Jogo desinstalado; {size} liberados.",
                "Game uninstalled; {size} freed."
            ),
            Removal::Logs => tr!(
                "Logs limpos; {size} liberados.",
                "Logs cleared; {size} freed."
            ),
            Removal::Everything => tr!(
                "Todos os dados apagados; {size} liberados.",
                "All data deleted; {size} freed."
            ),
            Removal::StaleShaders | Removal::Shaders => tr!(
                "Cache de shaders limpo; {size} liberados.",
                "Shader cache cleared; {size} freed."
            ),
        }
    }

    fn nothing(self) -> &'static str {
        match self {
            Removal::Game => t("Não há jogo instalado.", "No game is installed."),
            Removal::Logs => t("Não há logs para limpar.", "No logs to clear."),
            Removal::Everything => t("Não há dados para apagar.", "No data to delete."),
            Removal::StaleShaders => t(
                "Não há shaders antigos para limpar.",
                "No old shader files to clear.",
            ),
            Removal::Shaders => t(
                "O cache de shaders está vazio.",
                "The shader cache is empty.",
            ),
        }
    }
}

/// What a controller event does to the window ([`Launcher::on_pad`]).
enum PadStep {
    /// A key down, as typed.
    Key(&'static str),
    /// A key up: Enter's clicks the focused button.
    KeyUp(&'static str),
    Next,
    Prev,
    Focus(FocusHandle),
    /// After a screen change, so the next move starts from the first item.
    Blur,
}

impl PadStep {
    fn run(self, window: &mut Window, cx: &mut App) {
        match self {
            PadStep::Key(key) => {
                window.dispatch_keystroke(keystroke(key), cx);
            }
            PadStep::KeyUp(key) => {
                let up = KeyUpEvent {
                    keystroke: keystroke(key),
                };
                window.dispatch_event(PlatformInput::KeyUp(up), cx);
            }
            PadStep::Next => window.focus_next(cx),
            PadStep::Prev => window.focus_prev(cx),
            PadStep::Focus(handle) => window.focus(&handle, cx),
            PadStep::Blur => window.blur(cx),
        }
    }
}

/// A menu is open and has the focus: the controller's directions, A and B go to it as keys.
fn in_menu(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains("PopupMenu"))
}

/// A key the controller stands in for.
fn keystroke(key: &'static str) -> Keystroke {
    Keystroke::parse(key).expect("a plain key name parses")
}

/// The launcher, for the app menu actions, which have no window.
pub struct Handle(pub WeakEntity<Launcher>);

impl Global for Handle {}

/// Runs `f` on the launcher, if the window still exists.
pub fn with_launcher(cx: &mut App, f: impl FnOnce(&mut Launcher, &mut Context<Launcher>)) {
    if let Some(handle) = cx.try_global::<Handle>() {
        let launcher = handle.0.clone();
        let _ = launcher.update(cx, f);
    }
}

/// The "Report a Problem" button of the error banners and of Settings.
pub fn report_button(id: &'static str, about: About, cx: &mut Context<Launcher>) -> Button {
    ui::button(id, t("Relatar um problema", "Report a Problem"))
        .on_click(cx.listener(move |this, _, _, cx| this.report(about, cx)))
}

/// The "Export Logs" button of Settings.
pub fn export_logs_button(id: &'static str, cx: &mut Context<Launcher>) -> Button {
    ui::button(id, t("Exportar logs", "Export Logs"))
        .on_click(cx.listener(|this, _, _, cx| this.export_logs(cx)))
}

/// Shows the launcher's windows again after `cx.hide()`, even when macOS
/// refuses the activation request that follows (cooperative activation, 14+).
fn unhide() {
    if let Some(mtm) = objc2::MainThreadMarker::new() {
        objc2_app_kit::NSApplication::sharedApplication(mtm).unhideWithoutActivation();
    }
}
