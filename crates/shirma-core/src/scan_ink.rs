//! What on the sheet is print and what is not: coloured ink, straight rules, and everything that was not read.
//!
//! Whatever nobody could read is cut out as a picture and put back at its place: a stamp, a signature, handwriting.

use crate::blocks::{Color, Content, Format, Picture as Cut, Place};
use crate::ocr::{Light, Picture};
use crate::pdf::Rect;
use image::ImageEncoder;

/// A straight rule in pixels. `flat` runs across the sheet, otherwise down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rule {
    pub left: usize,
    pub right: usize,
    pub top: usize,
    pub bottom: usize,
    pub flat: bool,
}

/// Stamps and pens are blue or violet; printed text is black. The colour of paper is taken out first.
pub(crate) struct Paint {
    paper: Vec<[f32; 3]>,
    across: usize,
}

impl Paint {
    const SQUARE: usize = 48;

    pub(crate) fn of(picture: &Picture) -> Self {
        let mut paper = Vec::new();
        for top in (0..picture.height).step_by(Self::SQUARE) {
            for left in (0..picture.width).step_by(Self::SQUARE) {
                let mut all: [Vec<u8>; 3] = Default::default();
                for y in (top..(top + Self::SQUARE).min(picture.height)).step_by(3) {
                    for x in (left..(left + Self::SQUARE).min(picture.width)).step_by(3) {
                        let i = (y * picture.width + x) * 3;
                        (0..3).for_each(|c| all[c].push(picture.data[i + c]));
                    }
                }
                paper.push(all.map(|mut v| {
                    v.sort_unstable();
                    f32::from(v[v.len() * 4 / 5]).max(1.0)
                }));
            }
        }
        Self { paper, across: picture.width.div_ceil(Self::SQUARE) }
    }

    pub(crate) fn paper(&self, x: usize, y: usize) -> [f32; 3] {
        self.paper[y / Self::SQUARE * self.across + x / Self::SQUARE]
    }

    /// The same sheet in an even light: shadows go, the paper becomes white.
    pub(crate) fn evened(&self, picture: &Picture) -> Picture {
        let (across, down) = (self.across as isize, self.paper.len().div_ceil(self.across) as isize);
        let near = |x: isize, y: isize| {
            let all = (y - 1..=y + 1).flat_map(move |y| (x - 1..=x + 1).map(move |x| (x, y)));
            all.filter(move |(x, y)| (0..across).contains(x) && (0..down).contains(y))
        };
        let at =
            |v: &[[f32; 3]], x: isize, y: isize| v[(y.clamp(0, down - 1) * across + x.clamp(0, across - 1)) as usize];
        // A dark logo is not a shadow: around it there is light paper.
        let light: Vec<[f32; 3]> = (0..across * down)
            .map(|i| {
                let all = near(i % across, i / across).map(|(x, y)| at(&self.paper, x, y));
                all.fold([1.0f32; 3], |a, b| std::array::from_fn(|c| a[c].max(b[c])))
            })
            .collect();
        let mut out = picture.clone();
        for y in 0..picture.height {
            for x in 0..picture.width {
                let place = |v: usize| (v as f32 + 0.5) / Self::SQUARE as f32 - 0.5;
                let (px, py) = (place(x), place(y));
                let (x0, y0) = (px.floor(), py.floor());
                let (fx, fy) = (px - x0, py - y0);
                let (x0, y0) = (x0 as isize, y0 as isize);
                let corners =
                    [at(&light, x0, y0), at(&light, x0 + 1, y0), at(&light, x0, y0 + 1), at(&light, x0 + 1, y0 + 1)];
                for c in 0..3 {
                    let above = corners[0][c] * (1.0 - fx) + corners[1][c] * fx;
                    let below = corners[2][c] * (1.0 - fx) + corners[3][c] * fx;
                    let paper = above * (1.0 - fy) + below * fy;
                    let i = (y * picture.width + x) * 3 + c;
                    out.data[i] = (f32::from(picture.data[i]) / paper * 252.0).min(255.0) as u8;
                }
            }
        }
        out
    }

    /// Blue, green, red as shares of the paper.
    fn share(&self, picture: &Picture, x: usize, y: usize) -> [f32; 3] {
        let (i, paper) = ((y * picture.width + x) * 3, self.paper(x, y));
        std::array::from_fn(|c| (f32::from(picture.data[i + c]) / paper[c]).min(1.0))
    }

    /// What the ink here takes out of the light. Black takes everything alike, however pale it is; a scanner
    /// draws a red rim on one side of a black letter and a blue one on the other, so the neighbours count too.
    pub(crate) fn coloured(&self, picture: &Picture, x: usize, y: usize) -> bool {
        let dark = |p: [f32; 3]| 1.0 - p.iter().copied().fold(1.0, f32::min);
        if dark(self.share(picture, x, y)) < 0.16 {
            return false;
        }
        let mut sum = [0.0; 3];
        for ny in y.saturating_sub(2)..=(y + 2).min(picture.height - 1) {
            for nx in x.saturating_sub(2)..=(x + 2).min(picture.width - 1) {
                let p = self.share(picture, nx, ny);
                if dark(p) > 0.1 {
                    (0..3).for_each(|c| sum[c] += 1.0 - p[c]);
                }
            }
        }
        let most = sum.iter().copied().fold(0.0, f32::max);
        let least = sum.iter().copied().fold(f32::MAX, f32::min);
        most - least > 0.24 * most
    }

