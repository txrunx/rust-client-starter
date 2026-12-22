//! Draws charts as SVG. Tooltips are plain CSS (see app.css).

use super::calc::{Answer, Row, Shape, OTHER};
use maud::{html, Markup};

const HEIGHT: f64 = 250.0;
const TOP: f64 = 14.0;
const BOTTOM: f64 = 218.0;
const MOST_ROWS_SHOWN: usize = 400;
/// About as wide as one letter on the axis, and in a tooltip.
const LETTER: f64 = 7.2;

/// "$1,234.50", "12.5%" or "1,234 kg". Money always has its cents.
pub fn number(n: f64, unit: &str) -> String {
    let money = crate::money::decimals(unit).or(matches!(unit, "$" | "US$" | "€" | "£" | "₹").then_some(2)).or((unit == "¥").then_some(0));
    with_decimals(n, unit, money.unwrap_or(2), money.is_none())
}

/// Shorter, for the large figure on a tile: no cents from 1,000.
pub fn figure(n: f64, unit: &str) -> String {
    match n.abs() {
        1e7.. => format_with_unit(&shortened(n), n < 0.0, unit),
        1e3.. => with_decimals(n, unit, 0, false),
        _ => number(n, unit),
    }
}

fn with_decimals(n: f64, unit: &str, decimals: u32, trim: bool) -> String {
    // The largest number whose cents are still exact.
    let whole = (n.abs() * 10f64.powi(decimals as i32)).round().min(9e15) as i64;
    let digits = crate::money::plain(whole, decimals);
    let (before, after) = digits.split_at(digits.find('.').unwrap_or(digits.len()));
    let is_indian = matches!(unit, "₹" | "INR" | "Rs" | "Rs.");
    let mut text = String::new();
    for (i, digit) in before.chars().enumerate() {
        let left = before.len() - i;
        if i > 0 && if is_indian { left == 3 || (left > 3 && left % 2 == 1) } else { left % 3 == 0 } { text.push(','); }
        text.push(digit);
    }
    text += if trim { after.trim_end_matches('0').trim_end_matches('.') } else { after };
    format_with_unit(&text, n < 0.0 && whole != 0, unit)
}

fn format_with_unit(digits: &str, below: bool, unit: &str) -> String {
    let sign = if below { "−" } else { "" };
    match unit {
        "" => format!("{sign}{digits}"),
        "$" | "US$" | "€" | "£" | "¥" | "₹" => format!("{sign}{unit}{digits}"),
        "%" => format!("{sign}{digits}%"),
        _ => format!("{sign}{digits} {unit}"),
    }
}

/// "12.9K"
fn shortened(n: f64) -> String {
    let (size, letter) = match n.abs() { 1e9.. => (1e9, "B"), 1e6.. => (1e6, "M"), 1e3.. => (1e3, "K"), _ => (1.0, "") };
    let text = format!("{:.1}", n.abs() / size);
    format!("{}{letter}", text.trim_end_matches(".0"))
}

/// Clean numbers from below the lowest to above the highest value.
fn ticks(low: f64, high: f64) -> Vec<f64> {
    let span = if high > low { high - low } else { 1.0 };
    let unit = 10f64.powf((span / 4.0).log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|n| n * unit).find(|s| span / s <= 4.001).unwrap_or(unit * 10.0);
    // Counted in steps, so 0.1 + 0.2 stays 0.3.
    ((low / step + 1e-9).floor() as i64..=(high / step - 1e-9).ceil() as i64).map(|n| n as f64 * step).collect()
}

fn tick_text(n: f64, ticks: &[f64], unit: &str) -> String {
    let most = ticks.iter().fold(0f64, |m, t| m.max(t.abs()));
    let unit = if unit.chars().count() < 3 { unit } else { "" };
    if most >= 10_000.0 { format_with_unit(&shortened(n), n < 0.0, unit) } else { with_decimals(n, unit, 3, true) }
}

