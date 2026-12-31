//! Text along circles and other curves.
//!
//! In a file every letter of such a text stands alone, at its own angle. Here they become phrases again, so that a name
//! on a stamp can be found and hidden like any other.

use crate::blocks::Path;
use crate::pdf::{Loose, Rect, ahead};

/// Letters that follow one another along a curve.
#[derive(Debug, Clone)]
pub(crate) struct Chain {
    /// Their numbers in the list that was given, in reading order.
    pub letters: Vec<usize>,
    /// The phrase with its spaces.
    pub text: String,
    /// The circle under it: the square around it and where the text begins and ends. `None` for a spiral.
    /// The beginning is from 0 to 360 degrees.
    pub circle: Option<(Rect, Path)>,
}

const LEAST_LETTERS: usize = 4;
/// Degrees. Letters that together turn less than this stand in a straight line.
const LEAST_BEND: f32 = 5.0;
/// Degrees between two neighbours: a smaller turn is only rounding.
const LEAST_TURN: f32 = 0.06;
/// From one letter to the next on a small badge, with a space between them.
const MOST_TURN: f32 = 60.0;
/// The widest space between two letters of one phrase, in sizes of the letter.
const WIDEST: f32 = 1.6;
/// Degrees. A phrase that goes further around stands on a full circle.
const FULL: f32 = 300.0;

/// Chains of four letters and more. A straight line, however slanted, is not a chain.
pub(crate) fn chains(letters: &[Loose]) -> Vec<Chain> {
    let steps: Vec<Option<Step>> = letters.windows(2).map(|w| step(&w[0], &w[1])).collect();
    let mut out = Vec::new();
    let mut from = 0;
    while from < steps.len() {
        let mut rates: Vec<f32> = Vec::new();
        let mut bend = 0.0;
        for s in steps[from..].iter().map_while(Option::as_ref) {
            // The letters before tell how much the line bends here. A narrow letter turns less than a wide one, and the
            // bend of a spiral changes slowly.
            let near = &rates[rates.len().saturating_sub(9)..];
            let usual = middle(near).unwrap_or(s.rate);
            if s.turn.abs() < LEAST_TURN || s.rate / usual < 0.2 || s.rate / usual > 5.0 {
                break;
            }
            rates.push(s.rate);
            bend += s.turn;
        }
        let end = from + rates.len();
        if rates.len() + 1 < LEAST_LETTERS || bend.abs() < LEAST_BEND {
            from += 1;
            continue;
        }
        let own = &letters[from..=end];
        out.push(Chain {
            letters: (from..=end).collect(),
            text: phrase(own, &steps[from..end]),
            circle: circle(own, bend),
        });
        from = end + 1;
    }
    out
}

/// From one letter to the next.
struct Step {
    /// Degrees clockwise.
    turn: f32,
    /// The turn for one point of the way.
    rate: f32,
    /// Empty place between the letters along the curve.
    room: f32,
}

/// `None` when the second letter does not go on where the first one ends.
fn step(a: &Loose, b: &Loose) -> Option<Step> {
    let size = a.style.size.max(0.1);
    if (b.style.size / size - 1.0).abs() > 0.15 {
        return None;
    }
    let turn = around(b.angle - a.angle);
    let (p, q) = (ahead(a, a.width / 2.0), ahead(b, b.width / 2.0));
    let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
    let (sin, cos) = (a.angle + turn / 2.0).to_radians().sin_cos();
    let (along, off) = (dx * cos + dy * sin, (dy * cos - dx * sin).abs());
    // An arc is a little longer than the straight way between its ends.
    let half = (turn / 2.0).to_radians().abs();
    let way = along * if half > 0.001 { half / half.sin() } else { 1.0 };
    let room = way - a.width.midpoint(b.width);
    let follows =
        turn.abs() <= MOST_TURN && way > 0.0 && off < 0.3 * size && (-0.5 * size..WIDEST * size).contains(&room);
    follows.then(|| Step { turn, rate: turn / way.max(0.2 * size), room })
}

/// Degrees over -180 and up to 180.
fn around(angle: f32) -> f32 {
    let a = angle.rem_euclid(360.0);
    if a > 180.0 { a - 360.0 } else { a }
}

fn middle(values: &[f32]) -> Option<f32> {
    let mut v = values.to_vec();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).copied()
}

/// The letters with spaces where the room between them is wider than usual for this phrase.
fn phrase(letters: &[Loose], steps: &[Option<Step>]) -> String {
    let rooms: Vec<f32> = steps.iter().map(|s| s.as_ref().map_or(0.0, |s| s.room)).collect();
    let mut sorted = rooms.clone();
    sorted.sort_by(f32::total_cmp);
    let usual = sorted.get(sorted.len() / 4).copied().unwrap_or(0.0);
    let mut out = String::new();
    for (n, l) in letters.iter().enumerate() {
        if let Some(room) = n.checked_sub(1).and_then(|n| rooms.get(n)) {
            // A mark in the file alone is not enough: PDFium puts one between any two letters that stand apart.
            let wanted = if l.gap { 0.08 } else { 0.15 };
            if room - usual > wanted * l.style.size {
                out.push(' ');
            }
        }
        out.push(l.ch);
    }
    out
}

