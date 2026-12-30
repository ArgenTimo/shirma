//! What a cut out picture shows, judged by its dots alone. The answers are few and strict: whatever does not fit one
//! of them stays an unnamed picture.

use crate::blocks::Shows;
use crate::ocr::Picture;
use crate::pdf::Rect;

/// The ink of a picture on white paper.
struct Ink {
    width: usize,
    height: usize,
    dark: Vec<bool>,
}

impl Ink {
    fn of(p: &Picture) -> Self {
        // A pale blue stamp is dark in one colour only.
        let dark = p.data.as_chunks::<3>().0.iter().map(|c| c.iter().min().is_some_and(|v| *v < 170)).collect();
        Self { width: p.width, height: p.height, dark }
    }

    fn at(&self, x: usize, y: usize) -> bool {
        x < self.width && y < self.height && self.dark[y * self.width + x]
    }

    fn share(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> f32 {
        let (x1, y1) = (x1.min(self.width), y1.min(self.height));
        let all = x1.saturating_sub(x0) * y1.saturating_sub(y0);
        let own = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|(x, y)| self.at(*x, *y)).count();
        own as f32 / all.max(1) as f32
    }
}

/// A picture as it lies in a document, on white paper and with `scale` dots in a point.
pub(crate) fn opened(bytes: &[u8], width: f32, scale: f32) -> Option<Picture> {
    let image = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = (image.width() as usize, image.height() as usize);
    let on = |v: u8, a: u8| ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
    let data = image.as_raw().as_chunks::<4>().0.iter().flat_map(|p| [2, 1, 0].map(|c| on(p[c], p[3]))).collect();
    let whole = Picture { width: w, height: h, data };
    let wide = ((width * scale) as usize).clamp(8, 3000);
    let high = (wide * h / w.max(1)).clamp(8, 5000);
    Some(if w.abs_diff(wide) * 10 > w { whole.resized(wide, high) } else { whole })
}

/// `size`: width and height in points.
pub(crate) fn of(p: &Picture, size: (f32, f32)) -> Shows {
    let (short, long) = (size.0.min(size.1), size.0.max(size.1));
    if short < 2.5 || p.width < 4 || p.height < 4 {
        return Shows::Decoration;
    }
    let ink = Ink::of(p);
    if (5.0..20.0).contains(&short)
        && long < 1.25 * short
        && let Some(on) = tick(&ink)
    {
        return Shows::Tick(on);
    }
    Shows::Picture
}

/// A round stamp in an ordinary PDF, and what is drawn over its edge. A black ring may be a logo, a blue one hardly.
pub(crate) fn stamp(p: &Picture, size: (f32, f32), scale: f32) -> Option<(Rect, Vec<Rect>)> {
    if size.0.min(size.1) < 50.0 || size.0.max(size.1) > 420.0 || !is_blue(p) || !one_ink(p) {
        return None;
    }
    let ring = ring(p, None, scale)?;
    Some((ring.rect(), beyond(p, &[ring], scale)))
}

/// The rim of a round stamp, in dots.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ring {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

impl Ring {
    pub(crate) fn rect(&self) -> Rect {
        Rect { left: self.x - self.r, top: self.y - self.r, right: self.x + self.r, bottom: self.y + self.r }
    }

    pub(crate) fn has(&self, x: f32, y: f32) -> bool {
        (x - self.x).hypot(y - self.y) < self.r
    }
}

/// Ink in squares of this many points.
const SQUARE: f32 = 0.9;

fn squares(p: &Picture, scale: f32) -> (Ink, f32) {
    let (ink, step) = (Ink::of(p), (SQUARE * scale).max(1.0));
    let (width, height) = ((p.width as f32 / step).ceil() as usize, (p.height as f32 / step).ceil() as usize);
    let mut dark = vec![false; width * height];
    for (i, _) in ink.dark.iter().enumerate().filter(|d| *d.1) {
        let (x, y) = (((i % p.width) as f32 / step) as usize, ((i / p.width) as f32 / step) as usize);
        dark[y.min(height - 1) * width + x.min(width - 1)] = true;
    }
    (Ink { width, height, dark }, step)
}

