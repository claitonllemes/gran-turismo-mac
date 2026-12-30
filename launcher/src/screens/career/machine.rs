//! The diary's machine tests: 400 m, 1,000 m, top speed and Las Vegas, the best cars the save keeps of each, and their
//! speed over the run, a line for each car. The save has no more than the results: the lines are the ones the game
//! recorded (`speed_tests.rs`), so a run from before that has none.

use gpui::{Bounds, PathBuilder, Pixels};

use super::*;
use crate::memcard::gt4::TOP_SPEED;

/// The chart's height and the room at its sides for the scales.
const CHART_H: f32 = 260.;
const SCALE_W: f32 = 38.;
/// The most parts a scale has.
const STEPS: usize = 6;

/// A car's best in a machine test.
#[derive(Clone, Debug)]
pub struct Run {
    name: String,
    /// Seconds, or km/h of the top speed.
    value: f32,
    /// The factory engine's most power, in PS, and torque, in kgfm.
    engine: (f32, f32),
    /// The seconds and the km/h of the run; empty for one that was not recorded.
    curve: Vec<(f32, f32)>,
}

/// The best cars of a test in the save.
pub fn runs(save: &Gt4Save, world: &World, recorded: &Runs, test: usize) -> Vec<Run> {
    let best = save.machine_test(test).into_iter();
    let runs = best.filter_map(|(id, value, raw)| {
        let car = world.car(id)?;
        Some(Run {
            name: car.name.clone(),
            value,
            engine: engine(&car.engine),
            curve: recorded
                .get(&(test, id, raw))
                .map_or_else(Vec::new, |speeds| curve(speeds, test, value)),
        })
    });
    runs.collect()
}

/// The seconds and the km/h of a recorded run up to its result: the finish, or the highest speed.
fn curve(speeds: &[f32], test: usize, value: f32) -> Vec<(f32, f32)> {
    let points = speeds.iter().enumerate();
    let points = points.map(|(n, kmh)| (n as f32 / 10., *kmh));
    let end = match test {
        TOP_SPEED => {
            let most = speeds.iter().fold(0f32, |most, kmh| most.max(*kmh));
            points.clone().find(|at| at.1 >= most).map_or(0., |at| at.0)
        }
        _ => value,
    };
    points.take_while(|at| at.0 <= end).collect()
}

/// `number` with `places` decimals, after a comma in Portuguese.
fn decimal(number: f32, places: usize) -> String {
    let text = format!("{number:.places$}");
    match prep::i18n::en() {
        true => text,
        false => text.replace('.', ","),
    }
}

/// `443,6` and `km/h`, or `9,876` and `s`.
fn result(test: usize, value: f32) -> (String, &'static str) {
    match test {
        TOP_SPEED => (decimal(value, 1), "km/h"),
        _ => (decimal(value, 3), "s"),
    }
}

/// The most power (PS) and torque of an engine's rpm and kgfm.
fn engine(points: &[(f32, f32)]) -> (f32, f32) {
    let power = points.iter().map(|(rpm, kgfm)| kgfm * rpm / 716.2);
    (
        power.fold(0., f32::max),
        points.iter().fold(0., |most, at| most.max(at.1)),
    )
}

/// A round step, so that `STEPS` of them at most reach `most`.
fn step(most: f32) -> f32 {
    let least = (most / STEPS as f32).max(0.1);
    let ten = 10f32.powf(least.log10().floor());
    let round = [1., 2., 2.5, 5., 10.].map(|n| n * ten);
    round.into_iter().find(|n| *n >= least).unwrap_or(least)
}

/// The tests to choose from, the chosen one's result and lines, and its cars.
pub fn panels(
    state: &State,
    tests: &[Vec<Run>; 4],
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let first = [TOP_SPEED, 0, 1, 3]
        .into_iter()
        .find(|&n| !tests[n].is_empty());
    let test = state.test.or(first).unwrap_or(0);
    let names = [
        "400 m",
        t("1.000 m", "1,000 m"),
        t("Velocidade máxima", "Top speed"),
        "Las Vegas",
    ];
    let chips = names.into_iter().enumerate().map(|(n, name)| {
        let chip =
            chip(name, n == test, p.panel, p).on_click(cx.listener(move |this, _, _, cx| {
                (this.career.test, this.career.run) = (Some(n), 0);
                cx.notify();
            }));
        ui::pad_focus(chip, p.panel)
    });
    let chips = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(px(6.))
        .px(px(ROW_X - 10.))
        .pb(px(12.))
        .children(chips);
    let runs = &tests[test];
    let Some(run) = runs.get(state.run).or(runs.first()) else {
        let title = t("Nenhum teste aqui ainda", "No test here yet");
        let text = t(
            "Faça um em Power & Speed, no jogo, e salve.",
            "Do one in Power & Speed, in the game, and save.",
        );
        return vec![any(chips), empty(Icon::Speed, title, text, p)];
    };
    let mut rows = vec![headline(test, run, p)];
    if runs.iter().any(|run| run.curve.len() > 1) {
        rows.push(chart(state.run, runs, p));
    }
    if run.curve.is_empty() {
        let text = t(
            "Este teste não tem gráfico: ele é gravado nos testes feitos a partir de agora.",
            "This test has no chart: it is recorded in the tests done from now on.",
        );
        rows.push(any(small(p, text).px(px(22.)).pt(px(10.))));
    }
    rows.push(any(div().h(px(18.))));
    vec![
        any(chips),
        panel("career-test", rows, p, cx),
        cars(state.run, test, runs, p, cx),
    ]
}

