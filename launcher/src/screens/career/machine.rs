//! The diary's machine tests: 400 m, 1,000 m, top speed and Las Vegas, the best cars the save keeps of each, and their
//! speed over the run, a line for each car. The save has no more than the results: the lines are the ones the game
//! recorded (`speed_tests.rs`), so a run from before that has none.

use gpui::{Bounds, PathBuilder, Pixels};

use super::*;
use crate::memcard::gt4::TOP_SPEED;

/// The chart's height and the room at its sides for the scales.
const CHART_H: f32 = 190.;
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

/// The tests' names, in the save's order.
fn names() -> [&'static str; 4] {
    [
        "400 m",
        t("1.000 m", "1,000 m"),
        t("Velocidade máxima", "Top speed"),
        "Las Vegas",
    ]
}

/// How far a result is from the best one, `+0,937 s` or `-59,2 km/h`; empty for the best.
fn gap(test: usize, value: f32, best: f32) -> String {
    if value == best {
        return String::new();
    }
    let (number, unit) = result(test, (value - best).abs());
    let sign = if value > best { '+' } else { '-' };
    format!("{sign}{number} {unit}")
}

/// The seconds a run took to get to `kmh`, between the two points it passed it.
fn reached(curve: &[(f32, f32)], kmh: f32) -> Option<f32> {
    curve.windows(2).find_map(|two| {
        let [(from, slow), (to, fast)] = [two[0], two[1]];
        let part = (kmh - slow) / (fast - slow);
        (slow < kmh && fast >= kmh).then_some(from + (to - from) * part)
    })
}