/// The circle on which the letters stand. `bend` is how far they turn in all, in degrees.
fn circle(letters: &[Loose], bend: f32) -> Option<(Rect, Path)> {
    let size = letters.first()?.style.size;
    // Programs put on the circle either the middle of a letter or its beginning.
    let points = |part: f32| letters.iter().map(|l| ahead(l, l.width * part)).collect::<Vec<_>>();
    let fits = [points(0.5), points(0.0)].into_iter().filter_map(|p| fit(&p));
    let (x, y, r, off) = fits.min_by(|a, b| a.3.total_cmp(&b.3))?;
    if off > (0.03 * size).max(0.12) {
        return None;
    }
    // Clockwise from the top.
    let place = |[px, py]: [f32; 2]| (px - x).atan2(y - py).to_degrees();
    // Heads outwards: at the top of the circle the letters stand upright. Heads inwards: at the bottom.
    let foot = if bend > 0.0 { 0.0 } else { 180.0 };
    let straight = |l: &Loose| around(place(ahead(l, l.width / 2.0)) + foot - l.angle).abs() < 12.0;
    if !letters.iter().all(straight) {
        return None;
    }
    let (first, last) = (letters.first()?, letters.last()?);
    let ends = [(first, 0.0), (last, last.width)].map(|(l, way)| {
        // From the middle of the letter, which is never a full circle away.
        let at = place(ahead(l, l.width / 2.0));
        (at, around(place(ahead(l, way)) - at))
    });
    let sweep = bend + ends[1].1 - ends[0].1;
    // `bend` counts the angles of the letters; their places say the same more exactly.
    let sweep = sweep + around(ends[1].0 - ends[0].0 - bend);
    if sweep.abs() > 361.0 {
        return None;
    }
    let from = (ends[0].0 + ends[0].1).rem_euclid(360.0);
    let path = match sweep {
        s if s > FULL => Path::Circle { from },
        s if s > 0.0 => Path::ArchUp { from, sweep },
        _ => Path::ArchDown { from, sweep },
    };
    Some((Rect { left: x - r, top: y - r, right: x + r, bottom: y + r }, path))
}