    /// The sheet without coloured ink, and where that ink is.
    pub(crate) fn without(&self, picture: &Picture) -> (Picture, Vec<bool>) {
        let (w, h) = (picture.width, picture.height);
        let own: Vec<bool> = (0..w * h).map(|i| self.coloured(picture, i % w, i / w)).collect();
        let mut out = picture.clone();
        for y in 0..h {
            for x in 0..w {
                // The pale rim of a stroke belongs to it.
                let near = own[y * w + x] || {
                    let p = self.share(picture, x, y);
                    p.iter().copied().fold(1.0, f32::min) > 0.6
                        && (y.saturating_sub(1)..=(y + 1).min(h - 1))
                            .any(|y| (x.saturating_sub(1)..=(x + 1).min(w - 1)).any(|x| own[y * w + x]))
                };
                if near {
                    // Coloured ink lets one of the three colours through, black print under it does not.
                    let (paper, share) = (self.paper(x, y), self.share(picture, x, y));
                    let pale = (share.iter().copied().fold(0.0, f32::max) / 0.6).min(1.0);
                    (0..3).for_each(|c| out.data[(y * w + x) * 3 + c] = (paper[c] * pale) as u8);
                }
            }
        }
        (out, own)
    }

    /// The colour of the ink in this box; `None` for black and grey.
    pub(crate) fn ink(&self, picture: &Picture, light: &Light, area: &Rect) -> Option<Color> {
        let (mut sum, mut n, mut own) = ([0.0; 3], 0.0, 0.0);
        for y in area.top as usize..(area.bottom as usize).min(picture.height) {
            for x in area.left as usize..(area.right as usize).min(picture.width) {
                if light.dark(picture, x, y) {
                    let p = self.share(picture, x, y);
                    (0..3).for_each(|c| sum[c] += p[c]);
                    n += 1.0;
                    own += f32::from(self.coloured(picture, x, y));
                }
            }
        }
        (n > 0.0 && own / n > 0.5).then(|| [2, 1, 0].map(|c| (sum[c] / n * 255.0 * 0.85) as u8))
    }
}

/// The fold of an open booklet throws a shadow from the top of the sheet to its bottom. It goes, the ink stays.
pub(crate) fn without_fold(picture: &Picture) -> Option<Picture> {
    let (w, h) = (picture.width, picture.height);
    if w < 200 || h < 200 {
        return None;
    }
    let bright = |x: usize| {
        let mut v: Vec<u8> = (0..h).step_by(5).map(|y| picture.grey(x, y)).collect();
        let n = v.len() * 8 / 10;
        f32::from(*v.select_nth_unstable(n).1)
    };
    let all: Vec<f32> = (0..w).map(bright).collect();
    let mut sorted = all.clone();
    sorted.sort_by(f32::total_cmp);
    let paper = sorted[w * 6 / 10].max(1.0);
    // The dark edges of a scan are something else.
    let rim = w / 12;
    let share: Vec<f32> = (0..w)
        .map(|x| {
            let near = &all[x.saturating_sub(2)..(x + 3).min(w)];
            let own = near.iter().sum::<f32>() / near.len() as f32 / paper;
            if x < rim || x + rim > w || own > 0.97 { 1.0 } else { own.max(0.2) }
        })
        .collect();
    if !share.iter().any(|v| *v < 0.93) {
        return None;
    }
    let mut out = picture.clone();
    for y in 0..h {
        for x in (0..w).filter(|x| share[*x] < 1.0) {
            for v in &mut out.data[(y * w + x) * 3..(y * w + x) * 3 + 3] {
                *v = (f32::from(*v) / share[x]).min(255.0) as u8;
            }
        }
    }
    Some(out)
}

/// An area painted in one colour: the ground of a table cell or of a heading. Pixels, and blue, green, red.
pub(crate) struct Fill {
    pub colour: [f32; 3],
    squares: Vec<(usize, usize)>,
}

impl Fill {
    const SQUARE: usize = 8;

    /// Letters on such a ground are white.
    pub(crate) fn dark(&self) -> bool {
        self.colour.iter().sum::<f32>() < 3.0 * 140.0
    }

    /// Rules along the sides of the painted area.
    pub(crate) fn edges(&self, scale: f32) -> Vec<Rule> {
        let mut out = Vec::new();
        for flat in [true, false] {
            for low in [true, false] {
                // The outermost square of every column or row; the holes that letters leave inside do not count.
                let mut ends = std::collections::BTreeMap::<usize, usize>::new();
                for &(x, y) in &self.squares {
                    let (place, at) = if flat { (x, y) } else { (y, x) };
                    let end = ends.entry(place).or_insert(at);
                    *end = if low { at.min(*end) } else { at.max(*end) };
                }
                let mut side: Vec<(usize, usize)> = ends.into_iter().map(|(place, at)| (at, place)).collect();
                side.sort_unstable();
                for run in side.chunk_by(|a, b| a.0 == b.0 && b.1 - a.1 < 3) {
                    let (from, to) = (run[0].1 * Self::SQUARE, (run[run.len() - 1].1 + 1) * Self::SQUARE);
                    if ((to - from) as f32) < 24.0 * scale {
                        continue;
                    }
                    let at = if low { run[0].0 * Self::SQUARE } else { (run[0].0 + 1) * Self::SQUARE };
                    out.push(if flat {
                        Rule { left: from, right: to, top: at, bottom: at + 1, flat }
                    } else {
                        Rule { left: at, right: at + 1, top: from, bottom: to, flat }
                    });
                }
            }
        }
        out
    }