/// Looks for a circle of ink. `near`: where the model saw a stamp; without it the circle has to be nearly whole.
pub(crate) fn ring(p: &Picture, near: Option<&Rect>, scale: f32) -> Option<Ring> {
    const RAYS: usize = 72;
    let (ink, step) = squares(p, scale);
    let (w, h) = (ink.width as f32, ink.height as f32);
    let turns: Vec<(f32, f32)> =
        (0..RAYS).map(|r| (r as f32 / RAYS as f32 * std::f32::consts::TAU).sin_cos()).collect();
    let share = |x: f32, y: f32, r: f32, slack: bool| {
        let at = |r: f32, t: &(f32, f32)| {
            let (px, py) = (x + t.1 * r, y + t.0 * r);
            px >= 0.0 && py >= 0.0 && ink.at(px as usize, py as usize)
        };
        let hit = |t: &&(f32, f32)| at(r, t) || slack && (at(r - 0.8, t) || at(r + 0.8, t));
        turns.iter().filter(hit).count() as f32 / RAYS as f32
    };
    let (xs, ys, rs) = match near {
        Some(n) => {
            let (x, y) = (n.left.midpoint(n.right) / step, n.top.midpoint(n.bottom) / step);
            let half = (n.right - n.left).max(n.bottom - n.top) / 2.0 / step;
            let off = 0.25 * half;
            ((x - off, x + off), (y - off, y + off), (0.7 * half, 1.2 * half))
        }
        // From 1.6 to 6.5 cm across.
        None => ((22.0, w - 22.0), (22.0, h - 22.0), (23.0 / SQUARE, 92.0 / SQUARE)),
    };
    let mut best: Option<(f32, Ring)> = None;
    let mut look = |xs: (f32, f32), ys: (f32, f32), rs: (f32, f32), by: f32| {
        let steps = |(a, b): (f32, f32)| (0..=((b - a).max(0.0) / by) as usize).map(move |i| a + i as f32 * by);
        for y in steps(ys) {
            for x in steps(xs) {
                for r in steps(rs) {
                    let own = share(x, y, r, true);
                    if own < 0.5 {
                        continue;
                    }
                    // Outside of the outer ring there is paper; of two rings the outer one is meant.
                    let score = own - 0.6 * share(x, y, r * 1.07 + 1.5, false) + 0.002 * r;
                    if best.is_none_or(|b| score > b.0) {
                        best = Some((score, Ring { x, y, r }));
                    }
                }
            }
        }
    };
    look(xs, ys, rs, 1.6);
    let (_, first) = best?;
    let mut look = |by: f32| {
        for i in -3..=3 {
            for j in -3..=3 {
                for k in -3..=3 {
                    let [x, y, r] = [(first.x, i), (first.y, j), (first.r, k)].map(|(v, n)| v + n as f32 * by);
                    let score = share(x, y, r, true) - 0.6 * share(x, y, r * 1.07 + 1.5, false) + 0.002 * r;
                    if best.is_none_or(|b| score > b.0) {
                        best = Some((score, Ring { x, y, r }));
                    }
                }
            }
        }
    };
    look(0.5);
    let (_, r) = best?;
    let whole = share(r.x, r.y, r.r, true);
    let filled = [0.35, 0.5, 0.65].iter().map(|k| share(r.x, r.y, r.r * k, false)).sum::<f32>() / 3.0;
    let good = whole > if near.is_some() { 0.62 } else { 0.85 } && filled < 0.75;
    good.then_some(Ring { x: (r.x + 0.5) * step, y: (r.y + 0.5) * step, r: r.r * step })
}

/// Is this nothing but a piece of the rim?
pub(crate) fn on_rim(p: &Picture, ring: &Ring, scale: f32) -> bool {
    let (ink, step) = squares(p, scale);
    let (mut own, mut all) = (0, 0);
    for (i, _) in ink.dark.iter().enumerate().filter(|d| *d.1) {
        let (x, y) = (((i % ink.width) as f32 + 0.5) * step, ((i / ink.width) as f32 + 0.5) * step);
        own += usize::from(((x - ring.x).hypot(y - ring.y) - ring.r).abs() < 3.5 * scale);
        all += 1;
    }
    own * 10 > all * 9
}

/// A stroke of a pen across a line to write on, seen through a stamp. `p`: the ink around the line, `line`: how far down
/// the line is, `size`: of the letters. Letters of the stamp are narrower, its circles have one centre.
pub(crate) fn stroke(p: &Picture, ring: &Ring, line: f32, size: f32, scale: f32) -> Option<Rect> {
    let (mut ink, step) = squares(p, scale);
    let (w, h) = (ink.width, ink.height);
    let from = |x: usize, y: usize| ((x as f32 + 0.5) * step - ring.x).hypot((y as f32 + 0.5) * step - ring.y);
    for (i, dark) in ink.dark.iter_mut().enumerate() {
        *dark &= (from(i % w, i / w) - ring.r).abs() > 0.05 * ring.r + step;
    }
    for start in 0..w * h {
        let Some((own, _, off)) = piece(&mut ink, start, step, from) else { continue };
        let wide = own.right - own.left > 2.2 * size && own.bottom - own.top > 0.5 * size;
        if wide && own.top < line - 0.3 * size && own.bottom > line - 0.1 * size && off > 0.05 * ring.r {
            return Some(own);
        }
    }
    None
}