/// Which colour a series has. It never depends on what else is shown.
fn color(answer: &Answer, series: usize) -> String {
    if answer.series.is_empty() { "c0".into() } else if series == 7 && answer.series[series] == OTHER { "c-other".into() } else { format!("c{}", series + 1) }
}

fn name(answer: &Answer, series: usize) -> &str {
    answer.series.get(series).map_or("", String::as_str)
}

fn total(row: &Row) -> f64 {
    row.values.iter().flatten().sum()
}

fn legend(answer: &Answer, shape: Shape) -> Markup {
    html! { @if answer.series.len() > 1 {
        ul class="legend" { @for (i, name) in answer.series.iter().enumerate() {
            li { i class={ @if shape == Shape::Lines { "stroke " } (color(answer, i)) } {} (name) }
        } }
    } }
}

/// `is_wide` is a chart over the whole width of the page.
pub fn chart(answer: &Answer, shape: Shape, title: &str, is_wide: bool) -> Markup {
    if answer.rows.is_empty() {
        return html! { p class="muted" { "There is nothing to show for these days." } };
    }
    html! {
        @if shape != Shape::List { (legend(answer, shape)) }
        @match shape {
            Shape::Number => { p class="figure" { @match answer.rows[0].values[0] { Some(n) => (figure(n, &answer.unit)), None => "–" } } }
            Shape::List => { div class="scroll tall" { (table(answer)) } }
            Shape::Bars if !answer.is_time => { (bars(answer)) @if answer.series.len() > 1 { (as_table(answer)) } }
            _ => { (over_time(answer, shape, title, is_wide)) (as_table(answer)) }
        }
    }
}

fn as_table(answer: &Answer) -> Markup {
    html! { details class="screen-only" { summary { "Show as a table" } div class="scroll tall" { (table(answer)) } } }
}

fn table(answer: &Answer) -> Markup {
    let show = |n: Option<f64>| n.map_or_else(|| "–".into(), |n| number(n, &answer.unit));
    let sums = answer.adds_up && answer.series.len() > 1;
    let rows: Vec<&Row> = if answer.is_time { answer.rows.iter().rev().collect() } else { answer.rows.iter().collect() };
    html! { table {
        @if !answer.series.is_empty() { thead { tr { th { span class="unseen" { "Name" } } @for s in &answer.series { th class="num" { (s) } } @if sums { th class="num" { "Total" } } } } }
        tbody {
            @for row in rows.iter().take(MOST_ROWS_SHOWN) { tr {
                td { (row.label) }
                @for value in &row.values { td class="num" { (show(*value)) } }
                @if sums { td class="num" { b { (show(Some(total(row)))) } } }
            } }
            @if answer.adds_up && rows.len() > 1 { tr class="sum" {
                td { b { "Total" } }
                @for i in 0..answer.series.len().max(1) { td class="num" { b { (show(Some(rows.iter().filter_map(|r| r.values[i]).sum()))) } } }
                @if sums { td class="num" { b { (show(Some(rows.iter().map(|r| total(r)).sum()))) } } }
            } }
        }
    } }
}

