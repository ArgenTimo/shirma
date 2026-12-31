//! A stamp, a signature and a line that cross each other come from the scan as one picture. In the exact copy each of
//! them is a thing of its own, so that a person can remove one and keep the others. Every dot goes to exactly one of
//! them: together they look as before.

use crate::blocks::{Block, Content, Format, Ink, Picture, Place, Shows, Table, spot};
use crate::kinds::{self, Ring};
use crate::pdf::Rect;
use crate::plain;
use image::ImageEncoder;

/// The dots of a picture: red, green, blue and how much of the paper they cover.
struct Dots {
    width: usize,
    height: usize,
    data: Vec<[u8; 4]>,
    /// Dots in a point.
    scale: f32,
    left: f32,
    top: f32,
}

fn mean(hues: &[[f32; 3]]) -> [f32; 3] {
    [0, 1, 2].map(|c| hues.iter().map(|h| h[c]).sum::<f32>() / hues.len().max(1) as f32)
}

fn off(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>().sqrt()
}

/// So much cover is ink and not the soft edge of it.
const INK: u8 = 90;

/// A long straight stroke in dots; the far ends belong to it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stroke {
    from: usize,
    to: usize,
    /// Its place across, at both ends: a line may lean a little.
    at: [f32; 2],
    half: f32,
    flat: bool,
}

impl Stroke {
    fn middle(&self, along: usize) -> f32 {
        let share = along.saturating_sub(self.from) as f32 / (self.to - self.from).max(1) as f32;
        self.at[0] + (self.at[1] - self.at[0]) * share.min(1.0)
    }

    fn rect(&self) -> Rect {
        let (low, high) = (self.at[0].min(self.at[1]) - self.half, self.at[0].max(self.at[1]) + self.half);
        let (from, to) = (self.from as f32, self.to as f32 + 1.0);
        if self.flat {
            Rect { left: from, right: to, top: low, bottom: high }
        } else {
            Rect { left: low, right: high, top: from, bottom: to }
        }
    }
}

/// Where a stroke begins and ends, and for every place along it its middle and its thickness.
type Piece = (usize, usize, Vec<(usize, f32, usize)>);

impl Dots {
    fn of(p: &Picture) -> Option<Self> {
        let Place::OnPage { left, top, .. } = p.place else { return None };
        if p.format != Format::Png || p.width < 1.0 {
            return None;
        }
        let image = image::load_from_memory(&p.bytes).ok()?.into_rgba8();
        let (width, height) = (image.width() as usize, image.height() as usize);
        let data = image.as_raw().as_chunks::<4>().0.to_vec();
        Some(Self { width, height, data, scale: width as f32 / p.width, left, top })
    }

    fn within(&self, i: usize, r: &Rect) -> bool {
        let (x, y) = ((i % self.width) as f32, (i / self.width) as f32);
        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
    }

    fn ink(&self, i: usize) -> bool {
        self.data[i][3] > INK
    }

    fn picture(&self, kind: Shows) -> Option<Picture> {
        let mut bytes = Vec::new();
        image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                self.data.as_flattened(),
                self.width as u32,
                self.height as u32,
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
        Some(Picture {
            sort: Default::default(),
            bytes,
            format: Format::Png,
            width: self.width as f32 / self.scale,
            height: self.height as f32 / self.scale,
            place: Place::OnPage { left: self.left, top: self.top, behind: true },
            what: Content { kind, ..Default::default() },
        })
    }

