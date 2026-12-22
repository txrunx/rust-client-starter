//! Columns of time per hour or day, one colour for each project. Details show on hover, without JavaScript.

use super::sums::{name_of, NOT_SORTED};
use super::*;
use maud::{html, Markup};

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 236.0;
const LEFT: f64 = 52.0;
const RIGHT: f64 = 892.0;
const TOP: f64 = 12.0;
const BOTTOM: f64 = 206.0;
const TIP_WIDTH: f64 = 200.0;
const MOST_IN_TIP: usize = 6;

/// "2 h 5 min", never in days.
pub fn length(ms: u64) -> String {
    let minutes = (ms + 30_000) / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, 0) if ms > 0 => "under 1 min".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn color(projects: &[Project], id: u64) -> String {
    match projects.iter().find(|p| p.id == id).map_or(0, |p| p.color) {
        0 => "c-other".into(),
        n => format!("c{n}"),
    }
}

pub struct Column {
    pub label: String,
    /// Longer, for the box that shows on hover.
    pub title: String,
    pub sums: Vec<(u64, u64)>,
}

/// Hours up to a number that has a whole middle.
fn top_hours(most_ms: u64) -> u64 {
    [2, 4, 8, 12, 16, 24].into_iter().find(|h| h * 3_600_000 >= most_ms).unwrap_or(24)
}

pub fn columns(projects: &[Project], columns: &[Column], is_hours: bool) -> Markup {
    let most = columns.iter().map(|c| c.sums.iter().map(|s| s.1).sum::<u64>()).max().unwrap_or(0);
    let top = if is_hours { 3_600_000 } else { top_hours(most) * 3_600_000 };
    let step = (RIGHT - LEFT) / columns.len().max(1) as f64;
    let width = (step * 0.72).min(34.0);
    let height = |ms: u64| ms as f64 / top as f64 * (BOTTOM - TOP);
    // Labels need about 50 units.
    let every = (50.0 / step).ceil().max(1.0) as usize;
    html! {
        (legend(projects, columns))
        div class="chart" { svg viewBox={ "0 0 " (WIDTH) " " (HEIGHT) } role="img" aria-label="Time in each column. The same sums are in the lists on this page." {
            @for part in [0, 1, 2] {
                @let y = BOTTOM - (BOTTOM - TOP) * f64::from(part) / 2.0;
                line class="grid" x1=(LEFT) x2=(RIGHT) y1=(y) y2=(y) {}
                text x=(LEFT - 8.0) y=(y + 4.0) text-anchor="end" {
                    @if is_hours { (part * 30) " min" } @else { (top * part as u64 / 2 / 3_600_000) " h" }
                }
            }
            @for (i, column) in columns.iter().enumerate() {
                @let x = LEFT + step * i as f64 + (step - width) / 2.0;
                @if i % every == 0 { text x=(format!("{:.1}", x + width / 2.0)) y=(HEIGHT - 10.0) text-anchor="middle" { (column.label) } }
                @let mut below = 0;
                @for (id, ms) in &column.sums {
                    @let (from, tall) = ({ below += ms; BOTTOM - height(below) }, height(*ms));
                    // A thin gap keeps neighbours apart.
                    @let tall = if tall > 4.0 && below > *ms { tall - 2.0 } else { tall };
                    rect class={ "fill " (color(projects, *id)) } x=(format!("{x:.1}")) y=(format!("{from:.1}")) width=(format!("{width:.1}")) height=(format!("{tall:.1}")) rx="1.5" {}
                }
            }
            @for (i, column) in columns.iter().enumerate().filter(|(_, c)| !c.sums.is_empty()) {
                @let x = LEFT + step * i as f64;
                @let tip = if x + step + TIP_WIDTH > RIGHT { x - TIP_WIDTH } else { x + step };
                @let total: u64 = column.sums.iter().map(|s| s.1).sum();
                @let lines = column.sums.len().min(MOST_IN_TIP);
                g class="point" {
                    rect class="hit" x=(format!("{x:.1}")) y="0" width=(format!("{step:.1}")) height=(BOTTOM) {}
                    g class="detail" transform=(format!("translate({tip:.1} {TOP})")) {
                        rect class="tip" width=(TIP_WIDTH) height=(48 + 18 * lines) rx="7" {}
                        text class="value" x="12" y="20" { (length(total)) }
                        text x="12" y="37" { (column.title) }
                        @for (n, (id, ms)) in column.sums.iter().take(lines).enumerate() {
                            rect class={ "fill " (color(projects, *id)) } x="12" y=(45 + 18 * n) width="9" height="9" rx="2" {}
                            text x="27" y=(54 + 18 * n) { (short(name_of(projects, *id))) }
                            text x=(TIP_WIDTH - 10.0) y=(54 + 18 * n) text-anchor="end" { (length(*ms)) }
                        }
                    }
                }
            }
        } }
    }
}

fn short(name: &str) -> String {
    if name.chars().count() <= 15 { return name.to_owned() }
    name.chars().take(14).collect::<String>().trim_end().to_owned() + "…"
}

fn legend(projects: &[Project], columns: &[Column]) -> Markup {
    let has = |id: u64| columns.iter().any(|c| c.sums.iter().any(|s| s.0 == id));
    html! { ul class="legend" {
        @for p in projects.iter().filter(|p| has(p.id)) { li { i class=(color(projects, p.id)) {} (p.name) } }
        @if has(0) { li { i class="c-other" {} (NOT_SORTED) } }
    } }
}

/// One bar per line, compared with the longest one.
pub fn bars(rows: &[(String, String, u64)]) -> Markup {
    let most = rows.iter().map(|r| r.2).max().unwrap_or(0).max(1);
    html! { table class="hbars" { tbody { @for (name, color, ms) in rows { tr {
        th scope="row" { (name) }
        td { svg aria-hidden="true" { g class=(color) {
            svg width=(format!("{:.2}%", *ms as f64 / most as f64 * 100.0)) height="100%" { rect class="fill end" width="100%" height="100%" {} }
        } } }
        td class="num" { (length(*ms)) }
    } } } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_times_stay_in_hours() {
        assert_eq!(length(30 * 3_600_000 + 5 * 60_000), "30 h 5 min");
    }

    #[test]
    fn a_few_seconds_are_not_shown_as_nothing() {
        assert_eq!(length(5_000), "under 1 min");
    }
}