    /// How much of this box is painted.
    pub(crate) fn share(&self, area: &Rect) -> f32 {
        let size = Self::SQUARE as f32;
        let inside = |v: usize, from: f32, to: f32| {
            let middle = (v as f32 + 0.5) * size;
            middle > from && middle < to
        };
        let own =
            self.squares.iter().filter(|(x, y)| inside(*x, area.left, area.right) && inside(*y, area.top, area.bottom));
        own.count() as f32 * size * size / ((area.right - area.left) * (area.bottom - area.top)).max(1.0)
    }
}

/// Finds painted grounds and gives the sheet without them: the letters there become black on white.
pub(crate) fn fills(picture: &Picture, skip: &[Rect], scale: f32) -> (Vec<Fill>, Option<Picture>) {
    const SIDE: usize = Fill::SQUARE;
    let (across, down) = (picture.width / SIDE, picture.height / SIDE);
    let pixel = |x: usize, y: usize| {
        let i = (y * picture.width + x) * 3;
        [0, 1, 2].map(|c| f32::from(picture.data[i + c]))
    };
    let far = |a: [f32; 3], b: [f32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max);
    // The usual colour of a square, if it has one.
    let ground = |i: usize| {
        let (left, top) = (i % across * SIDE, i / across * SIDE);
        let points = (top..top + SIDE).flat_map(|y| (left..left + SIDE).map(move |x| (x, y)));
        let all: Vec<[f32; 3]> = points.map(|(x, y)| pixel(x, y)).collect();
        let middle: [f32; 3] = std::array::from_fn(|c| {
            let mut v: Vec<f32> = all.iter().map(|p| p[c]).collect();
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        });
        let near = all.iter().filter(|p| far(**p, middle) < 24.0).count();
        (near * 10 > all.len() * 6).then_some(middle)
    };
    let squares: Vec<Option<[f32; 3]>> = (0..across * down).map(ground).collect();
    let mut bright: Vec<f32> = squares.iter().flatten().map(|c| c.iter().sum::<f32>() / 3.0).collect();
    if bright.is_empty() {
        return (Vec::new(), None);
    }
    bright.sort_by(f32::total_cmp);
    let paper = bright[bright.len() * 3 / 4];
    let painted = |i: usize| squares[i].filter(|c| c.iter().sum::<f32>() / 3.0 < paper * 0.9);
    let mut seen = vec![false; squares.len()];
    let mut found: Vec<Fill> = Vec::new();
    for start in 0..squares.len() {
        if seen[start] || painted(start).is_none() {
            continue;
        }
        seen[start] = true;
        let (mut own, mut next) = (vec![start], 0);
        let mut sum = [0.0f32; 3];
        let first = squares[start].unwrap_or_default();
        while next < own.len() {
            let i = own[next];
            next += 1;
            let colour = squares[i].unwrap_or_default();
            (0..3).for_each(|c| sum[c] += colour[c]);
            let (x, y) = (i % across, i / across);
            let sides = [
                (x > 0, i.wrapping_sub(1)),
                (x + 1 < across, i + 1),
                (y > 0, i.wrapping_sub(across)),
                (y + 1 < down, i + across),
            ];
            for (_, n) in sides.into_iter().filter(|s| s.0) {
                if !seen[n] && painted(n).is_some_and(|c| far(c, colour) < 20.0 && far(c, first) < 36.0) {
                    seen[n] = true;
                    own.push(n);
                }
            }
        }
        let xs = || own.iter().map(|i| i % across);
        let ys = || own.iter().map(|i| i / across);
        let (Some(x0), Some(x1), Some(y0), Some(y1)) = (xs().min(), xs().max(), ys().min(), ys().max()) else {
            continue;
        };
        let (wide, high) = ((x1 + 1 - x0) as f32 * SIDE as f32 / scale, (y1 + 1 - y0) as f32 * SIDE as f32 / scale);
        let full = own.len() as f32 / ((x1 + 1 - x0) * (y1 + 1 - y0)) as f32;
        let area = [x0, y0, x1 + 1, y1 + 1].map(|v| (v * SIDE) as f32);
        let area = Rect { left: area[0], top: area[1], right: area[2], bottom: area[3] };
        let middle = (area.left.midpoint(area.right), area.top.midpoint(area.bottom));
        let picture =
            skip.iter().any(|s| middle.0 > s.left && middle.0 < s.right && middle.1 > s.top && middle.1 < s.bottom);
        // A shadow or the dark rim of a scan reaches the edge of the sheet.
        let edge = x0 < 2 || y0 < 2 || x1 + 3 > across || y1 + 3 > down;
        let tall = high > 0.4 * (down * SIDE) as f32 / scale;
        if picture || edge || tall || wide < 18.0 || high < 8.0 || full < 0.45 {
            continue;
        }
        let colour = sum.map(|v| v / own.len() as f32);
        found.push(Fill { colour, squares: own.iter().map(|i| (i % across, i / across)).collect() });
    }
    // Letters leave holes in the ground; the squares between two painted ones belong to it.
    for f in &mut found {
        let (mut rows, mut more) = (std::collections::BTreeMap::<usize, Vec<usize>>::new(), Vec::new());
        f.squares.iter().for_each(|(x, y)| rows.entry(*y).or_default().push(*x));
        for (y, mut xs) in rows {
            xs.sort_unstable();
            for w in xs.windows(2).filter(|w| ((w[1] - w[0]) * SIDE) as f32 / scale < 60.0) {
                more.extend((w[0] + 1..w[1]).map(|x| (x, y)));
            }
        }
        f.squares.extend(more);
    }
    if found.is_empty() {
        return (found, None);
    }
    let mut out = picture.clone();
    let mut done = vec![false; across * down];
    for f in &found {
        let mut around: Vec<(usize, usize, bool)> = f.squares.iter().map(|(x, y)| (*x, *y, true)).collect();
        for (x, y) in &f.squares {
            for ny in y.saturating_sub(1)..=(y + 1).min(down - 1) {
                around.extend((x.saturating_sub(1)..=(x + 1).min(across - 1)).map(|nx| (nx, ny, false)));
            }
        }
        for (x, y, inner) in around {
            if std::mem::replace(&mut done[y * across + x], true) {
                continue;
            }
            for py in y * SIDE..(y + 1) * SIDE {
                for px in x * SIDE..(x + 1) * SIDE {
                    let p = pixel(px, py);
                    let to = (py * picture.width + px) * 3;
                    let lighter = p.iter().sum::<f32>() > f.colour.iter().sum::<f32>();
                    if !inner && lighter {
                        // Beside the ground there is paper; only its soft edge has to go.
                        if far(p, f.colour) < 0.7 * (paper - f.colour.iter().fold(255.0, |a: f32, b| a.min(*b))) {
                            (0..3).for_each(|c| out.data[to + c] = paper as u8);
                        }
                        continue;
                    }
                    let mean = |v: [f32; 3]| v.iter().sum::<f32>() / 3.0;
                    for c in 0..3 {
                        // How much ink there is, and how much of it is only the grain of the paint.
                        let (ink, grain) = if f.dark() && lighter {
                            ((mean(p) - mean(f.colour)) / (paper - mean(f.colour)).max(1.0), 0.2)
                        } else if f.dark() {
                            // A black border beside a dark ground.
                            (2.0 * (1.0 - mean(p) / mean(f.colour).max(1.0)), 0.35)
                        } else {
                            (1.0 - p[c] / f.colour[c].max(1.0), 0.15)
                        };
                        let share = 1.0 - if ink < grain { 0.0 } else { (ink * 1.2).min(1.0) };
                        out.data[to + c] = (share * paper).min(255.0) as u8;
                    }
                }
            }
        }
    }
    (found, Some(out))
}