    /// The dots that `own` names, cut close to them.
    fn part(&self, own: impl Fn(usize) -> bool) -> Option<Self> {
        let (mut x0, mut y0, mut x1, mut y1) = (self.width, self.height, 0, 0);
        for i in (0..self.data.len()).filter(|&i| self.data[i][3] > 0 && own(i)) {
            let (x, y) = (i % self.width, i / self.width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
        if x0 >= x1 {
            return None;
        }
        let dot = |i: usize| if own(i) { self.data[i] } else { [255, 255, 255, 0] };
        let data = (y0..y1).flat_map(|y| (x0..x1).map(move |x| y * self.width + x)).map(dot).collect();
        let (left, top) = (self.left + x0 as f32 / self.scale, self.top + y0 as f32 / self.scale);
        Some(Self { width: x1 - x0, height: y1 - y0, data, left, top, ..*self })
    }

    /// Two pictures of one sheet as one.
    fn with(&self, other: &Self) -> Option<Self> {
        if (self.scale - other.scale).abs() > 0.02 * self.scale {
            return None;
        }
        let (left, top) = (self.left.min(other.left), self.top.min(other.top));
        let place = |d: &Self| {
            let to = |v: f32| (v * self.scale).round().max(0.0) as usize;
            (to(d.left - left), to(d.top - top))
        };
        let (a, b) = (place(self), place(other));
        let width = (a.0 + self.width).max(b.0 + other.width);
        let height = (a.1 + self.height).max(b.1 + other.height);
        let mut data = vec![[255, 255, 255, 0]; width * height];
        for (d, (x, y)) in [(self, a), (other, b)] {
            for (i, dot) in d.data.iter().enumerate() {
                let to = &mut data[(y + i / d.width) * width + x + i % d.width];
                if dot[3] > to[3] {
                    *to = *dot;
                }
            }
        }
        Some(Self { width, height, data, left, top, scale: self.scale })
    }

    /// The usual colour of the dots that `own` names, and how many there are.
    fn colour(&self, own: impl Fn(usize) -> bool) -> ([f32; 3], usize) {
        let (mut sum, mut n) = ([0.0; 3], 0);
        for i in (0..self.data.len()).filter(|&i| self.data[i][3] > 170 && own(i)) {
            (0..3).for_each(|c| sum[c] += f32::from(self.data[i][c]));
            n += 1;
        }
        (sum.map(|v| v / n.max(1) as f32), n)
    }

    /// The kind of an ink, however strongly it was pressed: how much it takes from each colour. One dot says little,
    /// the dots around it together say enough.
    fn hue(&self, i: usize) -> [f32; 3] {
        let (x, y) = (i % self.width, i / self.width);
        let mut sum = [0.0; 3];
        for ny in y.saturating_sub(1)..=(y + 1).min(self.height - 1) {
            for nx in x.saturating_sub(1)..=(x + 1).min(self.width - 1) {
                let dot = self.data[ny * self.width + nx];
                let share = f32::from(dot[3].saturating_sub(INK));
                (0..3).for_each(|c| sum[c] += share * f32::from(255 - dot[c]));
            }
        }
        let all = sum.iter().sum::<f32>().max(1.0);
        sum.map(|v| v / all)
    }

    /// The hue of all its ink, when that is the ink of a coloured pen.
    fn pen(&self) -> Option<[f32; 3]> {
        let c = self.colour(|_| true).0;
        let dyed = c.iter().copied().fold(0.0, f32::max) - c.iter().copied().fold(255.0, f32::min) > 30.0;
        let hues: Vec<[f32; 3]> = (0..self.data.len()).filter(|&i| self.ink(i)).map(|i| self.hue(i)).collect();
        dyed.then(|| mean(&hues))
    }

    /// Long straight strokes. Print and noise break them, letters stand on them.
    fn strokes(&self) -> Vec<Stroke> {
        let mut out = self.along(true);
        out.extend(self.along(false));
        out
    }

    fn along(&self, flat: bool) -> Vec<Stroke> {
        let (long, short) = if flat { (self.width, self.height) } else { (self.height, self.width) };
        let at = |l: usize, s: usize| if flat { s * self.width + l } else { l * self.width + s };
        let px = |points: f32| points * self.scale;
        if (long as f32) < px(LONG) {
            return vec![];
        }
        // A piece of a line is thin where nothing touches it: its thickness and its middle, for every place along.
        let most = px(2.6).ceil() as usize;
        let mut pieces: Vec<Piece> = Vec::new();
        for l in 0..long {
            let mut s = 0;
            while s < short {
                if !self.ink(at(l, s)) {
                    s += 1;
                    continue;
                }
                let from = s;
                while s < short && self.ink(at(l, s)) {
                    s += 1;
                }
                let thick = s - from;
                if thick > most {
                    continue;
                }
                let middle = (from + s - 1) as f32 / 2.0;
                // It goes on where the last piece of it ended, however the print in between has hidden it.
                let fits = |p: &Piece| {
                    let near = &p.2[p.2.len().saturating_sub(24)..];
                    let mean = near.iter().map(|v| v.1).sum::<f32>() / near.len() as f32;
                    (p.1 < l && l - p.1 <= px(9.0) as usize && (mean - middle).abs() <= 1.6)
                        .then(|| (mean - middle).abs())
                };
                let best = pieces.iter_mut().filter_map(|p| Some((fits(p)?, p))).min_by(|a, b| a.0.total_cmp(&b.0));
                match best {
                    Some((_, p)) => {
                        p.1 = l;
                        p.2.push((l, middle, thick));
                    }
                    None => pieces.push((l, l, vec![(l, middle, thick)])),
                }
            }
        }
        let straight = |(from, to, dots): Piece| {
            let all = to - from + 1;
            if (all as f32) < px(LONG) || dots.len() * 100 < all * 62 {
                return None;
            }
            // The straight line through the dots, and how far they are from it.
            let n = dots.len() as f32;
            let (ml, ms) =
                (dots.iter().map(|d| d.0 as f32).sum::<f32>() / n, dots.iter().map(|d| d.1).sum::<f32>() / n);
            let (mut a, mut b) = (0.0, 0.0);
            for d in &dots {
                a += (d.0 as f32 - ml) * (d.1 - ms);
                b += (d.0 as f32 - ml).powi(2);
            }
            let lean = a / b.max(1.0);
            let line = |l: usize| ms + lean * (l as f32 - ml);
            let off = (dots.iter().map(|d| (d.1 - line(d.0)).powi(2)).sum::<f32>() / n).sqrt();
            let mut thick: Vec<usize> = dots.iter().map(|d| d.2).collect();
            thick.sort_unstable();
            let half = thick[thick.len() / 2] as f32 / 2.0;
            // The arc of a stamp bends and the stroke of a pen wavers.
            (lean.abs() < 0.03 && off < (0.16 * self.scale).max(0.55)).then(|| Stroke {
                from,
                to,
                at: [line(from), line(to)],
                half,
                flat,
            })
        };
        pieces.into_iter().filter_map(straight).collect()
    }
}

/// Shorter strokes are parts of letters and signatures. In points.
const LONG: f32 = 36.0;

/// What the dots of one picture belong to; the first thing is the one the picture was before.
struct Split {
    owner: Vec<u8>,
    things: Vec<Shows>,
    /// Lines and frames, which are drawn anew. The thing of the first one is 1.
    drawn: Vec<Picture>,
}

impl Split {
    fn thing(&mut self, kind: Shows) -> Option<u8> {
        let n = u8::try_from(self.things.len()).ok()?;
        self.things.push(kind);
        Some(n)
    }
}

/// The lines of a picture leave it, but not what crosses them.
fn take_lines(d: &Dots, rings: &[Ring], split: &mut Split) {
    let mut lines = d.strokes();
    lines.retain(|s| {
        let r = s.rect();
        // The top of a round stamp is nearly straight.
        let (x, y) = (r.left.midpoint(r.right), r.top.midpoint(r.bottom));
        let on_rim = |o: &Ring| ((x - o.x).hypot(y - o.y) - o.r).abs() < 3.0 * d.scale && s.to - s.from < o.r as usize;
        // A short coloured stroke was drawn by a pen.
        let own = |i: usize| {
            let (x, y) = ((i % d.width) as f32 + 0.5, (i / d.width) as f32 + 0.5);
            x > r.left && x < r.right && y > r.top && y < r.bottom
        };
        let c = d.colour(own).0;
        let dyed = c.iter().copied().fold(0.0, f32::max) - c.iter().copied().fold(255.0, f32::min) > 45.0;
        !rings.iter().any(on_rim) && !(dyed && ((s.to - s.from) as f32) < 150.0 * d.scale)
    });
    // Lines that meet at their ends are one frame.
    let slack = 6.0 * d.scale;
    let meets = |a: &Stroke, b: &Stroke| {
        let (a, b) = (a.rect(), b.rect());
        a.left < b.right + slack && b.left < a.right + slack && a.top < b.bottom + slack && b.top < a.bottom + slack
    };
    let mut frames: Vec<Vec<Stroke>> = Vec::new();
    for l in lines {
        let (own, others): (Vec<_>, Vec<_>) = frames.into_iter().partition(|f| f.iter().any(|o| meets(o, &l)));
        frames = others;
        frames.push(own.into_iter().flatten().chain([l]).collect());
    }
    // All their dots are one thing, and that thing is not written: they are drawn instead.
    if frames.is_empty() {
        return;
    }
    let Some(n) = split.thing(Shows::Line) else { return };
    for f in frames {
        let ink = |s: &Stroke| {
            let r = s.rect();
            let own = |i: usize| {
                let (x, y) = ((i % d.width) as f32 + 0.5, (i / d.width) as f32 + 0.5);
                x > r.left && x < r.right && y > r.top && y < r.bottom
            };
            Ink { color: d.colour(own).0.map(|v| v as u8), width: (2.0 * s.half / d.scale).max(0.5) }
        };
        let place = |r: Rect| Rect {
            left: d.left + r.left / d.scale,
            top: d.top + r.top / d.scale,
            right: d.left + r.right / d.scale,
            bottom: d.top + r.bottom / d.scale,
        };
        f.iter().for_each(|s| take(d, s, n, split));
        let mut rest = f;
        while let Some((r, sides)) = four_sides(&rest, d.scale) {
            let look = ink(&sides[0]);
            split.drawn.push(drawn(Shows::Frame, place(r), look));
            rest.retain(|s| !sides.contains(s));
        }
        for s in &rest {
            let look = ink(s);
            let r = s.rect();
            let (x, y) = (r.left.midpoint(r.right), r.top.midpoint(r.bottom));
            let middle = if s.flat { Rect { top: y, bottom: y, ..r } } else { Rect { left: x, right: x, ..r } };
            split.drawn.push(drawn(Shows::Line, place(middle), look));
        }
    }
}

/// A line or a frame that Word draws itself: a picture would be a grey sheet over the page in the hidden file.
fn drawn(kind: Shows, at: Rect, ink: Ink) -> Picture {
    Picture {
        sort: Default::default(),
        bytes: Vec::new(),
        format: Format::Png,
        width: at.right - at.left,
        height: at.bottom - at.top,
        place: Place::OnPage { left: at.left, top: at.top, behind: true },
        what: Content { kind, ink: Some(ink), ..Content::default() },
    }
}

/// The outermost four strokes that go round a place.
fn four_sides(strokes: &[Stroke], scale: f32) -> Option<(Rect, Vec<Stroke>)> {
    let middle = |s: &Stroke| s.at[0].midpoint(s.at[1]);
    let near = 1.5 * scale;
    let end = |flat: bool, sign: f32| {
        let far = strokes.iter().filter(|s| s.flat == flat).map(|s| sign * middle(s)).fold(f32::MIN, f32::max);
        (far > f32::MIN).then_some(sign * far)
    };
    let (left, right, top, bottom) = (end(false, -1.0)?, end(false, 1.0)?, end(true, -1.0)?, end(true, 1.0)?);
    if right - left < 12.0 * scale || bottom - top < 12.0 * scale {
        return None;
    }
    let mut sides = Vec::new();
    for (flat, at, from, to) in
        [(true, top, left, right), (true, bottom, left, right), (false, left, top, bottom), (false, right, top, bottom)]
    {
        let own: Vec<Stroke> =
            strokes.iter().filter(|s| s.flat == flat && (middle(s) - at).abs() < near).copied().collect();
        // A stamp or a crease may hide a part of a side.
        let long: f32 = own.iter().map(|s| (s.to as f32).min(to) - (s.from as f32).max(from)).sum();
        if long < 0.7 * (to - from) {
            return None;
        }
        sides.extend(own);
    }
    Some((Rect { left, top, right, bottom }, sides))
}

fn take(d: &Dots, s: &Stroke, n: u8, split: &mut Split) {
    let (long, short) = if s.flat { (d.width, d.height) } else { (d.height, d.width) };
    let at = |l: usize, v: usize| if s.flat { v * d.width + l } else { l * d.width + v };
    for l in s.from.saturating_sub(1)..=(s.to + 1).min(long - 1) {
        let middle = s.middle(l);
        let edge = |by: f32| (middle + by).round().clamp(0.0, short as f32 - 1.0) as usize;
        let (low, high) = (edge(-s.half - 1.0), edge(s.half + 1.0));
        // Ink that goes on at a side is something that crosses the line, and it stays whole.
        let on = |v: usize| (v == 0 || d.ink(at(l, v - 1))) && d.ink(at(l, v));
        let below = |v: usize| (v + 1 >= short || d.ink(at(l, v + 1))) && d.ink(at(l, v));
        if low > 0 && on(low) || high + 1 < short && below(high) {
            continue;
        }
        for v in low..=high {
            let owner = &mut split.owner[at(l, v)];
            if *owner == 0 {
                *owner = n;
            }
        }
    }
}

/// Words of the document under a stamp that nobody could read. A stamp that is removed must not take a half of a date
/// with it, so each row of them is a thing of its own. `pens`: what was written there by hand. False when words may
/// have stayed with the stamp.
fn take_words(d: &Dots, ring: &Ring, rows: &[Rect], pens: &[Rect], split: &mut Split) -> bool {
    let within = |i: usize, r: &Rect| d.within(i, r);
    let has = |i: usize| on_stamp(d, ring, i);
    let free: Vec<usize> = (0..d.data.len()).filter(|&i| split.owner[i] == 0 && d.ink(i)).collect();
    let rest: Vec<usize> = free.iter().copied().filter(|&i| has(i) && !rows.iter().any(|r| within(i, r))).collect();
    if rest.is_empty() {
        return rows.is_empty() && pens.is_empty();
    }
    let hue = mean(&rest.iter().map(|&i| d.hue(i)).collect::<Vec<_>>());
    const BLACK: [f32; 3] = [1.0 / 3.0; 3];
    if off(hue, BLACK) < 0.03 {
        return rows.is_empty() && pens.is_empty();
    }
    let mut words: Vec<(&Rect, Vec<usize>)> = Vec::new();
    let mut unsure: Vec<&Rect> = pens.iter().filter(|r| r.right - r.left < 2.2 * (r.bottom - r.top)).collect();
    for r in rows {
        let all: Vec<usize> = free.iter().copied().filter(|&i| within(i, r)).collect();
        let own: Vec<usize> =
            all.iter().copied().filter(|&i| !has(i) || off(d.hue(i), BLACK) < off(d.hue(i), hue)).collect();
        // Less than a digit is no word, and what is lost there has the colour of the stamp.
        if (own.len() as f32) < 6.0 * d.scale * d.scale || own.len() * 3 < all.len() {
            unsure.push(r);
        } else {
            words.push((r, own));
        }
    }
    let gap = 25.0 * d.scale;
    for (r, own) in words {
        // «12» with a digit that stays with the stamp must not become «1».
        let beside =
            |u: &&&Rect| u.left < r.right + gap && r.left < u.right + gap && u.top.max(r.top) < u.bottom.min(r.bottom);
        if unsure.iter().any(|u| beside(&u)) {
            continue;
        }
        let Some(n) = split.thing(Shows::Unread) else { return false };
        for i in own {
            if split.owner[i] == 0 {
                split.owner[i] = n;
            }
        }
    }
    unsure.is_empty()
}

/// What a stamp has melted with: a signature, mostly. Another colour shows its strokes inside of the rim. False when
/// the colours are too much alike to tell.
fn take_beside(d: &Dots, ring: &Ring, signs: &[Rect], split: &mut Split) -> bool {
    let far = |i: usize| ((i % d.width) as f32 - ring.x).hypot((i / d.width) as f32 - ring.y);
    let reach = (2.2 * d.scale) as usize;
    let outside = |i: usize| !on_stamp(d, ring, i);
    let free = |split: &Split, i: usize| split.owner[i] == 0 && d.ink(i);
    let mut seen = vec![false; d.data.len()];
    let mut found: Vec<Vec<usize>> = Vec::new();
    let sign = |own: &[usize]| signs.iter().any(|r| own.iter().filter(|&&i| d.within(i, r)).count() * 2 > own.len());
    for start in 0..d.data.len() {
        if seen[start] || !free(split, start) || !outside(start) {
            continue;
        }
        let own = flood(d, start, reach, &mut seen, |i| free(split, i) && outside(i));
        let arc = !own.iter().any(|&i| far(i) > ring.r + 2.5 * d.scale);
        // The end of a row whose beginning lies under the stamp, after a space perhaps.
        let row = own.iter().take(if arc || sign(&own) { 0 } else { own.len() }).find_map(|&i| {
            let (x, y) = (i % d.width, i / d.width);
            let gap = (5.0 * d.scale) as usize;
            let level = x.saturating_sub(gap)..=(x + gap).min(d.width - 1);
            let mut near = level.map(|x| split.owner[y * d.width + x]);
            near.find(|n| split.things[usize::from(*n)] == Shows::Unread && *n != 0)
        });
        if let Some(n) = row {
            own.iter().for_each(|&i| split.owner[i] = n);
            continue;
        }
        // A crumb is what is left of the rim, and so is an arc along it.
        if long(d, &own) < 10.0 * d.scale || !own.iter().any(|&i| far(i) > ring.r + 5.0 * d.scale) {
            continue;
        }
        found.push(own);
    }
    for own in found {
        let Some(more) = inside(d, &own, &|i| free(split, i) && !outside(i)) else { return false };
        let Some(n) = split.thing(if sign(&own) { Shows::Signature } else { Shows::Picture }) else { return false };
        own.into_iter().chain(more).for_each(|i| split.owner[i] = n);
    }
    true
}

fn on_stamp(d: &Dots, ring: &Ring, i: usize) -> bool {
    let far = ((i % d.width) as f32 - ring.x).hypot((i / d.width) as f32 - ring.y);
    far <= 1.02 * ring.r + 0.5 * d.scale
}

fn around(d: &Dots, i: usize, reach: usize) -> impl Iterator<Item = usize> + use<> {
    let (x, y, width) = (i % d.width, i / d.width, d.width);
    let xs = x.saturating_sub(reach)..=(x + reach).min(d.width - 1);
    (y.saturating_sub(reach)..=(y + reach).min(d.height - 1)).flat_map(move |y| xs.clone().map(move |x| y * width + x))
}

/// How the stroke `own` goes on among the dots of the stamp. Nothing when the two inks are too much alike.
fn inside(d: &Dots, own: &[usize], stamp: &dyn Fn(usize) -> bool) -> Option<Vec<usize>> {
    let looks = |own: &[usize]| own.iter().map(|&i| d.hue(i)).collect::<Vec<_>>();
    let rest: Vec<usize> = (0..d.data.len()).filter(|&i| stamp(i)).collect();
    let (own_looks, stamp_looks) = (looks(own), looks(&rest));
    let (one, other) = (mean(&own_looks), mean(&stamp_looks));
    let nearer = |h: [f32; 3]| off(h, one) < off(h, other);
    let wrong = own_looks.iter().filter(|h| !nearer(**h)).count();
    let alike = stamp_looks.iter().filter(|h| nearer(**h)).count();
    if off(one, other) < 0.01 || wrong * 20 > own.len() || alike * 4 > rest.len() {
        return None;
    }
    let like = |i: usize| stamp(i) && nearer(d.hue(i));
    let mut seen = vec![false; d.data.len()];
    let mut more: Vec<usize> = Vec::new();
    // Only from where the stroke enters.
    for to in own.iter().flat_map(|&i| around(d, i, 3)) {
        if !seen[to] && like(to) {
            more.extend(flood(d, to, 2, &mut seen, like));
        }
    }
    // The stamp itself looks like the signature then.
    (more.len() * 3 < rest.len()).then_some(more)
}

/// How long a thing is, in dots.
fn long(d: &Dots, own: &[usize]) -> f32 {
    let (x0, x1, y0, y1) = own.iter().fold((d.width, 0, d.height, 0), |b, i| {
        let (x, y) = (i % d.width, i / d.width);
        (b.0.min(x), b.1.max(x), b.2.min(y), b.3.max(y))
    });
    (x1 - x0).max(y1 - y0) as f32
}

/// Without the line that held them together, things are apart. Crumbs of the line stay with it.
fn take_rest(d: &Dots, split: &mut Split) {
    let free = |split: &Split, i: usize| split.owner[i] == 0 && d.ink(i);
    let row = matches!(split.things[0], Shows::Hand | Shows::Unread);
    let mut seen = vec![false; d.data.len()];
    for start in 0..d.data.len() {
        if seen[start] || !free(split, start) {
            continue;
        }
        let own = flood(d, start, (4.0 * d.scale) as usize, &mut seen, |i| free(split, i));
        let crumb = long(d, &own) < 5.0 * d.scale;
        if row && !crumb {
            continue;
        }
        // The nearest thing that is known already.
        let near = || {
            let (x, y, r) = (start % d.width, start / d.width, (8.0 * d.scale) as usize);
            let around = (y.saturating_sub(r)..=(y + r).min(d.height - 1))
                .flat_map(|ny| (x.saturating_sub(r)..=(x + r).min(d.width - 1)).map(move |nx| (nx, ny)));
            let known = around.filter(|(nx, ny)| split.owner[ny * d.width + nx] != 0);
            let best = known.min_by_key(|(nx, ny)| nx.abs_diff(x).pow(2) + ny.abs_diff(y).pow(2))?;
            Some(split.owner[best.1 * d.width + best.0])
        };
        let n = if crumb && let Some(n) = near() { Some(n) } else { split.thing(split.things[0]) };
        let Some(n) = n else { return };
        own.into_iter().for_each(|i| split.owner[i] = n);
    }
}

/// The dots that hang together, with gaps of up to `reach`.
fn flood(d: &Dots, start: usize, reach: usize, seen: &mut [bool], own: impl Fn(usize) -> bool) -> Vec<usize> {
    seen[start] = true;
    let (mut out, mut next) = (vec![start], 0);
    while next < out.len() {
        let (x, y) = (out[next] % d.width, out[next] / d.width);
        next += 1;
        for ny in y.saturating_sub(reach)..=(y + reach).min(d.height - 1) {
            for nx in x.saturating_sub(reach)..=(x + reach).min(d.width - 1) {
                let i = ny * d.width + nx;
                if !seen[i] && own(i) {
                    seen[i] = true;
                    out.push(i);
                }
            }
        }
    }
    out
}

/// The soft edge of a stroke goes where the stroke goes.
fn soften(d: &Dots, split: &mut Split) {
    let hard = split.owner.clone();
    for i in (0..d.data.len()).filter(|&i| hard[i] == 0 && d.data[i][3] > 0 && !d.ink(i)) {
        let (x, y) = (i % d.width, i / d.width);
        let mut best = (u32::MAX, 0);
        for ny in y.saturating_sub(2)..=(y + 2).min(d.height - 1) {
            for nx in x.saturating_sub(2)..=(x + 2).min(d.width - 1) {
                let j = ny * d.width + nx;
                let off = (nx.abs_diff(x).pow(2) + ny.abs_diff(y).pow(2)) as u32;
                if d.ink(j) && off < best.0 {
                    best = (off, hard[j]);
                }
            }
        }
        split.owner[i] = best.1;
    }
}

/// One picture as the things in it, what lies under the others first.
fn split(p: &Picture, d: &Dots) -> Option<Vec<Picture>> {
    // In a scan without colours only the strength of the ink differs. That has cut printed names in two, so there a
    // stamp keeps all that it has melted with.
    if p.what.stamp.is_some() && d.pen().is_none() {
        return None;
    }
    // Places are kept in whole points: `pad` is what that may have cut off.
    let here = |at: [i16; 4], pad: f32| {
        let [left, top, right, bottom] = at.map(f32::from);
        let on = |v: f32, from: f32| (v - from) * d.scale;
        Rect {
            left: on(left - pad, d.left),
            top: on(top - pad, d.top),
            right: on(right + pad, d.left),
            bottom: on(bottom + pad, d.top),
        }
    };
    let stamp = p.what.stamp.map(|at| here(at, 0.0));
    let ring = stamp.and_then(|at| {
        let dots = kinds::opened(&p.bytes, p.width, d.scale)?;
        kinds::ring(&dots, Some(&at), d.scale)
    });
    let rings: Vec<Ring> = ring.into_iter().collect();
    let mut split = Split { owner: vec![0; d.data.len()], things: vec![p.what.kind], drawn: Vec::new() };
    take_lines(d, &rings, &mut split);
    if let Some(ring) = &ring {
        let words: Vec<Rect> = p.what.lost.iter().map(|at| here(*at, 1.0)).collect();
        let pens: Vec<Rect> = p.what.hand.iter().map(|at| here(*at, 1.0)).collect();
        let mut sure = take_words(d, ring, &words, &pens, &mut split);
        let signs: Vec<Rect> = p.what.beside.iter().chain(&p.what.hand).map(|at| here(*at, 2.0)).collect();
        sure &= take_beside(d, ring, &signs, &mut split);
        // What a pen wrote inside of the rim is still there when nothing at its place has left the stamp.
        let gone = |i: usize| split.owner[i] > 0 && split.things[usize::from(split.owner[i])] != Shows::Line;
        let left = |r: &Rect| (0..d.data.len()).any(|i| d.ink(i) && gone(i) && d.within(i, r));
        // Half of a name or of a signature is worse than a stamp that keeps all.
        if !sure || !pens.iter().all(left) {
            return None;
        }
    }
    if split.things.len() < 2 {
        return None;
    }
    if stamp.is_none() {
        take_rest(d, &mut split);
    }
    soften(d, &mut split);
    let mut out = std::mem::take(&mut split.drawn);
    let lines = !out.is_empty();
    for (n, kind) in split.things.iter().enumerate().filter(|(n, _)| !(lines && *n == 1)) {
        let part = d.part(|i| usize::from(split.owner[i]) == n);
        let mut part = part.and_then(|d| d.picture(*kind));
        if let Some(part) = part.as_mut().filter(|_| n == 0) {
            part.what.stamp = p.what.stamp;
        }
        out.extend(part);
    }
    Some(out)
}

fn at(p: &Picture) -> Option<Rect> {
    let Place::OnPage { left, top, .. } = p.place else { return None };
    Some(Rect { left, top, right: left + p.width, bottom: top + p.height })
}

/// Joins the pictures that belong together, `one` says which.
fn gather(pictures: &mut Vec<Picture>, one: impl Fn(&Picture, &Picture) -> bool) {
    let mut i = 0;
    while i < pictures.len() {
        let mut j = i + 1;
        while j < pictures.len() {
            let both = one(&pictures[i], &pictures[j]).then(|| {
                let (a, b) = (Dots::of(&pictures[i])?, Dots::of(&pictures[j])?);
                let kinds = [pictures[i].what.kind, pictures[j].what.kind];
                let first = [Shows::Stamp, Shows::Signature, Shows::Hand].into_iter().find(|k| kinds.contains(k));
                let mut p = a.with(&b)?.picture(first.unwrap_or(kinds[0]))?;
                let (one, other) = (&pictures[i].what, &pictures[j].what);
                let both = |a: &[[i16; 4]], b: &[[i16; 4]]| [a, b].concat();
                p.what = Content {
                    kind: p.what.kind,
                    lost: both(&one.lost, &other.lost),
                    hand: both(&one.hand, &other.hand),
                    beside: both(&one.beside, &other.beside),
                    stamp: one.stamp,
                    ink: None,
                };
                Some(p)
            });
            if let Some(Some(p)) = both {
                pictures[i] = p;
                pictures.remove(j);
                j = i + 1;
            } else {
                j += 1;
            }
        }
        i += 1;
    }
}

/// Were both drawn by one coloured pen? `grey`: what a scan without colours says.
fn same_pen(a: &Picture, b: &Picture, grey: bool) -> bool {
    let pen = |p: &Picture| Dots::of(p).map(|d| d.pen());
    match (pen(a), pen(b)) {
        (Some(Some(a)), Some(Some(b))) => off(a, b) < 0.03,
        (Some(None), Some(None)) => grey,
        _ => false,
    }
}

/// As high as a row at most.
const ROW: f32 = 40.0;

/// Pieces of one stamp are one thing, and so are the words of a row written by hand.
fn one_thing(a: &Picture, b: &Picture) -> bool {
    let (Some(r), Some(s)) = (at(a), at(b)) else { return false };
    if a.what.stamp.is_some() || b.what.stamp.is_some() {
        return a.what.stamp == b.what.stamp;
    }
    let row = |p: &Picture| matches!(p.what.kind, Shows::Hand | Shows::Unread | Shows::Picture) && p.height < ROW;
    let low = a.height.min(b.height);
    let common = r.bottom.min(s.bottom) - r.top.max(s.top);
    let gap = r.left.max(s.left) - r.right.min(s.right);
    let hand = [a.what.kind, b.what.kind].contains(&Shows::Hand);
    row(a) && row(b) && common > 0.6 * low && gap < low && same_pen(a, b, hand)
}

/// The flourish under a signature belongs to it.
fn one_signature(a: &Picture, b: &Picture) -> bool {
    let (Some(r), Some(s)) = (at(a), at(b)) else { return false };
    let kinds = [a.what.kind, b.what.kind];
    // The line to sign on was taken out of it, and that has broken it.
    let level = r.bottom.min(s.bottom) - r.top.max(s.top) > 0.4 * a.height.min(b.height);
    let by = if level && kinds == [Shows::Signature; 2] { 14.0 } else { 6.0 };
    let near = r.left < s.right + by && s.left < r.right + by && r.top < s.bottom + 6.0 && s.top < r.bottom + 6.0;
    let pen = |k: &Shows| matches!(k, Shows::Signature | Shows::Picture);
    kinds.contains(&Shows::Signature) && kinds.iter().all(pen) && near && same_pen(a, b, true)
}

/// A frame around the whole sheet was laid out as the borders of a table. As a thing of its own it can be removed.
fn frame(t: &mut Table, size: (f32, f32)) -> Vec<Picture> {
    let Some([x, y]) = t.at.filter(|_| t.on_page.is_none()) else { return vec![] };
    let heights: Vec<f32> = t.heights.iter().map(|h| h + 0.5).collect();
    let (wide, high) = (t.widths.iter().sum::<f32>(), heights.iter().sum::<f32>());
    if wide < 0.6 * size.0 || high < 0.6 * size.1 || heights.len() != t.rows.len() {
        return vec![];
    }
    // One place holds all there is, the others are the room between two lines.
    let main = |steps: &[f32], all: f32| {
        let n = steps.iter().position(|v| *v > 0.9 * all)?;
        let from = steps[..n].iter().sum::<f32>();
        Some((n, from, from + steps[n]))
    };
    let (Some((column, left, right)), Some((row, top, bottom))) = (main(&t.widths, wide), main(&heights, high)) else {
        return vec![];
    };
    let simple = t.rows.iter().all(|r| r.len() == t.widths.len());
    let wrote = t.rows.iter().flatten().filter(|c| !c.blocks.is_empty()).count();
    if !simple || wrote != 1 || t.rows.iter().flatten().any(|c| c.shade.is_some()) {
        return vec![];
    }
    let cell = &t.rows[row][column];
    let [Some(edge), Some(_), Some(_), Some(_)] = cell.borders else { return vec![] };
    if cell.blocks.is_empty() {
        return vec![];
    }
    let mut round = vec![Rect { left: x, top: y, right: x + wide, bottom: y + high }];
    if t.widths.len() + t.rows.len() > 2 {
        round.push(Rect { left: x + left, top: y + top, right: x + right, bottom: y + bottom });
    }
    t.rows.iter_mut().flatten().for_each(|c| c.borders = Default::default());
    round.into_iter().map(|r| drawn(Shows::Frame, r, Ink { color: edge.color, width: edge.width })).collect()
}

/// The things on a sheet of `size`, each alone and each with its kind.
pub(crate) fn things(blocks: &mut Vec<Block>, size: (f32, f32)) {
    let mut pictures: Vec<Picture> = Vec::new();
    blocks.retain_mut(|b| match b {
        Block::Picture(p) if matches!(p.place, Place::OnPage { .. }) => {
            pictures.push(p.clone());
            false
        }
        _ => true,
    });
    gather(&mut pictures, one_thing);
    // The search for rows takes a short stroke for one too. It is a picture until something says more.
    let word = |p: &Picture| p.width > 2.2 * p.height;
    for p in pictures.iter_mut().filter(|p| p.what.kind == Shows::Hand && !word(p)) {
        p.what.kind = Shows::Picture;
    }
    let mut out: Vec<Picture> =
        blocks.iter_mut().flat_map(|b| if let Block::Table(t) = b { frame(t, size) } else { vec![] }).collect();
    for p in pictures {
        let whole = p.width > 0.7 * size.0 && p.height > 0.7 * size.1;
        match Dots::of(&p).and_then(|d| split(&p, &d)) {
            Some(parts) => out.extend(parts),
            None => out.push(p),
        }
        if whole
            && let Some(last) = out.last_mut()
            && last.what.kind == Shows::Decoration
            && last.width > 0.7 * size.0
        {
            last.what.kind = Shows::Frame;
        }
    }
    // Whoever removes a stamp has to know what goes with it.
    for p in out.iter_mut().filter(|p| p.what.kind == Shows::Stamp) {
        let more = [&p.what.lost, &p.what.hand, &p.what.beside].iter().any(|l| !l.is_empty());
        let beyond = p.what.stamp.zip(at(p)).is_some_and(|(s, at)| {
            let at = spot(&at);
            at[0] < s[0] - 8 || at[1] < s[1] - 8 || at[2] > s[2] + 8 || at[3] > s[3] + 8
        });
        if more || beyond {
            p.what.kind = Shows::Melted;
        }
    }
    let mut near = Vec::new();
    plain::texts(blocks, &mut near);
    for p in &mut out {
        let Some(at) = at(p).map(|r| spot(&r)) else { continue };
        // A short word of a pen, «19», is nobody's name.
        if p.what.kind != Shows::Signature && p.width < 40.0 && Dots::of(p).is_some_and(|d| d.pen().is_some()) {
            continue;
        }
        if plain::signs(p.what.kind, at, &near) {
            p.what.kind = Shows::Signature;
        }
    }
    gather(&mut out, one_signature);
    // A pen that goes on in a row of print filled the row in.
    for p in
        out.iter_mut().filter(|p| matches!(p.what.kind, Shows::Unread | Shows::Picture) && p.height < ROW && word(p))
    {
        let Some(at) = at(p).map(|r| spot(&r)) else { continue };
        let level = |o: [i16; 4]| 2 * (o[3].min(at[3]) - o[1].max(at[1])) > o[3] - o[1];
        let beside = near.iter().filter(|p| p.runs.iter().any(|r| !r.text.trim().is_empty()));
        if beside.filter_map(|p| p.origin.at).any(level) && Dots::of(p).is_some_and(|d| d.pen().is_some()) {
            p.what.kind = Shows::Hand;
        }
    }
    blocks.splice(0..0, out.into_iter().map(Block::Picture));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Cell, Edge, Origin, Para, Run, Style};

    const SCALE: f32 = 200.0 / 72.0;

    type Drawing<'a> = ([u8; 3], &'a dyn Fn(f32, f32) -> bool);