/// The result, the largest of the panel, and its car.
fn headline(test: usize, run: &Run, p: &Palette) -> AnyElement {
    let (number, unit) = result(test, run.value);
    any(div()
        .flex()
        .flex_col()
        .px(px(22.))
        .pt(px(14.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(38.))
                        .line_height(px(42.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(number),
                )
                .child(muted(p, unit).text_size(px(15.))),
        )
        .child(div().text_size(px(15.)).child(run.name.clone())))
}

/// The speed over the time, a line for each car; the chosen one's is blue and over the others, in gray.
fn chart(chosen: usize, runs: &[Run], p: &Palette) -> AnyElement {
    let points = || runs.iter().flat_map(|run| &run.curve);
    let top = points().fold(0f32, |most, at| most.max(at.1));
    let end = points().fold(0f32, |most, at| most.max(at.0)).max(0.1);
    let (up, across) = (step(top), step(end));
    let parts = (top / up).ceil().max(1.) as usize;
    let speeds = (0..=parts).map(|n| {
        let kmh = up * n as f32;
        small(p, decimal(kmh, usize::from(kmh.fract() != 0.)))
            .absolute()
            .top(relative(1. - n as f32 / parts as f32))
            .mt(px(-8.))
            .w_full()
            .text_size(px(11.))
            .line_height(px(16.))
    });
    let times = (0..=STEPS).map(|n| across * n as f32);
    let times = times.filter(|time| *time <= end * 0.97).map(|time| {
        let text = decimal(time, usize::from(time.fract() != 0.));
        div()
            .absolute()
            .left(relative(time / end))
            .ml(px(-20.))
            .w(px(40.))
            .text_center()
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(p.muted)
            .child(format!("{text} s"))
    });
    // The chosen one last, so that it is drawn over the others.
    let others = (0..runs.len()).filter(|&n| n != chosen);
    let lines = others.chain([chosen]).filter_map(|n| {
        let curve = &runs.get(n)?.curve;
        (curve.len() > 1).then(|| (n == chosen, curve.clone()))
    });
    let lines: Vec<(bool, Vec<(f32, f32)>)> = lines.collect();
    let (blue, gray) = (p.parts[0], p.muted.opacity(0.35));
    let grid = p.line;
    let plot = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for n in 0..=parts {
                let y = bounds.top() + bounds.size.height * (n as f32 / parts as f32);
                let size = gpui::size(bounds.size.width, px(1.));
                window.paint_quad(gpui::fill(Bounds::new(point(bounds.left(), y), size), grid));
            }
            for (on, curve) in lines {
                let place = |&(time, kmh): &(f32, f32)| -> gpui::Point<Pixels> {
                    point(
                        bounds.left() + bounds.size.width * (time / end),
                        bounds.bottom() - bounds.size.height * (kmh / (up * parts as f32)),
                    )
                };
                let mut line = PathBuilder::stroke(px(if on { 3. } else { 1.5 }));
                line.move_to(place(&curve[0]));
                curve[1..].iter().for_each(|at| line.line_to(place(at)));
                if let Ok(line) = line.build() {
                    window.paint_path(line, if on { blue } else { gray });
                }
            }
        },
    );
    any(div()
        .flex()
        .flex_row()
        .gap(px(4.))
        .px(px(22.))
        .pt(px(22.))
        .child(
            div()
                .relative()
                .flex_none()
                .w(px(SCALE_W))
                .h(px(CHART_H))
                .children(speeds),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(plot.w_full().h(px(CHART_H)))
                .child(div().relative().h(px(16.)).mt(px(8.)).children(times)),
        ))
}

/// The test's cars, each with its factory engine; the chosen one's result and line are above.
fn cars(
    chosen: usize,
    test: usize,
    runs: &[Run],
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let rows = runs.iter().enumerate().map(|(n, run)| {
        let (power, torque) = run.engine;
        let power = ui::thousands(power.round() as u64);
        let engine = tr!(
            "{} cv · {} kgfm",
            "{} PS · {} kgfm",
            power,
            decimal(torque, 1)
        );
        let (number, unit) = result(test, run.value);
        let (on, fill) = (n == chosen, p.panel);
        let row = div()
            .id(("career-run", n))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.))
            .h(px(42.))
            .px(px(ROW_X))
            .rounded(px(10.))
            .cursor_pointer()
            .text_size(px(14.))
            .when(on, |row| row.bg(fill).font_weight(FontWeight::MEDIUM))
            .hover(move |style| style.bg(fill))
            .child(div().flex_1().min_w_0().truncate().child(run.name.clone()))
            .when(run.engine.0 > 0., |row| {
                row.child(small(p, engine).flex_none())
            })
            .child(
                div()
                    .flex_none()
                    .w(px(84.))
                    .text_right()
                    .child(format!("{number} {unit}")),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.career.run = n;
                cx.notify();
            }));
        crate::pad::reveal(format!("career-run-{n}"), ui::pad_focus(row, p.panel), cx)
    });
    let rows: Vec<_> = rows.collect();
    any(div().flex().flex_col().pb(px(14.)).children(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scales_are_round() {
        assert_eq!(step(443.6), 100.);
        assert_eq!(step(8.4), 2.);
        assert_eq!(step(60.), 10.);
        assert_eq!(step(100.), 20.);
    }

    #[test]
    fn an_engine_says_its_most_power_and_torque() {
        let (power, torque) = engine(&[(3581., 30.), (7162., 20.)]);
        assert_eq!((power.round(), torque), (200., 30.));
        assert_eq!(engine(&[]), (0., 0.));
    }

    #[test]
    fn a_line_ends_at_the_result() {
        let speeds = [0., 100., 180., 170., 160.];
        assert_eq!(curve(&speeds, 0, 0.35).len(), 4);
        assert_eq!(curve(&speeds, TOP_SPEED, 180.).last(), Some(&(0.2, 180.)));
        assert!(curve(&[], TOP_SPEED, 180.).is_empty());
    }
}