/// Long straight strokes, whole pixels. `scale` is pixels per point.
pub(crate) fn rules(picture: &Picture, light: &Light, paint: &Paint, scale: f32) -> Vec<Rule> {
    let (w, h) = (picture.width, picture.height);
    let dark: Vec<bool> = (0..w * h).map(|i| light.dark(picture, i % w, i / w)).collect();
    let px = |points: f32| (points * scale) as usize;
    let across: Vec<Rule> = runs(w, h, px(22.0), 120, |x, y| dark[y * w + x])
        .into_iter()
        .map(|[left, right, top, bottom]| Rule { left, right, top, bottom, flat: true })
        .collect();
    let down = runs(h, w, px(13.0), 60, |y, x| dark[y * w + x]).into_iter().map(|[top, bottom, left, right]| Rule {
        left,
        right,
        top,
        bottom,
        flat: false,
    });
    // Short coloured strokes are pieces of stamps and signatures; a form printed in colour has long ones.
    let pen = |r: &Rule| {
        let long = (r.right - r.left).max(r.bottom - r.top);
        let (x, y) = (r.left.midpoint(r.right), r.top.midpoint(r.bottom));
        let hits = (0..=long)
            .step_by(2)
            .filter(|&i| {
                let (x, y) = if r.flat { (r.left + i, y) } else { (x, r.top + i) };
                let around = |v: usize, end: usize| v.saturating_sub(1)..=(v + 1).min(end - 1);
                around(y, h).any(|y| around(x, w).any(|x| paint.coloured(picture, x, y)))
            })
            .count();
        long < px(150.0) && hits * 4 > long
    };
    // The feet of small letters stand in a row too, but between letters there is light.
    let whole = |r: &Rule| {
        let mut along: Vec<f32> = if r.flat {
            let rows = || r.top.saturating_sub(1)..=(r.bottom + 1).min(h - 1);
            (r.left..=r.right).map(|x| rows().map(|y| light.share(picture, x, y)).fold(1.0, f32::min)).collect()
        } else {
            let columns = || r.left.saturating_sub(1)..=(r.right + 1).min(w - 1);
            (r.top..=r.bottom).map(|y| columns().map(|x| light.share(picture, x, y)).fold(1.0, f32::min)).collect()
        };
        along.sort_by(f32::total_cmp);
        let (usual, worst) = (along[along.len() / 2], along[along.len() * 9 / 10]);
        1.0 - worst > 0.55 * (1.0 - usual)
    };
    // Small blurred print makes a stripe too, but a thick and uneven one.
    let thin = |r: &Rule| {
        if !r.flat {
            return true;
        }
        let middle = r.top.midpoint(r.bottom);
        let mut high: Vec<usize> = (r.left..=r.right)
            .step_by(2)
            .map(|x| {
                let up = (1..12).take_while(|d| middle >= *d && dark[(middle - d) * w + x]).count();
                up + (0..12).take_while(|d| middle + d < h && dark[(middle + d) * w + x]).count()
            })
            .collect();
        high.sort_unstable();
        let at = |share: usize| high[high.len() * share / 100];
        at(50) <= 6 || at(85) - at(15) <= 3
    };
    across
        .into_iter()
        .chain(down)
        .filter(|r| whole(r) && thin(r) && !pen(r) && !ends_sheet([r.left, r.right, r.top, r.bottom], picture, scale))
        .collect()
}