    fn sheet(width: usize, height: usize, inks: &[Drawing]) -> Dots {
        let dot = |i: usize| {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            let ink = inks.iter().find(|(_, on)| on(x, y));
            ink.map_or([255, 255, 255, 0], |([r, g, b], _)| [*r, *g, *b, 255])
        };
        Dots { width, height, data: (0..width * height).map(dot).collect(), scale: SCALE, left: 100.0, top: 50.0 }
    }

    fn ink(p: &Picture) -> usize {
        // A drawn line has no dots.
        let Some(d) = Dots::of(p) else { return 0 };
        (0..d.data.len()).filter(|&i| d.ink(i)).count()
    }

    fn kinds(blocks: &[Block]) -> Vec<Shows> {
        let kind = |b: &Block| if let Block::Picture(p) = b { Some(p.what.kind) } else { None };
        blocks.iter().filter_map(kind).collect()
    }

    fn row(text: &str, at: [i16; 4]) -> Block {
        let runs = vec![Run { text: text.into(), style: Style::default() }];
        Block::Para(Para { runs, origin: Origin { at: Some(at), ..Origin::default() }, ..Para::default() })
    }

    /// A stamp at 300, 450 that a signature and a line between two columns run into.
    fn crossed(sign: [u8; 3]) -> Dots {
        let ring = |x: f32, y: f32| {
            let far = (x - 300.0).hypot(y - 450.0);
            (far - 110.0).abs() < 3.0 || (far - 60.0).abs() < 2.0
        };
        let pen = |x: f32, y: f32| x < 230.0 && (y - 470.0 - 28.0 * (x / 14.0).sin()).abs() < 5.0;
        let line = |x: f32, y: f32| y < 420.0 && (x - 290.0).abs() < 1.5;
        sheet(420, 570, &[(sign, &pen), ([90, 80, 160], &ring), ([75, 100, 95], &line)])
    }

