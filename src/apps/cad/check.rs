//! What a 3D printer will make of a part: does it fit, what is too thin, what hangs in the air, and what it costs.

use super::shape::{facing, short, Point, Solid};
use crate::config::Cad;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood { Good, Look, Bad }

#[derive(Debug, Clone, PartialEq)]
pub struct Note { pub mood: Mood, pub text: String }

/// What it takes to print one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cost { pub grams: f64, pub hours: f64, pub price: f64 }

/// The outside and the closed walls are solid, and inside only a part of the room is filled.
pub fn cost(solid: &Solid, density: f64, per_kilo: f64, filled: f64, rules: &Cad) -> Cost {
    const SKIN: f64 = 1.2;
    let area: f64 = solid.sides.iter().map(|s| facing(&solid.points, s).1).sum();
    let skin = (area * SKIN).min(solid.volume);
    let used = skin + (solid.volume - skin) * (filled / 100.0).clamp(0.0, 1.0);
    let (grams, hours) = (used * density / 1000.0, used / rules.speed / 3600.0);
    Cost { grams, hours, price: rules.start_price + grams / 1000.0 * per_kilo + hours * rules.hour_price }
}

/// Square millimetres that look down with nothing below, when this direction is up. What lies on the plate doesn't count.
fn hanging(solid: &Solid, up: Point) -> f64 {
    let high = |p: Point| super::shape::dot(p, up);
    let ground = solid.sides.iter().flatten().map(|n| high(solid.points[*n as usize])).fold(f64::MAX, f64::min);
    solid.sides.iter().map(|s| (s, facing(&solid.points, s))).filter(|(s, (n, _))| super::shape::dot(*n, up) < -0.72 && s.iter().any(|p| high(solid.points[*p as usize]) > ground + 0.3)).map(|(_, (_, area))| area).sum()
}

const TURNS: [(Point, &str); 5] = [([0.0, 0.0, -1.0], "upside down"), ([0.0, -1.0, 0.0], "on its back"), ([0.0, 1.0, 0.0], "on its front"), ([1.0, 0.0, 0.0], "on its left side"), ([-1.0, 0.0, 0.0], "on its right side")];

pub fn notes(solid: &Solid, rules: &Cad) -> Vec<Note> {
    let note = |mood, text: String| Note { mood, text };
    let mut out = Vec::new();
    let mut size = solid.size();
    let mut bed = rules.bed;
    size.sort_by(f64::total_cmp);
    bed.sort_by(f64::total_cmp);
    let printer = format!("{} × {} × {} mm", short(rules.bed[0]), short(rules.bed[1]), short(rules.bed[2]));
    out.push(if (0..3).all(|k| size[k] <= bed[k]) { note(Mood::Good, format!("Fits into the printer ({printer})")) } else { note(Mood::Bad, format!("Too large for the printer ({printer}). Make it in two pieces")) });
    if solid.pieces > 1 { out.push(note(Mood::Bad, format!("These are {} loose pieces that don't touch each other", solid.pieces))); }
    match solid.thin {
        // Round walls are a little thinner between their corners.
        Some((thick, at)) if thick < rules.thinnest_wall * 0.97 => out.push(note(if thick < rules.thinnest_wall / 2.0 { Mood::Bad } else { Mood::Look }, format!("A wall is only {} mm thick, near x {}, y {}, z {}. {} mm or more is safe", short(thick), short(at[0]), short(at[1]), short(at[2]), short(rules.thinnest_wall)))),
        Some((thick, _)) => out.push(note(Mood::Good, format!("No thin walls found. The thinnest is {} mm", short(thick)))),
        None => {}
    }
    let hangs = hanging(solid, [0.0, 0.0, 1.0]);
    let best = TURNS.iter().map(|(up, name)| (hanging(solid, *up), *name)).min_by(|a, b| a.0.total_cmp(&b.0));
    // The upper side of a screw hole hangs in the air too, but so little that printers cope.
    if hangs < 50.0 { out.push(note(Mood::Good, "Prints as it stands, without supports".into())); } else {
        let better = best.filter(|b| b.0 < hangs * 0.5).map_or(String::new(), |b| format!(". Lay it {}, and {}", b.1, if b.0 < 50.0 { "it needs none".into() } else { format!("only {} cm² need them", short(b.0 / 100.0)) }));
        out.push(note(Mood::Look, format!("{} cm² hang in the air and need supports{better}", short((hangs / 100.0).max(0.1)))));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::cad::shape::{build, tests::{block, step}, Kind, Step};

    fn found(steps: &[Step], part: &str) -> Mood { notes(&build(&[], steps).unwrap(), &Cad::default()).into_iter().find(|n| n.text.contains(part)).unwrap_or_else(|| panic!("nothing about {part}")).mood }

    #[test]
    fn a_long_part_doesnt_fit() { assert_eq!(found(&[block("400", "20", "5")], "Too large"), Mood::Bad); }

    #[test]
    fn a_thin_wall_is_told() { assert_eq!(found(&[block("40", "20", "0.4")], "0.4 mm thick"), Mood::Bad); }

    #[test]
    fn a_block_needs_no_supports() { assert_eq!(found(&[block("40", "20", "5")], "without supports"), Mood::Good); }

    #[test]
    fn a_table_is_better_upside_down() { assert_eq!(found(&[block("5", "5", "20"), Step { z: "20".into(), ..block("40", "40", "3") }], "upside down, and it needs none"), Mood::Look); }

    #[test]
    fn loose_pieces_are_told() { assert_eq!(found(&[block("4", "4", "4"), Step { x: "20".into(), ..block("4", "4", "4") }], "2 loose pieces"), Mood::Bad); }

    #[test]
    fn a_full_block_weighs_what_it_should() { let s = build(&[], &[block("10", "10", "10")]).unwrap(); assert!((cost(&s, 1.24, 20.0, 100.0, &Cad::default()).grams - 1.24).abs() < 1e-9); }

    #[test]
    fn less_filling_is_lighter() { let s = build(&[], &[step(Kind::Ball, false, &[("across", "60")])]).unwrap(); let g = |f| cost(&s, 1.24, 20.0, f, &Cad::default()).grams; assert!(g(20.0) < g(100.0) * 0.5); }
}
