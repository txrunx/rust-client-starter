//! Clicks per day, drawn as SVG. Tooltips are plain CSS (see app.css).

use crate::date::Date;
use maud::{html, Markup};

const WIDTH: f64 = 900.0;
const HEIGHT: f64 = 210.0;
const LEFT: f64 = 50.0;
const RIGHT: f64 = 888.0;
const TOP: f64 = 12.0;
const BOTTOM: f64 = 180.0;
const TIP_WIDTH: f64 = 120.0;

/// A friendly even number, so half of it is a whole number of clicks too.
fn top_of_scale(most: u64) -> u64 {
    let unit = 10u64.pow(most.max(1).ilog10());
    [2, 4, 6, 8, 10].iter().map(|n| n * unit).find(|n| *n >= most).unwrap_or(most)
}

pub fn clicks(n: u64) -> String {
    if n == 1 { "1 click".into() } else { format!("{n} clicks") }
}

pub fn draw(days: &[(Date, u64)]) -> Markup {
    let max = top_of_scale(days.iter().map(|(_, n)| *n).max().unwrap_or(0));
    let step = (RIGHT - LEFT) / days.len() as f64;
    let width = (step - 6.0).min(24.0);
    let x = |i: usize| LEFT + step * i as f64;
    let y = |n: u64| BOTTOM - n as f64 / max as f64 * (BOTTOM - TOP);
    // Rounded at the top, flat where it stands on the line.
    let column = |i: usize, n: u64| {
        let (left, top, round) = (x(i) + (step - width) / 2.0, y(n), 4f64.min(BOTTOM - y(n)));
        let (right, down) = (left + width, top + round);
        format!("M{left:.1},{BOTTOM}V{down:.1}Q{left:.1},{top:.1} {:.1},{top:.1}H{:.1}Q{right:.1},{top:.1} {right:.1},{down:.1}V{BOTTOM}Z", left + round, right - round)
    };
    html! {
        div class="chart" {
            svg viewBox={ "0 0 " (WIDTH) " " (HEIGHT) } role="img" aria-label="Clicks per day. The same values are in the table below." {
                @for n in [0, max / 2, max] {
                    line class="grid" x1=(LEFT) x2=(RIGHT) y1=(y(n)) y2=(y(n)) {}
                    text x=(LEFT - 8.0) y=(y(n) + 4.0) text-anchor="end" { (n) }
                }
                @for (i, anchor) in [(0, "start"), (days.len() / 2, "middle"), (days.len() - 1, "end")] {
                    @let at = match anchor { "start" => LEFT, "end" => RIGHT, _ => x(i) + step / 2.0 };
                    text x=(at) y=(HEIGHT - 8.0) text-anchor=(anchor) { (days[i].0) }
                }
                @for (i, (_, n)) in days.iter().enumerate().filter(|(_, (_, n))| *n > 0) { path class="column" d=(column(i, *n)) {} }
                // After all columns, so they never cover the tooltip.
                @for (i, (day, n)) in days.iter().enumerate() {
                    @let tip_x = (x(i) + step).min(RIGHT - TIP_WIDTH);
                    g class="point" {
                        rect class="hit" x=(x(i)) y="0" width=(step) height=(BOTTOM) {}
                        g class="detail" {
                            rect class="tip" x=(tip_x) y=(TOP) width=(TIP_WIDTH) height="46" rx="7" {}
                            text class="value" x=(tip_x + 10.0) y=(TOP + 20.0) { (clicks(*n)) }
                            text x=(tip_x + 10.0) y=(TOP + 37.0) { (day) }
                        }
                    }
                }
            }
        }
        details {
            summary { "Show as a table" }
            table {
                thead { tr { th { "Day" } th class="num" { "Clicks" } } }
                tbody { @for (day, n) in days.iter().rev().filter(|(_, n)| *n > 0) { tr { td { (day) } td class="num" { (n) } } } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_always_has_a_whole_middle() {
        assert_eq!([0, 1, 3, 11, 95, 101].map(top_of_scale), [2, 2, 4, 20, 100, 200]);
    }
}