/// The middle and the radius of the circle nearest to the points, and how far the worst of them is from it.
fn fit(points: &[[f32; 2]]) -> Option<(f32, f32, f32, f32)> {
    let count = points.len() as f64;
    let points: Vec<[f64; 2]> = points.iter().map(|p| p.map(f64::from)).collect();
    let mean = |get: fn(&[f64; 2]) -> f64| points.iter().map(get).sum::<f64>() / count;
    let (mx, my) = (mean(|p| p[0]), mean(|p| p[1]));
    // Least squares for x² + y² = ax + by + c, counted from the middle of the points.
    let (mut xx, mut xy, mut yy, mut xz, mut yz, mut z) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for p in &points {
        let (x, y) = (p[0] - mx, p[1] - my);
        let s = x * x + y * y;
        (xx, xy, yy) = (xx + x * x, xy + x * y, yy + y * y);
        (xz, yz, z) = (xz + x * s, yz + y * s, z + s);
    }
    let det = xx * yy - xy * xy;
    if det <= 1e-9 * (xx + yy).powi(2) {
        return None;
    }
    let (a, b) = ((xz * yy - yz * xy) / det, (yz * xx - xz * xy) / det);
    let (x, y) = (a / 2.0, b / 2.0);
    let r = (z / count + x * x + y * y).sqrt();
    let off = points.iter().map(|p| ((p[0] - mx - x).hypot(p[1] - my - y) - r).abs()).fold(0.0, f64::max);
    Some(((x + mx) as f32, (y + my) as f32, r as f32, off as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::Style;

    const SIZE: f32 = 8.0;

    fn wide(ch: char) -> f32 {
        SIZE * if "IJ.,il ".contains(ch) { 0.28 } else { 0.62 }
    }

    /// Letters with the middle or, with `part` 0, the beginning of each one on a line that `place` gives for the way
    /// gone along it: a point and an angle. Spaces only take room, as in a file.
    fn along(text: &str, part: f32, place: impl Fn(f32) -> ([f32; 2], f32)) -> Vec<Loose> {
        let mut way = 0.0;
        let mut out = Vec::new();
        for ch in text.chars() {
            let width = wide(ch);
            let (at, angle) = place(way + width * part);
            way += width;
            if ch != ' ' {
                let style = Style { size: SIZE, ..Style::default() };
                let mut l = Loose { ch, at, angle: around(angle), width, style, ..Loose::default() };
                l.at = ahead(&l, -width * part);
                out.push(l);
            }
        }
        out
    }

    /// Text on a circle around (100, 200): heads outwards, or inwards when `r` is negative.
    fn ring(text: &str, r: f32, from: f32, part: f32) -> Vec<Loose> {
        along(text, part, |way| {
            let at = from + (way / r).to_degrees();
            let (sin, cos) = at.to_radians().sin_cos();
            ([100.0 + r.abs() * sin, 200.0 - r.abs() * cos], if r > 0.0 { at } else { at + 180.0 })
        })
    }

    fn texts(chains: &[Chain]) -> Vec<&str> {
        chains.iter().map(|c| c.text.as_str()).collect()
    }

    fn is_near(rect: &Rect, r: f32) {
        let real = [rect.left, rect.top, rect.right, rect.bottom];
        let want = [100.0 - r, 200.0 - r, 100.0 + r, 200.0 + r];
        assert!(real.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.2), "{real:?}, not {want:?}");
    }

    #[test]
    fn a_name_on_an_arc_is_one_phrase() {
        for part in [0.5, 0.0] {
            let text = "NOTARY JOHN SMITH";
            let found = chains(&ring(text, 40.0, 290.0, part));
            assert_eq!(texts(&found), [text]);
            let Some((rect, Path::ArchUp { from, sweep })) = found[0].circle else { panic!("{:?}", found[0].circle) };
            is_near(&rect, 40.0);
            let whole = (text.chars().map(wide).sum::<f32>() / 40.0).to_degrees();
            assert!((from - 290.0).abs() < 1.0 && (sweep - whole).abs() < 1.5, "{from} {sweep}");
        }
    }

    #[test]
    fn heads_inwards_are_read_against_the_clock() {
        let found = chains(&ring("CITY OF NOWHERE", -50.0, 240.0, 0.5));
        assert_eq!(texts(&found), ["CITY OF NOWHERE"]);
        let Some((rect, Path::ArchDown { from, sweep })) = found[0].circle else { panic!("{:?}", found[0].circle) };
        is_near(&rect, 50.0);
        assert!((from - 240.0).abs() < 1.0 && sweep < -70.0, "{from} {sweep}");
    }

    #[test]
    fn a_stamp_gives_its_two_arcs_and_not_the_slanted_words() {
        let straight = |text: &str, x: f32, y: f32| {
            along(text, 0.0, |way| {
                let (sin, cos) = (-12.0f32).to_radians().sin_cos();
                ([x + way * cos, y + way * sin], -12.0)
            })
        };
        let mut all = ring("LIMITED COMPANY", 45.0, 280.0, 0.5);
        all.extend(ring("FOR PAPERS", -52.0, 215.0, 0.5));
        all.extend(straight("PAID IN FULL", 80.0, 200.0));
        all.extend(ring("ABC", 20.0, 0.0, 0.5));
        let found = chains(&all);
        assert_eq!(texts(&found), ["LIMITED COMPANY", "FOR PAPERS"]);
        assert_eq!(found[1].letters, (14..23).collect::<Vec<_>>());
        assert!(chains(&straight("PAID IN FULL", 80.0, 200.0)).is_empty() && chains(&[]).is_empty());
    }

    #[test]
    fn nearly_a_whole_circle() {
        let text = "ONE LONG LINE OF WORDS GOES ALL THE WAY AROUND IT";
        let way: f32 = text.chars().map(wide).sum();
        let r = way / 340f32.to_radians();
        let found = chains(&ring(text, r, 185.0, 0.5));
        assert_eq!(texts(&found), [text]);
        let Some((rect, Path::Circle { from })) = found[0].circle else { panic!("{:?}", found[0].circle) };
        is_near(&rect, r);
        assert!((from - 185.0).abs() < 1.0);
    }

    #[test]
    fn a_spiral_is_one_chain_without_a_circle() {
        let text = "THIS LINE RUNS AROUND AND AROUND AND COMES NEARER TO THE MIDDLE WITH EVERY TURN ".repeat(4);
        let text = text.trim_end();
        // Small steps along the spiral: each takes it a little nearer to the middle.
        let found = chains(&along(text, 0.5, |way| {
            let (mut at, mut gone) = (0.0f32, 0.0);
            let radius = |at: f32| 120.0 - 14.0 * at.to_radians() / std::f32::consts::TAU;
            while gone < way {
                gone += radius(at) * 0.2f32.to_radians();
                at += 0.2;
            }
            let (sin, cos) = at.to_radians().sin_cos();
            ([300.0 + radius(at) * sin, 300.0 - radius(at) * cos], at)
        }));
        assert_eq!(texts(&found), [text]);
        assert!(found[0].circle.is_none());
    }

    #[test]
    fn wide_set_letters_are_not_words_of_one_letter() {
        let mut arc = ring("P E T R O V", 60.0, 300.0, 0.5);
        arc.iter_mut().for_each(|l| l.gap = true);
        assert_eq!(texts(&chains(&arc)), ["PETROV"]);
    }
}