    #[test]
    fn a_stamp_a_signature_and_a_line_that_cross_are_three_things() {
        for sign in [[45, 58, 122], [90, 80, 160]] {
            let d = crossed(sign);
            let mut p = d.picture(Shows::Stamp).unwrap();
            let (x, y, r) = (100.0 + 300.0 / SCALE, 50.0 + 450.0 / SCALE, 111.0 / SCALE);
            p.what.stamp = Some(spot(&Rect { left: x - r, top: y - r, right: x + r, bottom: y + r }));
            let all = ink(&p);
            p.what.beside = vec![[100, 209, 175, 230]];
            let caption = [110, 244, 160, 252];
            let mut blocks = vec![Block::Picture(p), row("(подпись)", caption)];
            things(&mut blocks, (595.0, 842.0));
            let mut found = kinds(&blocks);
            if sign[0] == 90 {
                assert_eq!(found, [Shows::Melted], "no half of a signature is taken away");
                continue;
            }
            assert_eq!(found[0], Shows::Line, "what the others lie on comes first");
            found.sort_by_key(|k| format!("{k:?}"));
            assert_eq!(found, [Shows::Line, Shows::Signature, Shows::Stamp]);
            let mut sum = 0;
            for b in &blocks {
                let Block::Picture(p) = b else { continue };
                sum += ink(p);
                if p.what.kind == Shows::Signature {
                    // The whole stroke goes with it.
                    let end = (at(p).unwrap().right - 100.0) * SCALE;
                    assert!(end > 220.0, "{end}");
                }
            }
            // The line from 0 to 420 is three dots wide, and it is drawn.
            assert!((1100..=1280).contains(&(all - sum)), "every other dot is in one of them: {all} {sum}");
        }
    }