/// What a drawing with a stamp in it has at a place to sign.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Signed {
    Yes,
    /// Ink that may as well be letters of the stamp.
    Perhaps,
    No,
}

/// A stamp and the signatures around it are often one drawing, together with the lines to write on. `place`: from the
/// post to the name, `line`: the foot of their row, `size`: of the letters, all in dots of the picture.
pub(crate) fn signed(p: &Picture, ring: &Ring, place: &Rect, size: f32, scale: f32) -> Signed {
    let (mut ink, step) = squares(p, scale);
    let (w, h) = (ink.width, ink.height);
    let from = |x: usize, y: usize| ((x as f32 + 0.5) * step - ring.x).hypot((y as f32 + 0.5) * step - ring.y);
    let square = |v: f32, max: usize| ((v / step).max(0.0) as usize).min(max);
    let (x0, x1) = (square(place.left, w), square(place.right, w));
    let (y0, y1) = (square(place.bottom - 1.7 * size, h), square(place.bottom + 0.8 * size, h));
    if x1 <= x0 + 4 || y1 <= y0 + 2 {
        return Signed::No;
    }
    // The line goes, but not where something crosses it.
    let near = square(place.bottom - 0.7 * size, h)..square(place.bottom + 0.7 * size, h);
    let flat: Vec<usize> = near.filter(|&y| (x0..x1).filter(|&x| ink.at(x, y)).count() * 10 > (x1 - x0) * 6).collect();
    let line = flat.first().map_or(place.bottom, |y| *y as f32 * step);
    if let (Some(&top), Some(&low)) = (flat.first(), flat.last()) {
        for x in 0..w {
            let crossed = top > 0 && ink.at(x, top - 1) && ink.at(x, low + 1);
            (top..=low).filter(|_| !crossed).for_each(|y| ink.dark[y * w + x] = false);
        }
    }
    for (i, dark) in ink.dark.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let here = (x0..x1).contains(&x) && (y0..y1).contains(&y);
        *dark &= here && (from(x, y) - ring.r).abs() > 0.05 * ring.r + step;
    }
    let mut out = Signed::No;
    for start in 0..w * h {
        let Some((own, n, off)) = piece(&mut ink, start, step, from) else { continue };
        // An arc has one distance from the middle, and crumbs say nothing.
        if n < 5 || off < 0.02 * ring.r {
            continue;
        }
        let (wide, high) = (own.right - own.left, own.bottom - own.top);
        let crosses = own.top < line - 0.3 * size && own.bottom > line - 0.3 * size;
        // Letters that touch each other fill their box, a signature does not.
        let thin = (n as f32) * step * step < 0.4 * wide * high;
        if wide > 2.2 * size && high > 0.5 * size && crosses && thin && off > 0.05 * ring.r {
            return Signed::Yes;
        }
        out = Signed::Perhaps;
    }
    out
}

/// Is there ink as wide and as high as a few letters in this place, outside of the rings? The tail of a signature that
/// reaches into the row is not. `size`: of the letters, in dots.
pub(crate) fn written(p: &Picture, rings: &[Ring], place: &Rect, size: f32, scale: f32) -> bool {
    let (ink, step) = squares(p, scale);
    let square = |v: f32, max: usize| ((v / step).max(0.0) as usize).min(max);
    let (xs, ys) = (
        square(place.left, ink.width)..square(place.right, ink.width),
        square(place.top, ink.height)..square(place.bottom, ink.height),
    );
    let there = |x: usize, y: usize| {
        let (px, py) = ((x as f32 + 0.5) * step, (y as f32 + 0.5) * step);
        ink.at(x, y) && !rings.iter().any(|r| (px - r.x).hypot(py - r.y) < 1.04 * r.r + 1.6 * step)
    };
    let columns = xs.clone().filter(|&x| ys.clone().any(|y| there(x, y))).count() as f32 * step;
    // A line to write on fills its row of squares and says nothing.
    let long = 0.8 * xs.len() as f32;
    let filled = |y: &usize| (1.0..long).contains(&(xs.clone().filter(|&x| there(x, *y)).count() as f32));
    let rows = ys.clone().filter(filled).count() as f32 * step;
    columns > 1.2 * size && rows > 0.45 * size
}