/// Is this stroke the edge of the paper itself, with the glass of the scanner or a table behind it? `at`: left, right,
/// top and bottom.
fn ends_sheet(at: [usize; 4], picture: &Picture, scale: f32) -> bool {
    let (w, h) = (picture.width, picture.height);
    let [left, right, top, bottom] = at;
    let flat = right - left > bottom - top;
    let (low, high, end) = if flat { (top, bottom, h) } else { (left, right, w) };
    let near = (24.0 * scale) as usize;
    let room = (2.5 * scale) as usize;
    if low > near && high + near < end || low < room + 2 || high + room + 2 >= end {
        return false;
    }
    let mean = |from: usize, to: usize| {
        let (xs, ys) = if flat { (left..right + 1, from..to) } else { (from..to, top..bottom + 1) };
        let (mut sum, mut n) = (0.0, 0);
        for y in ys.start..ys.end.min(h) {
            for x in xs.start..xs.end.min(w) {
                sum += f32::from(picture.grey(x, y));
                n += 1;
            }
        }
        sum / n.max(1) as f32
    };
    let (before, after) = (mean(low - room - 1, low - 1), mean(high + 2, high + 2 + room));
    let (outer, inner) = if low <= near { (before, after) } else { (after, before) };
    outer < 0.9 * inner
}

/// Wipes rules off the sheet, so that they are not read as letters.
pub(crate) fn erase(picture: &mut Picture, paint: &Paint, rules: &[Rule]) {
    let (w, h) = (picture.width, picture.height);
    for r in rules {
        let (xs, ys) = (r.left.saturating_sub(2)..(r.right + 3).min(w), r.top.saturating_sub(2)..(r.bottom + 3).min(h));
        // A stamp over a black rule stays whole.
        let colour: Vec<bool> = ys
            .clone()
            .flat_map(|y| xs.clone().map(move |x| (x, y)))
            .map(|(x, y)| paint.coloured(picture, x, y))
            .collect();
        let own = colour.iter().filter(|c| **c).count() * 2 > colour.len();
        for (j, y) in ys.enumerate() {
            for (i, x) in xs.clone().enumerate() {
                if !own && colour[j * xs.len() + i] {
                    continue;
                }
                let paper = paint.paper(x, y);
                (0..3).for_each(|c| picture.data[(y * w + x) * 3 + c] = paper[c] as u8);
            }
        }
    }
}

/// Long dark segments along the first axis: `[start, end, top, bottom]`.
fn runs(long: usize, short: usize, least: usize, slack: usize, dark: impl Fn(usize, usize) -> bool) -> Vec<[usize; 4]> {
    let mut out: Vec<[usize; 4]> = Vec::new();
    for s in 0..short {
        let (mut start, mut last) = (None, 0);
        for l in 0..=long {
            // A slightly slanted line moves to the neighbouring row.
            let on = l < long && (s.saturating_sub(1)..=(s + 1).min(short - 1)).any(|s| dark(l, s));
            if on {
                start.get_or_insert(l);
                last = l;
            } else if let Some(from) = start
                && (l >= long || l > last + 3)
            {
                start = None;
                if last - from >= least {
                    match out.iter_mut().find(|r| r[3] + 2 >= s && from <= r[1] + 8 && last + 8 >= r[0]) {
                        Some(r) => *r = [r[0].min(from), r[1].max(last), r[2], s],
                        None => out.push([from, last, s, s]),
                    }
                }
            }
        }
    }
    out.retain(|r| {
        // A thick blob or a line of letters is not a rule: around a rule it is almost empty.
        let light = |s: usize| (r[0]..=r[1]).filter(|&l| dark(l, s)).count() * 4 < r[1] - r[0];
        // The arc of a stamp and the tail of a signature climb; a rule on a straightened sheet does not.
        let thick = r[3] - r[2];
        // Lines of text level the sheet well; upright things show only roughly what is upright.
        let flat = thick <= 5 + (r[1] - r[0]) / slack;
        flat && thick <= 14 && (r[2] < 4 || light(r[2] - 4)) && (r[3] + 4 >= short || light(r[3] + 4))
    });
    out
}

/// Ink that is neither a letter that was read nor a rule, gathered into pictures.
pub(crate) struct Rest<'a> {
    pub picture: &'a Picture,
    pub light: &'a Light,
    pub paint: &'a Paint,
    /// Coloured ink: under it the print was still read.
    pub coloured: &'a [bool],
    /// Boxes of the text that was read, and whether that text itself is coloured.
    pub read: &'a [(Rect, bool)],
    /// Rows nobody could read and stamps: each stays in one piece.
    pub whole: &'a [Rect],
    pub scale: f32,
}

const CELL: usize = 6;

/// So many pictures lie on one page at most.
const MOST: usize = 80;