    #[test]
    fn a_removed_stamp_leaves_the_whole_date() {
        let ring = |x: f32, y: f32| {
            let far = (x - 200.0).hypot(y - 200.0);
            (far - 140.0).abs() < 3.0 || (far - 80.0).abs() < 3.0
        };
        let print = |x: f32, y: f32| (190.0..210.0).contains(&y) && (150.0..390.0).contains(&x) && x % 10.0 < 4.0;
        for ink_of_stamp in [[90, 80, 160], [120, 120, 120]] {
            let d = sheet(400, 400, &[([30, 30, 30], &print), (ink_of_stamp, &ring)]);
            let mut p = d.picture(Shows::Stamp).unwrap();
            p.what.stamp = Some([121, 71, 223, 173]);
            // Only what lies under the stamp is known as lost, the end of the row is ink beside it.
            p.what.lost = vec![[153, 117, 224, 127]];
            let all = ink(&p);
            let mut blocks = vec![Block::Picture(p)];
            things(&mut blocks, (595.0, 842.0));
            if ink_of_stamp[0] == ink_of_stamp[2] {
                assert_eq!(kinds(&blocks), [Shows::Melted], "without colours nothing is taken apart");
                continue;
            }
            let own = |b: &Block| if let Block::Picture(p) = b { (p.what.kind, ink(p)) } else { (Shows::Picture, 0) };
            let mut sizes: Vec<_> = blocks.iter().map(own).collect();
            sizes.sort_by_key(|s| s.1);
            assert_eq!(sizes.iter().map(|s| s.1).sum::<usize>(), all);
            assert_eq!(sizes.iter().map(|s| s.0).collect::<Vec<_>>(), [Shows::Unread, Shows::Stamp], "{sizes:?}");
            assert!((1880..2080).contains(&sizes[0].1), "{sizes:?}");
        }
    }