/// Lying bars, one for each name. The numbers stand next to them, so this is a table too.
fn bars(answer: &Answer) -> Markup {
    // Where the parts of a row begin and end. Parts below zero go to the left.
    let parts = |row: &Row| {
        let (mut left, mut right) = (0.0, 0.0);
        row.values.iter().enumerate().filter_map(|(i, v)| v.filter(|v| *v != 0.0).map(|v| (i, v))).map(|(i, v)| {
            let edge = if v < 0.0 { &mut left } else { &mut right };
            let from = *edge;
            *edge += v;
            (i, v, from, *edge)
        }).collect::<Vec<_>>()
    };
    let ends = || answer.rows.iter().flat_map(&parts).flat_map(|p| [p.2, p.3]);
    let (low, high) = (ends().fold(0.0, f64::min), ends().fold(0.0, f64::max));
    let at = |n: f64| if high > low { (n - low) / (high - low) * 100.0 } else { 0.0 };
    let percent = |n: f64| format!("{n:.3}%");
    html! { table class="hbars" { tbody { @for row in &answer.rows {
        @let parts = parts(row);
        tr {
            th scope="row" { (row.label) }
            td { svg aria-hidden="true" {
                @for (n, (series, value, from, to)) in parts.iter().enumerate() {
                    @let (x, width) = (at(from.min(*to)), at(from.max(*to)) - at(from.min(*to)));
                    @let is_end = !parts[n + 1..].iter().any(|p| (p.1 < 0.0) == (*value < 0.0));
                    g class=(color(answer, *series)) {
                        title { @if !answer.series.is_empty() { (name(answer, *series)) ": " } (number(*value, &answer.unit)) }
                        // Only the far end is round: the other one is drawn past the edge.
                        svg x=(percent(x)) width=(percent(width)) height="100%" { rect class={ "fill" @if is_end { " end" @if *value < 0.0 { " below" } } } width="100%" height="100%" {} }
                    }
                    @if !is_end { rect class="gap-line" x=(percent(at(*to))) width="2" height="100%" {} }
                }
                @if low < 0.0 { rect class="zero" x=(percent(at(0.0))) width="1" height="100%" {} }
            } }
            td class="num" { @match (answer.series.len(), row.values.first()) {
                (0, Some(value)) => (value.map_or_else(|| "–".into(), |n| number(n, &answer.unit))),
                _ => (number(total(row), &answer.unit)),
            } }
        }
    } } } }
}