/// A card for each test with its best car, to choose one; the chosen test's line of the chosen car over the others; and
/// the test's cars, the best first.
pub fn panels(
    state: &State,
    tests: &[Vec<Run>; 4],
    narrow: bool,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> Vec<AnyElement> {
    let first = [TOP_SPEED, 0, 1, 3]
        .into_iter()
        .find(|&n| !tests[n].is_empty());
    let test = state.test.or(first).unwrap_or(0);
    let cards: Vec<_> = (0..tests.len())
        .map(|n| card(n, n == test, tests[n].first(), p, cx))
        .collect();
    let cards = div()
        .grid()
        .grid_cols(if narrow { 2 } else { 4 })
        .gap(px(8.))
        .pb(px(14.))
        .children(cards);
    let runs = &tests[test];
    let chosen = if state.run < runs.len() { state.run } else { 0 };
    let Some(run) = runs.get(chosen) else {
        let title = t("Nenhum teste aqui ainda", "No test here yet");
        let text = t(
            "Faça um em Power & Speed, no jogo, e salve.",
            "Do one in Power & Speed, in the game, and save.",
        );
        return vec![any(cards), empty(Icon::Speed, title, text, p)];
    };
    let mut rows = vec![headline(test, run, runs[0].value, p)];
    if run.curve.len() > 1 {
        rows.push(chart(chosen, state.over, runs, p));
    } else {
        let text = t(
            "Este teste não tem gráfico: o jogo grava a velocidade nos testes feitos a partir de agora.",
            "This test has no chart: the game records the speed of the tests done from now on.",
        );
        rows.push(any(small(p, text).px(px(22.)).pt(px(10.))));
    }
    rows.push(any(div().h(px(18.))));
    vec![
        any(cards),
        panel("career-test", rows, p, cx),
        cars(chosen, test, runs, p, cx),
    ]
}

/// A test to choose: its name, the best result and the car that did it.
fn card(
    n: usize,
    on: bool,
    best: Option<&Run>,
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let (number, unit) = best.map_or(("–".into(), ""), |run| result(n, run.value));
    let car = best.map_or(t("Nenhum teste", "No test").into(), |run| run.name.clone());
    let (text, fill) = (if on { p.text } else { p.muted }, p.panel);
    let card = div()
        .id(("career-test-card", n))
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(px(14.))
        .px(px(14.))
        .py(px(12.))
        .cursor_pointer()
        .when(on, |card| card.bg(fill))
        .hover(move |style| style.bg(fill))
        .child(small(p, names()[n]).truncate())
        .child(
            div()
                .flex()
                .flex_row()
                .items_baseline()
                .gap(px(4.))
                .pt(px(6.))
                .text_color(text)
                .child(
                    div()
                        .text_size(px(19.))
                        .line_height(px(24.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(number),
                )
                .child(small(p, unit)),
        )
        .child(small(p, car).truncate())
        .on_click(cx.listener(move |this, _, _, cx| {
            let career = &mut this.career;
            (career.test, career.run, career.over) = (Some(n), 0, None);
            cx.notify();
        }));
    let card = ui::pad_focus(card, p.panel);
    any(crate::pad::reveal(format!("career-test-{n}"), card, cx).min_w_0())
}

/// The chosen car: its result, how far it is from the best, and what its line says in numbers.
fn headline(test: usize, run: &Run, best: f32, p: &Palette) -> AnyElement {
    let (number, unit) = result(test, run.value);
    let gap = gap(test, run.value, best);
    let place = match gap.is_empty() {
        true => t("o melhor", "the best").to_string(),
        false => tr!("{gap} do melhor", "{gap} from the best"),
    };
    let times = [100., 200., 300.].map(|kmh| {
        let time = reached(&run.curve, kmh)?;
        let name = tr!("0 a {} km/h", "0 to {} km/h", kmh);
        Some((name, format!("{} s", decimal(time, 1))))
    });
    let finish = run.curve.last().filter(|_| test != TOP_SPEED).map(|at| {
        let name = t("Na chegada", "At the finish").to_string();
        (name, format!("{} km/h", decimal(at.1, 0)))
    });
    // The top speed has the time to 300 km/h, the others the speed at the finish.
    let times = times.into_iter().take(if finish.is_some() { 2 } else { 3 });
    let facts = times.flatten().chain(finish).map(|(name, value)| {
        div()
            .flex()
            .flex_col()
            .child(small(p, name))
            .child(div().text_size(px(15.)).child(value))
    });
    any(div()
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_between()
        .items_end()
        .gap_x(px(24.))
        .gap_y(px(12.))
        .px(px(22.))
        .pt(px(18.))
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(div().w(px(14.)).h(px(3.)).rounded(px(2.)).bg(p.parts[0]))
                        .child(div().text_size(px(15.)).truncate().child(run.name.clone())),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(32.))
                                .line_height(px(38.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(number),
                        )
                        .child(small(p, format!("{unit} · {place}"))),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(20.))
                .pb(px(4.))
                .children(facts),
        ))
}

/// The speed over the time, a line for each car: the chosen one's in blue, the one under the mouse in the list in ink, the
/// others in gray. A dot ends each line where its car finished, or got to its highest speed.
fn chart(chosen: usize, over: Option<usize>, runs: &[Run], p: &Palette) -> AnyElement {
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
    // The chosen one and the one under the mouse last, so that they are drawn over the others.
    let over = over.filter(|&n| n != chosen);
    let others = (0..runs.len()).filter(|&n| n != chosen && Some(n) != over);
    let look = |n| match n {
        n if n == chosen => (3., p.parts[0]),
        n if Some(n) == over => (2., p.text),
        _ => (1.5, p.muted.opacity(0.35)),
    };
    let lines = others.chain([chosen]).chain(over).filter_map(|n| {
        let curve = &runs.get(n)?.curve;
        (curve.len() > 1).then(|| (look(n), curve.clone()))
    });
    let lines: Vec<_> = lines.collect();
    let (grid, card) = (p.line, p.panel);
    let plot = canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for n in 0..=parts {
                let y = bounds.top() + bounds.size.height * (n as f32 / parts as f32);
                let size = gpui::size(bounds.size.width, px(1.));
                window.paint_quad(gpui::fill(Bounds::new(point(bounds.left(), y), size), grid));
            }
            let place = |&(time, kmh): &(f32, f32)| -> gpui::Point<Pixels> {
                point(
                    bounds.left() + bounds.size.width * (time / end),
                    bounds.bottom() - bounds.size.height * (kmh / (up * parts as f32)),
                )
            };
            for ((width, color), curve) in &lines {
                let mut line = PathBuilder::stroke(px(*width));
                line.move_to(place(&curve[0]));
                curve[1..].iter().for_each(|at| line.line_to(place(at)));
                if let Ok(line) = line.build() {
                    window.paint_path(line, *color);
                }
            }
            // Over every line, on the card's white: a line that goes on under a dot does not show through it.
            for ((width, color), curve) in &lines {
                let at = place(&curve[curve.len() - 1]);
                let radius = width / 2. + 1.25;
                for color in [card, *color] {
                    let corner = point(at.x - px(radius), at.y - px(radius));
                    let round = Bounds::new(corner, gpui::size(px(radius * 2.), px(radius * 2.)));
                    window.paint_quad(gpui::fill(round, color).corner_radii(px(radius)));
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

/// The test's cars on lines like the days', the best first: its place, its factory engine, its result and how far it is from
/// the best. A click puts the car above, and the mouse over it shows which line is its.
fn cars(
    chosen: usize,
    test: usize,
    runs: &[Run],
    p: &Palette,
    cx: &mut Context<Launcher>,
) -> AnyElement {
    let best = runs[0].value;
    // When none has a line, the panel above says it once.
    let some = runs.iter().any(|run| !run.curve.is_empty());
    let rows = runs.iter().enumerate().map(|(n, run)| {
        let (power, torque) = run.engine;
        let power = ui::thousands(power.round() as u64);
        let torque = decimal(torque, 1);
        let engine = tr!("{power} cv · {torque} kgfm", "{power} PS · {torque} kgfm");
        let engine = if run.engine.0 > 0. {
            engine
        } else {
            String::new()
        };
        let detail = match (some && run.curve.is_empty(), engine.is_empty()) {
            (false, _) => engine,
            (true, true) => t("sem gráfico", "no chart").to_string(),
            (true, false) => tr!("{engine} · sem gráfico", "{engine} · no chart"),
        };
        let (number, unit) = result(test, run.value);
        let (on, fill) = (n == chosen, p.panel);
        let place = div()
            .flex_none()
            .size(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .bg(if on { p.ink } else { p.line })
            .text_color(if on { gpui::white() } else { p.text })
            .child((n + 1).to_string());
        let gap = gap(test, run.value, best);
        let result = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_end()
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(20.))
                    .child(format!("{number} {unit}")),
            )
            .when(!gap.is_empty(), |text| {
                text.child(small(p, gap).line_height(px(16.)))
            });
        let row = content(place, &run.name, &detail, true, vec![any(result)], p)
            .id(("career-run", n))
            .px(px(ROW_X))
            .rounded(px(14.))
            .cursor_pointer()
            .when(on, |row| row.bg(fill))
            .hover(move |style| style.bg(fill))
            .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                let over = &mut this.career.over;
                match inside {
                    true => *over = Some(n),
                    // The next line may have taken it already.
                    false if *over == Some(n) => *over = None,
                    false => return,
                }
                cx.notify();
            }))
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
    fn a_line_says_when_it_got_to_a_speed() {
        let curve = [(0., 0.), (1., 80.), (2., 120.), (3., 118.)];
        assert_eq!(reached(&curve, 100.), Some(1.5));
        assert_eq!(reached(&curve, 120.), Some(2.));
        assert_eq!(reached(&curve, 200.), None);
        assert_eq!(gap(0, 9.5, 9.5), "");
        assert!(gap(0, 9.75, 9.5).starts_with('+'));
        assert!(gap(TOP_SPEED, 300., 400.).starts_with('-'));
    }

    #[test]
    fn a_line_ends_at_the_result() {
        let speeds = [0., 100., 180., 170., 160.];
        assert_eq!(curve(&speeds, 0, 0.35).len(), 4);
        assert_eq!(curve(&speeds, TOP_SPEED, 180.).last(), Some(&(0.2, 180.)));
        assert!(curve(&[], TOP_SPEED, 180.).is_empty());
    }
}