    #[test]
    fn a_number_is_not_cut_where_a_digit_looks_like_the_stamp() {
        let ring = |x: f32, y: f32| ((x - 200.0).hypot(y - 200.0) - 140.0).abs() < 3.0;
        let digit = |from: f32| move |x: f32, y: f32| (from..from + 12.0).contains(&x) && (190.0..210.0).contains(&y);
        let (one, two) = (digit(170.0), digit(190.0));
        let violet = [90, 80, 160];
        let d = sheet(400, 400, &[([30, 30, 30], &one), (violet, &two), (violet, &ring)]);
        let mut p = d.picture(Shows::Stamp).unwrap();
        p.what.stamp = Some([121, 71, 223, 173]);
        let (first, second) = ([161, 118, 166, 126], [168, 118, 173, 126]);
        // What a pen wrote there is told by the name of the stamp as well.
        for (lost, hand) in [(vec![first, second], vec![]), (vec![first], vec![second]), (vec![], vec![second])] {
            let mut p = p.clone();
            (p.what.lost, p.what.hand) = (lost, hand);
            let mut blocks = vec![Block::Picture(p)];
            things(&mut blocks, (595.0, 842.0));
            assert_eq!(kinds(&blocks), [Shows::Melted]);
        }
    }

    #[test]
    fn a_frame_is_one_thing_and_what_touches_it_another() {
        let edge = |x: f32, y: f32| {
            let on = |v: f32, at: f32| (v - at).abs() < 2.0;
            (on(x, 10.0) || on(x, 690.0)) && (8.0..=492.0).contains(&y)
                || (on(y, 10.0) || on(y, 490.0)) && (8.0..=692.0).contains(&x)
        };
        let pen = |x: f32, y: f32| (600.0..699.0).contains(&x) && (y - 300.0 - 30.0 * (x / 12.0).sin()).abs() < 5.0;
        let d = sheet(700, 500, &[([0, 0, 0], &edge), ([40, 60, 130], &pen)]);
        let whole = d.picture(Shows::Picture).unwrap();
        let all = ink(&whole);
        let mut blocks = vec![Block::Picture(whole)];
        things(&mut blocks, (595.0, 842.0));
        assert_eq!(kinds(&blocks), [Shows::Frame, Shows::Picture]);
        let (Block::Picture(frame), Block::Picture(pen)) = (&blocks[0], &blocks[1]) else { panic!("two things") };
        assert!(frame.bytes.is_empty() && (frame.width - 680.0 / SCALE).abs() < 1.0);
        // Four sides of three dots.
        let sides = all - ink(pen);
        assert!((6700..7100).contains(&sides), "{sides}");
    }