/// Takes one connected piece out of the ink: its box, its squares, and how much their distances from the ring differ.
fn piece(ink: &mut Ink, start: usize, step: f32, from: impl Fn(usize, usize) -> f32) -> Option<(Rect, usize, f32)> {
    let (w, h) = (ink.width, ink.height);
    if !std::mem::take(&mut ink.dark[start]) {
        return None;
    }
    let (mut next, mut far) = (vec![start], Vec::new());
    let [mut x0, mut y0, mut x1, mut y1] = [start % w, start / w, start % w, start / w];
    while let Some(i) = next.pop() {
        let (x, y) = (i % w, i / w);
        far.push(from(x, y));
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                if std::mem::take(&mut ink.dark[ny * w + nx]) {
                    next.push(ny * w + nx);
                }
            }
        }
    }
    let mean = far.iter().sum::<f32>() / far.len() as f32;
    let off = (far.iter().map(|f| (f - mean).powi(2)).sum::<f32>() / far.len() as f32).sqrt();
    let at = |v: usize| v as f32 * step;
    let own = Rect { left: at(x0), top: at(y0), right: at(x1 + 1), bottom: at(y1 + 1) };
    Some((own, far.len(), off))
}

/// Ink outside of the rings, one box for each thing.
pub(crate) fn beyond(p: &Picture, rings: &[Ring], scale: f32) -> Vec<Rect> {
    let (mut ink, step) = squares(p, scale);
    let (w, h) = (ink.width, ink.height);
    for (i, dark) in ink.dark.iter_mut().enumerate() {
        let (x, y) = (((i % w) as f32 + 0.5) * step, ((i / w) as f32 + 0.5) * step);
        *dark &= !rings.iter().any(|r| (x - r.x).hypot(y - r.y) < 1.04 * r.r + 1.6 * step);
    }
    let mut out = Vec::new();
    for start in 0..w * h {
        if !std::mem::take(&mut ink.dark[start]) {
            continue;
        }
        let (mut next, mut n) = (vec![start], 0);
        let [mut x0, mut y0, mut x1, mut y1] = [start % w, start / w, start % w, start / w];
        while let Some(i) = next.pop() {
            n += 1;
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            for ny in y.saturating_sub(3)..=(y + 3).min(h - 1) {
                for nx in x.saturating_sub(3)..=(x + 3).min(w - 1) {
                    if std::mem::take(&mut ink.dark[ny * w + nx]) {
                        next.push(ny * w + nx);
                    }
                }
            }
        }
        // Less than a letter is what is left of the rim.
        if n >= 9 && (x1 - x0).max(y1 - y0) as f32 * SQUARE > 9.0 {
            let at = |v: usize| v as f32 * step;
            out.push(Rect { left: at(x0), top: at(y0), right: at(x1 + 1), bottom: at(y1 + 1) });
        }
    }
    out
}

/// A box with four sides: is there something in it?
fn tick(ink: &Ink) -> Option<bool> {
    let (w, h) = (ink.width, ink.height);
    let edge = (w.min(h) / 5).max(1);
    let across = |from: usize| (0..w).filter(|&x| (from..from + edge).any(|y| ink.at(x, y))).count() * 10 > w * 9;
    let down = |from: usize| (0..h).filter(|&y| (from..from + edge).any(|x| ink.at(x, y))).count() * 10 > h * 9;
    if !(across(0) && across(h - edge) && down(0) && down(w - edge)) {
        return None;
    }
    let inner = ink.share(w * 3 / 10, h * 3 / 10, w - w * 3 / 10, h - h * 3 / 10);
    // A filled square is a bullet.
    (inner < 0.85).then_some(inner > 0.08)
}

/// The dark dots, as shares of light in blue, green and red.
fn dyes(p: &Picture) -> impl Iterator<Item = [i32; 3]> + '_ {
    p.data.as_chunks::<3>().0.iter().filter(|c| c.iter().any(|v| *v < 150)).map(|c| c.map(i32::from))
}

/// A stamp has ink of one colour.
fn one_ink(p: &Picture) -> bool {
    let (mut sum, mut n) = ([0i64; 2], 0i64);
    let tone = |c: [i32; 3]| [c[0] - c[1], c[2] - c[1]];
    for c in dyes(p) {
        let t = tone(c);
        sum = [sum[0] + i64::from(t[0]), sum[1] + i64::from(t[1])];
        n += 1;
    }
    if n < 20 {
        return false;
    }
    let mean = sum.map(|s| (s / n) as i32);
    let near = |t: [i32; 2]| (t[0] - mean[0]).abs() < 70 && (t[1] - mean[1]).abs() < 70;
    dyes(p).filter(|c| near(tone(*c))).count() as i64 * 100 > n * 88
}