fn over_time(answer: &Answer, shape: Shape, title: &str, is_wide: bool) -> Markup {
    let (rows, stacks) = (&answer.rows, shape == Shape::Bars);
    let ends: Vec<f64> = if stacks {
        let side = |row: &Row, below: bool| row.values.iter().flatten().filter(|v| (**v < 0.0) == below).sum::<f64>();
        rows.iter().flat_map(|r| [side(r, true), side(r, false)]).collect()
    } else {
        rows.iter().flat_map(|r| r.values.iter().flatten().copied()).collect()
    };
    let (mut low, mut high) = (ends.iter().copied().fold(f64::MAX, f64::min), ends.iter().copied().fold(f64::MIN, f64::max));
    if ends.is_empty() { (low, high) = (0.0, 1.0); }
    // Lines that stay far from zero are shown closer. Bars always start at zero.
    if stacks || low < high * 0.7 || low == high { (low, high) = (low.min(0.0), high.max(0.0)); }
    let ticks = ticks(low, high);
    let (floor, ceiling) = (ticks[0], ticks[ticks.len() - 1]);
    let texts: Vec<String> = ticks.iter().map(|t| tick_text(*t, &ticks, &answer.unit)).collect();
    let longest = |texts: &mut dyn Iterator<Item = usize>| texts.max().unwrap_or(0) as f64 * LETTER;

    let width = if is_wide { 780.0 } else { 440.0 };
    let left = longest(&mut texts.iter().map(|t| t.chars().count())) + 14.0;
    let right = width - 10.0;
    let step = (right - left) / rows.len() as f64;
    let x = |i: usize| left + step * (i as f64 + 0.5);
    let y = |n: f64| BOTTOM - (n - floor) / (ceiling - floor) * (BOTTOM - TOP);
    // As many names as fit, evenly, so the last one is there when the count allows it.
    let fits = ((right - left) / (longest(&mut rows.iter().map(|r| r.short.chars().count())) + 18.0)).floor().max(1.0) as usize;
    let every = rows.len().div_ceil(fits);
    let series = answer.series.len().max(1);

    // The pieces between two neighbours. Those that lead to an unfinished period are drawn apart.
    let line = |s: usize, part: bool| {
        let mut path = String::new();
        let mut on = false;
        for (i, pair) in rows.windows(2).enumerate() {
            let (true, Some(from), Some(to)) = ((pair[0].part || pair[1].part) == part, pair[0].values[s], pair[1].values[s]) else { on = false; continue };
            if !on { path += &format!("M{:.1},{:.1}", x(i), y(from)); }
            path += &format!("L{:.1},{:.1}", x(i + 1), y(to));
            on = true;
        }
        path
    };
    // A value without neighbours has no line, so it needs a dot to be seen.
    let alone = |s: usize, i: usize| (i == 0 || rows[i - 1].values[s].is_none()) && rows.get(i + 1).is_none_or(|r| r.values[s].is_none());
    let tip = |row: &Row| {
        let mut lines: Vec<(Option<usize>, String, &str)> = row.values.iter().enumerate().filter_map(|(s, v)| v.map(|v| (s, v)))
            .filter(|(_, v)| series == 1 || !answer.adds_up || *v != 0.0).map(|(s, v)| ((series > 1).then_some(s), number(v, &answer.unit), name(answer, s))).collect();
        if lines.is_empty() { lines.push((None, "–".into(), "")); }
        if stacks && lines.len() > 1 { lines.push((None, number(total(row), &answer.unit), "Total")); }
        lines
    };
    html! {
    div class={ "chart " @if is_wide { "wide-chart" } @else { "half-chart" } } {
        svg viewBox={ "0 0 " (width) " " (HEIGHT) } role="img" aria-label={ (title) ". The same numbers are in the table below." } {
            @for (tick, text) in ticks.iter().zip(&texts) {
                line class=(if *tick == 0.0 && floor < 0.0 { "zero" } else { "grid" }) x1=(left) x2=(right) y1=(format!("{:.1}", y(*tick))) y2=(format!("{:.1}", y(*tick))) {}
                text x=(left - 8.0) y=(format!("{:.1}", y(*tick) + 4.0)) text-anchor="end" { (text) }
            }
            @for (i, row) in rows.iter().enumerate().filter(|(i, _)| (rows.len() - 1 - i) % every == 0) {
                @let half = row.short.chars().count() as f64 * LETTER / 2.0;
                text x=(format!("{:.1}", x(i).clamp(left.min(half), right - half))) y=(HEIGHT - 10.0) text-anchor="middle" { (row.short) }
            }
            @if stacks { @for (i, row) in rows.iter().enumerate() { (column(answer, row, x(i), (step - 4.0).clamp(1.0, 24.0), &y)) } }
            @else { @for s in 0..series { g class=(color(answer, s)) {
                path class="stroke" d=(line(s, false)) {}
                @if rows.iter().any(|r| r.part) { path class="stroke part" d=(line(s, true)) {} }
                @for (i, n) in rows.iter().enumerate().filter_map(|(i, r)| r.values[s].map(|n| (i, n))) {
                    @if alone(s, i) || i + 1 == rows.len() { circle class="mark" cx=(format!("{:.1}", x(i))) cy=(format!("{:.1}", y(n))) r="4" {} }
                }
            } } }
            // After everything else, so nothing covers the tooltip.
            @for (i, row) in rows.iter().enumerate() {
                @let lines = tip(row);
                @let wide = lines.iter().map(|l| l.1.chars().count() + l.2.chars().count() + 3).chain([row.label.chars().count()]).max().unwrap_or(0) as f64 * LETTER + 24.0;
                @let wide = wide.min(width - 20.0);
                @let tip_x = if x(i) + 12.0 + wide <= width { x(i) + 12.0 } else { (x(i) - 12.0 - wide).max(4.0) };
                g class="point" {
                    rect class="hit" x=(format!("{:.1}", x(i) - step / 2.0)) y="0" width=(format!("{step:.1}")) height=(BOTTOM) {}
                    g class="detail" {
                        @if !stacks {
                            line class="hair" x1=(format!("{:.1}", x(i))) x2=(format!("{:.1}", x(i))) y1=(TOP) y2=(BOTTOM) {}
                            @for (s, n) in row.values.iter().enumerate().filter_map(|(s, v)| v.map(|v| (s, v))) { circle class={ "mark " (color(answer, s)) } cx=(format!("{:.1}", x(i))) cy=(format!("{:.1}", y(n))) r="4" {} }
                        }
                        rect class="tip" x=(format!("{tip_x:.1}")) y="4" width=(format!("{wide:.1}")) height=(27.0 + 18.0 * lines.len() as f64) rx="7" {}
                        text x=(format!("{:.1}", tip_x + 10.0)) y="21" { (row.label) }
                        @for (n, (s, value, name)) in lines.iter().enumerate() {
                            @let line_y = 39.0 + 18.0 * n as f64;
                            @if let Some(s) = s { rect class={ "fill " (color(answer, *s)) } x=(format!("{:.1}", tip_x + 10.0)) y=(line_y - 5.0) width="8" height="3" {} }
                            text x=(format!("{:.1}", tip_x + if s.is_some() { 24.0 } else { 10.0 })) y=(line_y) { tspan class="strong" { (value) } @if !name.is_empty() { "  " (name) } }
                        }
                    }
                }
            }
        }
    }
    @if rows.iter().any(|r| r.part) { p class="muted small" { @if stacks { "Pale: " } @else { "Dashed: " } "not a whole period." } }
    }
}