    #[test]
    fn letters_and_a_plain_stamp_hold_no_lines() {
        let ring = |x: f32, y: f32| ((x - 200.0).hypot(y - 200.0) - 190.0).abs() < 4.0;
        let d = sheet(400, 400, &[([90, 80, 160], &ring)]);
        let mut p = d.picture(Shows::Stamp).unwrap();
        p.what.stamp = Some([102, 52, 242, 192]);
        let mut blocks = vec![Block::Picture(p)];
        things(&mut blocks, (595.0, 842.0));
        assert_eq!(kinds(&blocks), [Shows::Stamp]);
        let feet =
            |x: f32, y: f32| y > 5.0 && y < 30.0 && x % 20.0 < 5.0 || (30.0..34.0).contains(&y) && x % 20.0 < 11.0;
        assert_eq!(sheet(400, 40, &[([0, 0, 0], &feet)]).strokes(), []);
    }

    #[test]
    fn a_row_by_hand_is_one_picture() {
        let words = |from: f32| {
            let pen = move |x: f32, y: f32| (y - 20.0 - 12.0 * (x / 9.0).sin()).abs() < 4.0;
            let mut d = sheet(120, 40, &[([40, 60, 130], &pen)]);
            d.left = from;
            Block::Picture(d.picture(Shows::Hand).unwrap())
        };
        let mut blocks = vec![words(100.0), words(140.0), words(400.0)];
        things(&mut blocks, (595.0, 842.0));
        assert_eq!(kinds(&blocks), [Shows::Hand, Shows::Hand]);
    }