pub(crate) fn is_blue(p: &Picture) -> bool {
    let (mut own, mut n) = (0, 0);
    for c in dyes(p) {
        own += usize::from(c[0] > c[2] + 25);
        n += 1;
    }
    own * 2 > n
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOTS: f32 = crate::ocr::SCALE;

    fn drawn(wide: f32, high: f32, colour: [u8; 3], ink: impl Fn(f32, f32) -> bool) -> (Picture, (f32, f32)) {
        let (width, height) = ((wide * DOTS) as usize, (high * DOTS) as usize);
        let dot = |i: usize| if ink((i % width) as f32 / DOTS, (i / width) as f32 / DOTS) { colour } else { [255; 3] };
        (Picture { width, height, data: (0..width * height).flat_map(dot).collect() }, (wide, high))
    }

    const BLUE: [u8; 3] = [190, 70, 50];
    const BLACK: [u8; 3] = [20, 20, 20];

    fn far(x: f32, y: f32) -> f32 {
        (x - 50.0).hypot(y - 50.0)
    }

    #[test]
    fn a_blue_ring_is_a_stamp_and_a_signature_over_it_is_not() {
        let rim = |x: f32, y: f32| (46.0..48.0).contains(&far(x, y));
        let sign = |x: f32, y: f32| x > 60.0 && x < 140.0 && (y - 50.0 - 8.0 * (x / 4.0).sin()).abs() < 1.0;
        let (p, size) = drawn(150.0, 100.0, BLUE, |x, y| rim(x, y) || sign(x, y));
        let (ring, more) = stamp(&p, size, DOTS).unwrap();
        assert!((ring.width() / DOTS - 95.0).abs() < 5.0 && (ring.left / DOTS - 2.5).abs() < 3.0, "{ring:?}");
        let [own] = &more[..] else { panic!("{more:?}") };
        assert!(own.left / DOTS > 95.0 && own.right / DOTS > 137.0, "{own:?}");
        let (p, size) = drawn(100.0, 100.0, BLUE, |x, y| far(x, y) < 48.0);
        assert!(stamp(&p, size, DOTS).is_none());
        let (p, size) = drawn(100.0, 100.0, BLACK, rim);
        assert!(stamp(&p, size, DOTS).is_none());
    }

    #[test]
    fn each_place_to_sign_under_a_stamp_is_looked_at() {
        let ring = Ring { x: 50.0 * DOTS, y: 50.0 * DOTS, r: 47.0 * DOTS };
        let place = Rect { left: 10.0, top: 40.0, right: 90.0, bottom: 51.0 };
        let place = Rect {
            left: place.left * DOTS,
            top: place.top * DOTS,
            right: place.right * DOTS,
            bottom: place.bottom * DOTS,
        };
        let look = |ink: &dyn Fn(f32, f32) -> bool| {
            let rims = |x: f32, y: f32| (46.0..48.0).contains(&far(x, y)) || (28.0..29.0).contains(&far(x, y));
            let line = |x: f32, y: f32| (5.0..95.0).contains(&x) && (50.0..50.8).contains(&y);
            let (p, _) = drawn(100.0, 100.0, BLUE, |x, y| rims(x, y) || line(x, y) || ink(x, y));
            signed(&p, &ring, &place, 10.0 * DOTS, DOTS)
        };
        let sign = |x: f32, y: f32| x > 25.0 && x < 70.0 && (y - 47.0 - 6.0 * (x / 4.0).sin()).abs() < 0.8;
        // Letters of the stamp in the middle of it.
        let word = |x: f32, y: f32| (35.0..65.0).contains(&x) && (42.0..48.0).contains(&y) && x % 6.0 < 4.0;
        assert_eq!(look(&|_, _| false), Signed::No);
        assert_eq!(look(&sign), Signed::Yes);
        assert_eq!(look(&word), Signed::Perhaps);
        assert_eq!(look(&|x, y| sign(x, y) || word(x, y)), Signed::Yes);
        // The signature of the row below does not count here.
        assert_eq!(look(&|x, y| sign(x, y - 25.0)), Signed::No);
    }

    #[test]
    fn a_box_may_have_a_tick() {
        let own = |x: f32, y: f32| x < 1.0 || y < 1.0 || x > 9.0 || y > 9.0;
        let (p, size) = drawn(10.0, 10.0, BLACK, own);
        assert_eq!(of(&p, size), Shows::Tick(false));
        let (p, size) = drawn(10.0, 10.0, BLACK, move |x, y| own(x, y) || (x - y).abs() < 1.0);
        assert_eq!(of(&p, size), Shows::Tick(true));
    }
}