/// One standing bar, or one stack. Rounded at the far end, flat where it stands.
fn column(answer: &Answer, row: &Row, middle: f64, width: f64, y: &impl Fn(f64) -> f64) -> Markup {
    let (mut up, mut down) = (0.0, 0.0);
    let values: Vec<(usize, f64)> = row.values.iter().enumerate().filter_map(|(s, v)| v.filter(|v| *v != 0.0).map(|v| (s, v))).collect();
    let (left, right) = (middle - width / 2.0, middle + width / 2.0);
    html! { @for (n, (s, value)) in values.iter().enumerate() {
        @let is_end = !values[n + 1..].iter().any(|v| (v.1 < 0.0) == (*value < 0.0));
        @let edge = if *value < 0.0 { &mut down } else { &mut up };
        @let from = y(*edge);
        @let _ = *edge += value;
        @let to = y(*edge);
        // Two pixels between the parts, unless a part is hardly taller than that.
        @let to = if is_end || (from - to).abs() < 4.0 { to } else { to + if *value < 0.0 { -2.0 } else { 2.0 } };
        @let round = if is_end { 4f64.min((from - to).abs()).min(width / 2.0) } else { 0.0 };
        @let bend = to + if *value < 0.0 { -round } else { round };
        path class={ "fill " @if row.part { "part " } (color(answer, *s)) } d=(format!("M{left:.1},{from:.1}V{bend:.1}Q{left:.1},{to:.1} {:.1},{to:.1}H{:.1}Q{right:.1},{to:.1} {right:.1},{bend:.1}V{from:.1}Z", left + round, right - round)) {}
    } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_shown_with_their_unit() {
        assert_eq!([number(-1234.5, "$"), number(12.5, "%"), number(1234.0, "kg"), number(123_456.0, "₹")], ["−$1,234.50", "12.5%", "1,234 kg", "₹1,23,456.00"]);
    }

    #[test]
    fn large_figures_are_shortened() {
        assert_eq!([figure(12_900_000.0, "€"), figure(128_430.4, "$")], ["€12.9M", "$128,430"]);
    }

    #[test]
    fn the_axis_has_clean_numbers() {
        assert_eq!((ticks(0.0, 87.0), ticks(-3.0, 9.0)), (vec![0.0, 25.0, 50.0, 75.0, 100.0], vec![-5.0, 0.0, 5.0, 10.0]));
    }
}