    #[test]
    fn the_frame_of_a_sheet_leaves_the_table() {
        let borders = [Some(Edge::THIN); 4];
        let cell = |blocks| Cell { span: 1, blocks, borders, ..Cell::default() };
        let text = vec![row("Свидетельство", [200, 100, 300, 112])];
        let table = |rows: Vec<Vec<Cell>>, widths: Vec<f32>, heights| {
            vec![Block::Table(Table { widths, rows, heights, at: Some([30.0, 30.0]), ..Table::default() })]
        };
        let edge = || vec![cell(vec![]), cell(vec![])];
        let mut blocks =
            table(vec![vec![cell(text.clone()), cell(vec![])], edge()], vec![530.0, 4.0], vec![775.0, 3.5]);
        things(&mut blocks, (595.0, 842.0));
        assert_eq!(kinds(&blocks), [Shows::Frame; 2], "a double one");
        let Some(Block::Table(t)) = blocks.last() else { panic!("the text stays") };
        assert!(t.rows.iter().flatten().all(|c| c.borders == [None; 4]) && t.rows[0][0].blocks.len() == 1);
        // A form keeps its borders.
        let mut form = table(vec![vec![cell(text.clone()), cell(text)]], vec![270.0, 270.0], vec![780.0]);
        things(&mut form, (595.0, 842.0));
        assert_eq!(kinds(&form), []);
    }
}