impl Rest<'_> {
    pub(crate) fn cuts(&self) -> Vec<Cut> {
        let (w, h) = (self.picture.width, self.picture.height);
        let mut ink = vec![false; w * h];
        for y in 0..h {
            for x in 0..w {
                ink[y * w + x] = self.coloured[y * w + x] || self.light.dark(self.picture, x, y);
            }
        }
        for (r, own) in self.read {
            for y in r.top.max(0.0) as usize..(r.bottom.max(0.0) as usize).min(h) {
                for x in r.left.max(0.0) as usize..(r.right.max(0.0) as usize).min(w) {
                    let i = y * w + x;
                    ink[i] &= !own && self.coloured[i];
                }
            }
        }
        let (across, down) = (w.div_ceil(CELL), h.div_ceil(CELL));
        let mut count = vec![0u16; across * down];
        (0..w * h).filter(|&i| ink[i]).for_each(|i| count[i / w / CELL * across + i % w / CELL] += 1);
        let mut name = vec![0usize; across * down];
        let mut groups: Vec<Vec<usize>> = vec![vec![]];
        for start in 0..count.len() {
            if count[start] < 3 || name[start] != 0 {
                continue;
            }
            let n = groups.len();
            name[start] = n;
            let (mut own, mut next) = (vec![start], 0);
            while next < own.len() {
                let (x, y) = (own[next] % across, own[next] / across);
                next += 1;
                for ny in y.saturating_sub(2)..=(y + 2).min(down - 1) {
                    for nx in x.saturating_sub(2)..=(x + 2).min(across - 1) {
                        let i = ny * across + nx;
                        if count[i] >= 3 && name[i] == 0 {
                            name[i] = n;
                            own.push(i);
                        }
                    }
                }
            }
            groups.push(own);
        }
        // A row of handwriting falls into words: they go together.
        for r in self.whole {
            let inside = |i: &usize| {
                let (x, y) = ((i % across * CELL) as f32, (i / across * CELL) as f32);
                x + 3.0 >= r.left && x + 3.0 <= r.right && y + 3.0 >= r.top && y + 3.0 <= r.bottom
            };
            let mut first: Option<usize> = None;
            for n in 1..groups.len() {
                if groups[n].iter().filter(|i| inside(i)).count() * 2 > groups[n].len().max(1) {
                    match first {
                        None => first = Some(n),
                        Some(f) => {
                            let more = std::mem::take(&mut groups[n]);
                            groups[f].extend(more);
                        }
                    }
                }
            }
        }
        // Dust goes first: it is no reason to join anything.
        let mut found: Vec<(&[usize], (usize, Cut))> =
            groups.iter().filter_map(|g| Some((g.as_slice(), self.cut(g, &ink, &count, across)?))).collect();
        found.sort_by_key(|(_, (dots, _))| std::cmp::Reverse(*dots));
        let small = found.split_off(found.len().min(MOST));
        if small.is_empty() {
            return found.into_iter().map(|(_, (_, cut))| cut).collect();
        }
        // Word becomes slow with hundreds of pictures. What is over joins its nearest neighbour: nothing is dropped.
        let middle = |g: &[usize]| {
            let mean = |v: fn(usize, usize) -> usize| g.iter().map(|&i| v(i, across)).sum::<usize>() / g.len().max(1);
            (mean(|i, a| i % a), mean(|i, a| i / a))
        };
        let mut joined: Vec<(Vec<usize>, Vec<Cut>)> =
            found.into_iter().map(|(g, (_, cut))| (g.to_vec(), vec![cut])).collect();
        let places: Vec<(usize, usize)> = joined.iter().map(|j| middle(&j.0)).collect();
        let mut changed = vec![false; joined.len()];
        for (g, (_, cut)) in small {
            let (x, y) = middle(g);
            // Marks of one row are nearer to each other than marks of two rows.
            let far = |p: &(usize, usize)| p.0.abs_diff(x).pow(2) + (3 * p.1.abs_diff(y)).pow(2);
            let Some(near) = (0..places.len()).min_by_key(|&n| far(&places[n])) else { continue };
            joined[near].0.extend(g);
            joined[near].1.push(cut);
            changed[near] = true;
        }
        let whole = |(own, changed): ((Vec<usize>, Vec<Cut>), bool)| {
            let one = if changed { self.cut(&own.0, &ink, &count, across) } else { None };
            // Together they may look like the dark edge of a scan; then they stay as they were.
            one.map_or(own.1, |c| vec![c.1])
        };
        joined.into_iter().zip(changed).flat_map(whole).collect()
    }

    fn cut(&self, group: &[usize], ink: &[bool], count: &[u16], across: usize) -> Option<(usize, Cut)> {
        let (w, h) = (self.picture.width, self.picture.height);
        let dots: usize = group.iter().map(|&i| usize::from(count[i])).sum();
        let xs = || group.iter().map(|i| i % across);
        let ys = || group.iter().map(|i| i / across);
        let (left, right) = (xs().min()? * CELL, ((xs().max()? + 1) * CELL).min(w));
        let (top, bottom) = (ys().min()? * CELL, ((ys().max()? + 1) * CELL).min(h));
        let (width, height) = ((right - left) as f32 / self.scale, (bottom - top) as f32 / self.scale);
        // Dust, and what is left of a letter around its box. A thin stroke of a coloured pen may be a digit.
        let pen = || {
            let points = group.iter().flat_map(|&i| {
                let (x, y) = (i % across * CELL, i / across * CELL);
                (y..(y + CELL).min(h)).flat_map(move |y| (x..(x + CELL).min(w)).map(move |x| y * w + x))
            });
            points.filter(|&i| self.coloured[i]).count() * 2 > dots
        };
        // A row that nobody could read is never dropped, be it one digit.
        let row = || {
            let (x, y) = (left.midpoint(right) as f32, top.midpoint(bottom) as f32);
            self.whole.iter().any(|r| x > r.left && x < r.right && y > r.top && y < r.bottom)
        };
        // A digit that stands alone, which the finder misses, is a solid stroke away from everything that was read.
        let digit = || {
            let pad = 2.0 * self.scale;
            let near = |r: &Rect| {
                (left as f32) < r.right + pad
                    && right as f32 > r.left - pad
                    && (top as f32) < r.bottom + pad
                    && bottom as f32 > r.top - pad
            };
            let stroke = dots * 5 > 2 * (right - left) * (bottom - top) || width < 3.0;
            (5.0..14.0).contains(&height) && width < height && stroke && !self.read.iter().any(|r| near(&r.0))
        };
        let (least, few) = if row() { (1.5, 12) } else { (6.5, 60) };
        if (width.max(height) < least && !digit())
            || dots < few
            || width.min(height) < 4.5 && dots < 260 && !pen() && !row() && !digit()
        {
            return None;
        }
        // The dark edge that a scanner leaves around the sheet, and the holes of a binder.
        let rim = (4.0 * self.scale) as usize;
        let edge = left <= rim || top <= rim || right + rim >= w || bottom + rim >= h;
        let solid = dots as f32 / ((right - left) * (bottom - top)) as f32;
        let margin = (45.0 * self.scale) as usize;
        let hole = solid > 0.55 && width.max(height) < 26.0 && (left < margin || right + margin > w);
        if hole || edge && (width.min(height) < 30.0 || solid < 0.02) {
            return None;
        }
        let thin = width.min(height) < 4.5 && width.max(height) > 8.0 * width.min(height);
        if thin && ends_sheet([left, right, top, bottom], self.picture, self.scale) {
            return None;
        }
        // A photo has no paper inside: it is cut out as a rectangle.
        let photo = solid > 0.4 && width.min(height) > 40.0;
        let pad = if photo { 0 } else { 2 };
        let (left, top) = (left.saturating_sub(pad), top.saturating_sub(pad));
        let (right, bottom) = ((right + pad).min(w), (bottom + pad).min(h));
        let mut own = vec![false; across * h.div_ceil(CELL)];
        group.iter().for_each(|&i| own[i] = true);
        let mut data = Vec::with_capacity((right - left) * (bottom - top) * 4);
        for y in top..bottom {
            for x in left..right {
                let i = (y * w + x) * 3;
                let [b, g, r] = [self.picture.data[i], self.picture.data[i + 1], self.picture.data[i + 2]];
                if photo {
                    data.extend([r, g, b]);
                    continue;
                }
                let near = (y.saturating_sub(1)..=(y + 1).min(h - 1)).any(|ny| {
                    (x.saturating_sub(1)..=(x + 1).min(w - 1))
                        .any(|nx| ink[ny * w + nx] && own[ny / CELL * across + nx / CELL])
                });
                // The paper is taken out: under the picture there may be text.
                let paper = self.paint.paper(x, y);
                let share = [r, g, b].iter().zip([2, 1, 0]).map(|(&v, c)| f32::from(v) / paper[c]).fold(1.0, f32::min);
                let cover = if near { ((1.0 - share) * 1.6).clamp(0.0, 1.0) } else { 0.0 };
                let bare = |v: u8, c: usize| {
                    let full = f32::from(v) / paper[c] * 255.0;
                    if cover > 0.0 { (255.0 - (255.0 - full) / cover).clamp(0.0, 255.0) as u8 } else { 255 }
                };
                data.extend([bare(r, 2), bare(g, 1), bare(b, 0), (cover * 255.0) as u8]);
            }
        }
        let (wide, high) = ((right - left) as u32, (bottom - top) as u32);
        let mut bytes = Vec::new();
        let format = if photo {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85)
                .write_image(&data, wide, high, image::ExtendedColorType::Rgb8)
                .ok()?;
            Format::Jpeg
        } else {
            image::codecs::png::PngEncoder::new(&mut bytes)
                .write_image(&data, wide, high, image::ExtendedColorType::Rgba8)
                .ok()?;
            Format::Png
        };
        let place = Place::OnPage { left: left as f32 / self.scale, top: top as f32 / self.scale, behind: true };
        let (width, height) = (wide as f32 / self.scale, high as f32 / self.scale);
        Some((
            dots,
            Cut { bytes, format, width, height, place, sort: crate::blocks::Sort::Plain, what: Content::default() },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(p: &Picture) -> Vec<Rule> {
        rules(p, &Light::of(p), &Paint::of(p), crate::ocr::SCALE)
    }

    fn white(width: usize, height: usize) -> Picture {
        Picture { width, height, data: vec![255; width * height * 3] }
    }

    fn fill(p: &mut Picture, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>, colour: [u8; 3]) {
        for y in ys {
            for x in xs.clone() {
                p.data[(y * p.width + x) * 3..][..3].copy_from_slice(&colour);
            }
        }
    }

    #[test]
    fn the_edge_of_the_paper_is_no_line() {
        let mut p = white(1600, 1200);
        fill(&mut p, 0..1600, 0..24, [150; 3]);
        fill(&mut p, 900..1200, 24..27, [60; 3]);
        assert_eq!(found(&p).len(), 0);
        // A line of a form as near to the edge has paper on both sides.
        fill(&mut p, 0..1600, 0..24, [255; 3]);
        assert_eq!(found(&p).len(), 1);
    }

    #[test]
    fn pale_lines_in_a_shadow_are_found() {
        let mut p = white(400, 300);
        for y in 0..300 {
            for x in 0..400 {
                let paper = 130.0 + 100.0 * x as f32 / 400.0;
                let ink = (100..102).contains(&y) && (50..350).contains(&x);
                p.data[(y * 400 + x) * 3..][..3].fill((paper * if ink { 0.7 } else { 1.0 }) as u8);
            }
        }
        assert_eq!(found(&p).len(), 1);
    }

    #[test]
    fn rules_are_found_and_erased() {
        let mut p = white(400, 300);
        for (xs, ys) in [(50..350, 50..52), (50..350, 150..152), (50..52, 50..152), (348..350, 50..152)] {
            fill(&mut p, xs, ys, [0; 3]);
        }
        // A letter: too small for a rule.
        fill(&mut p, 100..104, 80..110, [0; 3]);
        // A row of small letters: their feet stand in a line, but there is light between them.
        (0..30).for_each(|i| fill(&mut p, 120 + i * 6..124 + i * 6, 200..203, [40; 3]));
        // The short blue stroke of a pen.
        fill(&mut p, 100..200, 250..253, [160, 60, 40]);
        let all = found(&p);
        assert_eq!((all.iter().filter(|r| r.flat).count(), all.iter().filter(|r| !r.flat).count()), (2, 2), "{all:?}");
        let paint = Paint::of(&p);
        erase(&mut p, &paint, &all);
        assert!(p.grey(200, 51) == 255 && p.grey(102, 90) == 0);
    }

    #[test]
    fn white_letters_on_a_painted_ground_become_black() {
        let mut p = white(600, 400);
        fill(&mut p, 100..400, 100..180, [90, 60, 20]);
        fill(&mut p, 150..156, 120..160, [255; 3]);
        let (found, flat) = fills(&p, &[], 200.0 / 72.0);
        assert_eq!(found.len(), 1);
        assert!(
            found[0].dark() && found[0].share(&Rect { left: 104.0, top: 104.0, right: 400.0, bottom: 176.0 }) > 0.9
        );
        let flat = flat.unwrap();
        assert!(flat.grey(153, 140) < 60);
        assert!(flat.grey(300, 140) > 200 && flat.grey(101, 101) > 200);
        assert_eq!(found[0].edges(200.0 / 72.0).len(), 4);
        assert!(fills(&white(600, 400), &[], 200.0 / 72.0).1.is_none());
    }

    #[test]
    fn a_stamp_comes_off_the_print() {
        let mut p = white(300, 200);
        fill(&mut p, 40..260, 95..105, [10; 3]);
        fill(&mut p, 140..150, 20..180, [190, 80, 70]);
        // Where they cross, both inks lie one over the other.
        fill(&mut p, 140..150, 95..105, [9, 5, 4]);
        let paint = Paint::of(&p);
        let (black, own) = paint.without(&p);
        assert!(own[50 * 300 + 145] && !own[100 * 300 + 60]);
        assert!(black.grey(145, 50) > 240 && black.grey(60, 100) < 20);
    }

    #[test]
    fn what_was_not_read_becomes_a_picture_at_its_place() {
        let mut p = white(1600, 1200);
        // A line of text that was read, and a signature under it.
        fill(&mut p, 100..500, 100..130, [0; 3]);
        fill(&mut p, 600..760, 600..606, [150, 50, 30]);
        fill(&mut p, 680..686, 560..660, [150, 50, 30]);
        // Dust.
        fill(&mut p, 900..903, 300..303, [0; 3]);
        let (light, paint) = (Light::of(&p), Paint::of(&p));
        let coloured = paint.without(&p).1;
        let read = [(Rect { left: 95.0, right: 505.0, top: 95.0, bottom: 135.0 }, false)];
        let rest = Rest {
            picture: &p,
            light: &light,
            paint: &paint,
            coloured: &coloured,
            read: &read,
            whole: &[],
            scale: 2.0,
        };
        let cuts = rest.cuts();
        assert_eq!(cuts.len(), 1);
        let Place::OnPage { left, top, .. } = cuts[0].place else { panic!() };
        assert!((left - 300.0).abs() < 5.0 && (top - 280.0).abs() < 5.0, "{left} {top}");
        let image = image::load_from_memory(&cuts[0].bytes).unwrap().into_rgba8();
        assert!(image.pixels().any(|p| p[3] == 0) && image.pixels().any(|p| p[3] > 200 && p[2] > p[0]));
    }

    #[test]
    fn a_page_with_more_marks_than_pictures_loses_none() {
        let mut p = white(1600, 2200);
        // Fourteen rows of ten marks, further apart than the letters of one word.
        let places: Vec<(usize, usize)> = (0..140).map(|n| (100 + n % 10 * 140, 100 + n / 10 * 140)).collect();
        places.iter().for_each(|&(x, y)| fill(&mut p, x..x + 40, y..y + 24, [0; 3]));
        let (light, paint) = (Light::of(&p), Paint::of(&p));
        let coloured = paint.without(&p).1;
        let rest =
            Rest { picture: &p, light: &light, paint: &paint, coloured: &coloured, read: &[], whole: &[], scale: 2.0 };
        let cuts = rest.cuts();
        assert!(cuts.len() <= MOST);
        let shown: Vec<(usize, usize, image::RgbaImage)> = cuts
            .iter()
            .map(|c| {
                let Place::OnPage { left, top, .. } = c.place else { panic!() };
                let image = image::load_from_memory(&c.bytes).unwrap().into_rgba8();
                ((left * 2.0) as usize, (top * 2.0) as usize, image)
            })
            .collect();
        for (x, y) in places {
            let (x, y) = (x + 20, y + 12);
            let dark = |(left, top, image): &(usize, usize, image::RgbaImage)| {
                x >= *left
                    && y >= *top
                    && image.get_pixel_checked((x - left) as u32, (y - top) as u32).is_some_and(|p| p[3] > 200)
            };
            assert_eq!(shown.iter().filter(|c| dark(c)).count(), 1, "the mark at {x}, {y}");
        }
    }
}
