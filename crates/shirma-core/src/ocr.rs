//! Reading scans: a page image becomes the same positioned letters as in an ordinary PDF.
//!
//! PP-OCR finds and reads the lines through ONNX Runtime. Everything happens on this computer.

use crate::blocks::{Block, Content, Place, Shows};
use crate::kinds;
use crate::pdf::{Glyph, Page, Quality, Rect};
use crate::scan;
use crate::scan_ink::{self, Paint, Rest};
use crate::scan_page::{self, Grid, Seen, Word};
use crate::scan_regions::{self, Kind};
use crate::speed;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::OnceLock;

/// Pixels per point: 200 per inch.
pub const SCALE: f32 = 200.0 / 72.0;
/// Below this confidence a person should reread the page.
pub const CLEAR: f32 = 0.9;
/// A paragraph with a letter of a name or a digit read with less confidence is shown to a person. On the invented
/// documents 27 right names and numbers of 1247 are below it, and 11 of 31 wrong ones.
const SHAKY: f32 = 0.9;
/// A row read less surely than this is read again by the larger model.
const SURE: f32 = 0.95;

/// The page image, three bytes per pixel: blue, green, red.
#[derive(Clone)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Picture {
    fn blank(width: usize, height: usize) -> Self {
        Self { width, height, data: vec![255; width * height * 3] }
    }

    pub(crate) fn grey(&self, x: usize, y: usize) -> u8 {
        let i = (y * self.width + x) * 3;
        let [b, g, r] = [self.data[i], self.data[i + 1], self.data[i + 2]].map(u32::from);
        ((b * 29 + g * 150 + r * 77) >> 8) as u8
    }

    /// The colour between pixels; white beyond the edge.
    pub(crate) fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let mut out = [0.0; 3];
        for (dx, dy, k) in [
            (0.0, 0.0, (1.0 - fx) * (1.0 - fy)),
            (1.0, 0.0, fx * (1.0 - fy)),
            (0.0, 1.0, (1.0 - fx) * fy),
            (1.0, 1.0, fx * fy),
        ] {
            let (px, py) = (x0 + dx, y0 + dy);
            let inside = px >= 0.0 && py >= 0.0 && (px as usize) < self.width && (py as usize) < self.height;
            for (c, v) in out.iter_mut().enumerate() {
                let own = if inside { self.data[(py as usize * self.width + px as usize) * 3 + c] } else { 255 };
                *v += f32::from(own) * k;
            }
        }
        out
    }

    /// Part of the image at a new size. Averages when shrinking, otherwise thin letters break up.
    fn part(&self, r: &Rect, width: usize, height: usize) -> Vec<[f32; 3]> {
        let (sx, sy) = ((r.right - r.left) / width as f32, (r.bottom - r.top) / height as f32);
        let (nx, ny) = (sx.ceil().clamp(1.0, 4.0) as usize, sy.ceil().clamp(1.0, 4.0) as usize);
        let mut out = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                let mut sum = [0.0; 3];
                for j in 0..ny {
                    for i in 0..nx {
                        let px = r.left + (x as f32 + (i as f32 + 0.5) / nx as f32) * sx - 0.5;
                        let py = r.top + (y as f32 + (j as f32 + 0.5) / ny as f32) * sy - 0.5;
                        let c = self.at(px, py);
                        (0..3).for_each(|k| sum[k] += c[k]);
                    }
                }
                out.push(sum.map(|v| v / (nx * ny) as f32));
            }
        }
        out
    }

    /// The part of the picture inside this box.
    fn cut(&self, r: &Rect) -> Self {
        let (x0, y0) = ((r.left.max(0.0) as usize).min(self.width), (r.top.max(0.0) as usize).min(self.height));
        let (x1, y1) =
            ((r.right.max(0.0) as usize).clamp(x0, self.width), (r.bottom.max(0.0) as usize).clamp(y0, self.height));
        let data = (y0..y1).flat_map(|y| &self.data[(y * self.width + x0) * 3..(y * self.width + x1) * 3]).copied();
        Self { width: x1 - x0, height: y1 - y0, data: data.collect() }
    }

    pub(crate) fn resized(&self, width: usize, height: usize) -> Self {
        let whole = Rect { left: 0.0, top: 0.0, right: self.width as f32, bottom: self.height as f32 };
        let data = self.part(&whole, width, height).into_iter().flat_map(|p| p.map(|v| v.round() as u8)).collect();
        Self { width, height, data }
    }

    /// A quarter turn clockwise.
    pub(crate) fn quarter(&self) -> Self {
        let mut out = Self::blank(self.height, self.width);
        for y in 0..self.height {
            for x in 0..self.width {
                let (from, to) = ((y * self.width + x) * 3, (x * self.height + self.height - 1 - y) * 3);
                out.data[to..to + 3].copy_from_slice(&self.data[from..from + 3]);
            }
        }
        out
    }

    /// Straightens lines whose slant changes over the sheet, as in a photo taken at an angle.
    fn unbend(&self, bend: Bend) -> Self {
        let (cx, cy) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        let mut out = Self::blank(self.width, self.height);
        for y in 0..self.height {
            for x in 0..self.width {
                let dx = x as f32 - cx;
                let down = bend.down(dx, y as f32 - cy);
                let aside = (bend.lean + bend.lean_by_x * dx) * (y as f32 - cy);
                let c = self.at(x as f32 + aside, y as f32 + down);
                let i = (y * self.width + x) * 3;
                (0..3).for_each(|k| out.data[i + k] = c[k].round() as u8);
            }
        }
        out
    }

    /// Straightens lines slanted by `slope` (pixels down per pixel to the right).
    fn level(&self, slope: f32) -> Self {
        let (sin, cos) = slope.atan().sin_cos();
        let (cx, cy) = (self.width as f32 / 2.0, self.height as f32 / 2.0);
        let mut out = Self::blank(self.width, self.height);
        for y in 0..self.height {
            for x in 0..self.width {
                let (dx, dy) = (x as f32 - cx, y as f32 - cy);
                let c = self.at(cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
                let i = (y * self.width + x) * 3;
                (0..3).for_each(|k| out.data[i + k] = c[k].round() as u8);
            }
        }
        out
    }
}

/// What is ink and what is paper: a photo has shadows, and old print is pale.
pub(crate) struct Light {
    /// Brightness of the paper in squares of the sheet.
    paper: Vec<f32>,
    across: usize,
    /// Anything darker than this share of the paper is ink.
    ink: f32,
}

impl Light {
    const SQUARE: usize = 48;

    pub(crate) fn of(picture: &Picture) -> Self {
        let across = picture.width.div_ceil(Self::SQUARE);
        let mut paper = Vec::new();
        for top in (0..picture.height).step_by(Self::SQUARE) {
            for left in (0..picture.width).step_by(Self::SQUARE) {
                let mut greys = Vec::new();
                for y in (top..(top + Self::SQUARE).min(picture.height)).step_by(3) {
                    for x in (left..(left + Self::SQUARE).min(picture.width)).step_by(3) {
                        greys.push(picture.grey(x, y));
                    }
                }
                greys.sort_unstable();
                paper.push(f32::from(greys[greys.len() * 4 / 5]).max(1.0));
            }
        }
        let mut light = Self { paper, across, ink: 0.0 };
        let mut shares = Vec::new();
        for y in (0..picture.height).step_by(3) {
            shares.extend((0..picture.width).step_by(3).map(|x| light.share(picture, x, y)));
        }
        let place = shares.len() / 200;
        let black = if shares.is_empty() { 0.0 } else { *shares.select_nth_unstable_by(place, f32::total_cmp).1 };
        light.ink = (1.0 - (1.0 - black) * 0.45).clamp(0.5, 0.88);
        light
    }

    fn paper(&self, x: usize, y: usize) -> f32 {
        self.paper[y / Self::SQUARE * self.across + x / Self::SQUARE]
    }

    pub(crate) fn share(&self, picture: &Picture, x: usize, y: usize) -> f32 {
        f32::from(picture.grey(x, y)) / self.paper(x, y)
    }

    pub(crate) fn dark(&self, picture: &Picture, x: usize, y: usize) -> bool {
        self.share(picture, x, y) < self.ink
    }
}

/// The slant of the sheet. When it is guessed right, text and table lines gather into the sharpest bands.
fn tilt(picture: &Picture) -> f32 {
    let light = Light::of(picture);
    let mut points = Vec::new();
    for y in 0..picture.height {
        for x in (y % 3..picture.width).step_by(3) {
            if light.dark(picture, x, y) {
                points.push((x as f32, y as f32));
            }
        }
    }
    let sharp = |slope: f32| {
        let mut rows = vec![0f32; picture.height * 2];
        for (x, y) in &points {
            let row = y - x * slope + picture.height as f32 / 2.0;
            if let Some(r) = rows.get_mut(row.max(0.0) as usize) {
                *r += 1.0;
            }
        }
        rows.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>()
    };
    let mut best = (sharp(0.0), 0.0);
    for (reach, step) in [(0.18f32, 0.006f32), (0.006, 0.001), (0.001, 0.0003)] {
        let middle: f32 = best.1;
        let count = (reach / step) as i32;
        for n in -count..=count {
            let slope = middle + n as f32 * step;
            let score = sharp(slope);
            if score > best.0 {
                best = (score, slope);
            }
        }
    }
    best.1
}

/// The slant of a text line depending on its place. Places are counted from the middle of the sheet, in halves of it.
#[derive(Clone, Copy, Debug)]
struct Bend {
    /// Shares of `terms` in the slant.
    slant: [f32; TERMS],
    /// Half of the width and of the height in pixels.
    half: (f32, f32),
    /// How far things that should stand upright lean, and how it changes across the sheet.
    lean: f32,
    lean_by_x: f32,
}

const TERMS: usize = 6;

/// A photo of a sheet that lies in waves needs all of them, a scan only the first three.
fn terms(u: f32, v: f32) -> [f32; TERMS] {
    [1.0, u, v, u * u, u * v, u * u * u]
}

impl Bend {
    fn flat(half: (f32, f32)) -> Self {
        Self { slant: [0.0; TERMS], half, lean: 0.0, lean_by_x: 0.0 }
    }

    fn slope(&self, dx: f32, dy: f32) -> f32 {
        terms(dx / self.half.0, dy / self.half.1).iter().zip(self.slant).map(|(t, s)| t * s).sum()
    }

    /// How much lower a point of the picture lies than on the flat sheet: the sum of all slopes on the way to it.
    fn down(&self, dx: f32, dy: f32) -> f32 {
        let (u, v, s) = (dx / self.half.0, dy / self.half.1, self.slant);
        dx * (s[0] + s[2] * v + u * (s[1] / 2.0 + s[4] * v / 2.0 + u * (s[3] / 3.0 + u * s[5] / 4.0)))
    }

    /// The box of a slanted line after the sheet was levelled.
    fn moved(&self, a: &Rect, slope: f32) -> Rect {
        let (x, y) = (a.left.midpoint(a.right) - self.half.0, a.top.midpoint(a.bottom));
        let mut to = y;
        (0..3).for_each(|_| to = y - self.down(x, to - self.half.1));
        let high = a.bottom - a.top;
        let half = (high - slope.abs() * (a.right - a.left)).max(high * 0.4) / 2.0;
        Rect { top: to - half, bottom: to + half, ..*a }
    }
}

/// Slopes inside of long lines: every piece of a line is laid over the next one and moved up and down until they agree.
fn curves(picture: &Picture, lines: &[Rect]) -> Vec<(f32, f32, f32, f32)> {
    let (cx, cy) = (picture.width as f32 / 2.0, picture.height as f32 / 2.0);
    let mut out = Vec::new();
    for a in lines {
        let high = a.bottom - a.top;
        let step = 4.0 * high;
        let n = ((a.right - a.left) / step) as usize;
        if n < 3 || high < 8.0 {
            continue;
        }
        let (y0, y1) = ((a.top - 0.2 * high).max(0.0) as usize, ((a.bottom + 0.2 * high) as usize).min(picture.height));
        let profile = |i: usize| -> Vec<f32> {
            let x0 = a.left + i as f32 * step;
            let xs = x0.max(0.0) as usize..((x0 + step) as usize).min(picture.width);
            let mut rows: Vec<f32> =
                (y0..y1).map(|y| xs.clone().map(|x| 255.0 - f32::from(picture.grey(x, y))).sum()).collect();
            let mean = rows.iter().sum::<f32>() / rows.len().max(1) as f32;
            rows.iter_mut().for_each(|r| *r -= mean);
            rows
        };
        let all: Vec<Vec<f32>> = (0..n).map(profile).collect();
        let reach = (0.25 * high) as isize;
        for (i, pair) in all.windows(2).enumerate() {
            let agree = |d: isize| -> f32 {
                let at = |j: usize| {
                    usize::try_from(j as isize + d).ok().and_then(|j| pair[1].get(j)).copied().unwrap_or(0.0)
                };
                pair[0].iter().enumerate().map(|(j, v)| v * at(j)).sum()
            };
            let Some(d) = (-reach..=reach).max_by(|a, b| agree(*a).total_cmp(&agree(*b))) else { continue };
            if d.abs() == reach {
                continue;
            }
            // Between two whole steps the top of a parabola is taken.
            let (before, top, after) = (agree(d - 1), agree(d), agree(d + 1));
            let bow = before - 2.0 * top + after;
            let d = d as f32 + if bow < 0.0 { (before - after) / (2.0 * bow) } else { 0.0 };
            out.push((a.left + (i + 1) as f32 * step - cx, a.top.midpoint(a.bottom) - cy, d / step, step));
        }
    }
    out
}

/// Slopes of ruled lines in a levelled picture: the upper edge of a thin stroke is followed for a while. `crossed` is
/// how much of the way other lines may cross it: in a dense table every row crosses the borders of the columns.
fn strokes(picture: &Picture, crossed: usize) -> Vec<(f32, f32, f32, f32)> {
    const LONG: usize = 96;
    let light = Light::of(picture);
    let (w, h) = (picture.width, picture.height);
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let edge = |x: usize, y: usize| light.dark(picture, x, y) && !light.dark(picture, x, y - 1);
    let mut out = Vec::new();
    for x0 in (8..w.saturating_sub(LONG)).step_by(LONG / 2) {
        for y0 in 12..h.saturating_sub(20) {
            if !edge(x0, y0) {
                continue;
            }
            let (mut y, mut missed, mut left) = (y0, 0, crossed);
            for x in x0 + 1..=x0 + LONG {
                match [y, y - 1, y + 1].into_iter().find(|&y| edge(x, y) && !light.dark(picture, x, y + 8)) {
                    Some(next) => y = next,
                    // Dark on both sides: another line passes here.
                    None if left > 0 && y >= 6 && [y - 6, y, y + 8].iter().all(|&y| light.dark(picture, x, y)) => {
                        left -= 1
                    }
                    None => missed += 1,
                }
                if missed > 5 || y < 10 || y + 12 > h {
                    break;
                }
            }
            if missed <= 5 {
                let slope = (y as f32 - y0 as f32) / LONG as f32;
                out.push(((x0 + LONG / 2) as f32 - cx, y0.midpoint(y) as f32 - cy, slope, LONG as f32));
            }
        }
    }
    out
}

/// How the long upright lines lean, and how that changes from left to right.
fn upright_strokes(picture: &Picture) -> Option<(f32, f32)> {
    // In the picture turned by a quarter they lie flat; there `y` is what `x` was.
    let mut all: Vec<(f32, f32)> = strokes(&picture.quarter(), 24).into_iter().map(|s| (s.1, -s.2)).collect();
    all.sort_by(|a, b| a.1.total_cmp(&b.1));
    let middle = all.get(all.len() / 2)?.1;
    all.retain(|s| (s.1 - middle).abs() < 0.035 && s.1.abs() < 0.12);
    let n = all.len() as f32;
    if n < 14.0 {
        return None;
    }
    let (mx, my) = (all.iter().map(|s| s.0).sum::<f32>() / n, all.iter().map(|s| s.1).sum::<f32>() / n);
    let (up, down) = all.iter().fold((0.0, 0.0), |v, s| (v.0 + (s.0 - mx) * (s.1 - my), v.1 + (s.0 - mx).powi(2)));
    // Lines that stand close together say nothing about the rest of the sheet.
    let wide = (down / n).sqrt() > 0.12 * picture.width as f32 && n > 30.0;
    let k = if wide { up / down } else { 0.0 };
    Some((my - k * mx, k))
}

/// Rows that begin or end under each other show what is upright: `(slope, x)` of the line through most of the points.
/// Its slope is at most `off` away from the usual one.
fn upright_edge(points: &[(f32, f32)], width: f32, height: f32, usual: f32, off: f32) -> Option<(f32, f32)> {
    let near = width * 0.002;
    let on = |slope: f32, a: &(f32, f32)| {
        let (a, points) = (*a, points.iter());
        points.filter(move |p| (a.0 + slope * (p.1 - a.1) - p.0).abs() < near)
    };
    let mut best = (0, 0.0, 0.0);
    for a in points {
        for b in points.iter().filter(|b| b.1 - a.1 > height * 0.1) {
            let slope = (b.0 - a.0) / (b.1 - a.1);
            if (slope - usual).abs() < off {
                let count = on(slope, a).count();
                if count > best.0 {
                    let (n, sx, sy) = on(slope, a).fold((0.0, 0.0, 0.0), |s, p| (s.0 + 1.0, s.1 + p.0, s.2 + p.1));
                    let (mx, my) = (sx / n, sy / n);
                    let (up, down) =
                        on(slope, a).fold((0.0, 0.0), |s, p| (s.0 + (p.0 - mx) * (p.1 - my), s.1 + (p.1 - my).powi(2)));
                    best = (count, if down > 0.0 { up / down } else { slope }, mx - slope * my);
                }
            }
        }
    }
    (best.0 >= 6.max(points.len() / 5)).then_some((best.1, best.2))
}

/// Found from the lines themselves: `(x, y, slope, weight)`. `None` when the sheet is flat enough.
fn bend(lines: &[(f32, f32, f32, f32)], half: (f32, f32), least: f32) -> Option<Bend> {
    let mut best = Bend::flat(half);
    let side = |left: bool| lines.iter().filter(|l| l.0.abs() > 0.4 * half.0 && (l.0 < 0.0) == left).count();
    let waves = lines.len() >= 30 && side(true) >= 5 && side(false) >= 5;
    for n in if waves { &[3, TERMS][..] } else { &[3] } {
        let mut own = lines.to_vec();
        for _ in 0..4 {
            if own.len() < 4 {
                break;
            }
            best.slant = fitted(&own, half, *n);
            let off = |l: &(f32, f32, f32, f32)| (best.slope(l.0, l.1) - l.2).abs();
            let mut errors: Vec<f32> = own.iter().map(off).collect();
            errors.sort_by(f32::total_cmp);
            let limit = (errors[errors.len() / 2] * 3.0).max(0.004);
            own.retain(|l| off(l) <= limit);
        }
    }
    // The steepest line on the sheet: a few pixels over its width do no harm.
    let places = [-0.8f32, -0.4, 0.0, 0.4, 0.8];
    let steep =
        places.iter().flat_map(|u| places.map(|v| best.slope(u * half.0, v * half.1).abs())).fold(0.0, f32::max);
    (steep > least && steep < 0.25).then_some(best)
}

/// Least squares with a slight pull to a flat sheet.
fn fitted(lines: &[(f32, f32, f32, f32)], half: (f32, f32), n: usize) -> [f32; TERMS] {
    let mut m = [[0f32; TERMS + 1]; TERMS];
    for (x, y, slope, weight) in lines {
        let v = terms(x / half.0, y / half.1);
        for i in 0..n {
            (0..n).for_each(|j| m[i][j] += weight * v[i] * v[j]);
            m[i][TERMS] += weight * v[i] * slope;
        }
    }
    let pull = lines.iter().map(|l| l.3).sum::<f32>() * 0.002;
    (0..TERMS).for_each(|i| m[i][i] += pull.max(1e-6));
    for i in 0..n {
        let pivot = m[i];
        for (j, row) in m.iter_mut().enumerate() {
            if i != j {
                let k = row[i] / pivot[i];
                (0..=TERMS).for_each(|c| row[c] -= k * pivot[c]);
            }
        }
    }
    std::array::from_fn(|i| if i < n { m[i][TERMS] / m[i][i] } else { 0.0 })
}

/// A line that was read. The model sometimes writes a lone surname in Latin, so there is also a reading without it.
struct Line {
    letters: Vec<Letter>,
    trust: f32,
    cyrillic: Vec<Letter>,
    /// Some words here are Latin for certain: the second model read them better.
    foreign: bool,
    /// Where the two readers saw different digits or, in handwriting, different letters: shares of the box width.
    split: Vec<(f32, f32)>,
    /// The readers counted a different number of letters in a word in capitals. It stays, but a person has to look.
    odd: bool,
}

/// The words that two readers read differently: by their digits, or by all letters when `whole` is asked for.
fn differences(own: &[Letter], other: &[Letter], whole: bool) -> Vec<(f32, f32)> {
    let shown = |l: &&Letter, whole: bool| if whole { l.ch.is_alphanumeric() } else { l.ch.is_ascii_digit() };
    let sign = |l: &Letter| {
        let c = twin(l.ch, false).unwrap_or(l.ch);
        c.to_lowercase().next().unwrap_or(c)
    };
    let mut out = Vec::new();
    let mut from = 0.0;
    let words: Vec<&[Letter]> = own.split(|l| l.ch == ' ').filter(|w| !w.is_empty()).collect();
    for (i, w) in words.iter().enumerate() {
        let to = words.get(i + 1).map_or(1.0, |n| w[w.len() - 1].at.midpoint(n[0].at));
        // So is print that neither reader is sure of.
        let whole = whole || w.iter().map(|l| l.sure).sum::<f32>() < 0.7 * w.len() as f32;
        let mine: String = w.iter().filter(|l| shown(l, whole)).map(sign).collect();
        let theirs: String =
            other.iter().filter(|l| l.at >= from && l.at < to).filter(|l| shown(l, whole)).map(sign).collect();
        if mine != theirs {
            out.push((w[0].at, w[w.len() - 1].at));
        }
        from = to;
    }
    out
}

/// Text lying on its side gives tall narrow boxes. By their number or by their area: short numbers of a table are square
/// in any position, and three headings written upwards must not turn the whole sheet.
fn on_its_side<'a>(boxes: impl Iterator<Item = &'a Rect>) -> bool {
    let (mut count, mut area) = ((0, 0), (0.0, 0.0));
    for b in boxes {
        let (wide, high) = (b.right - b.left, b.bottom - b.top);
        count.1 += 1;
        area.1 += wide * high;
        if high > 1.5 * wide {
            count.0 += 1;
            area.0 += wide * high;
        }
    }
    count.0 * 2 > count.1 || area.0 * 2.0 > area.1
}

/// The mean of the scores of rows by their length: `(score, letters)`. Short rows, stamps and pens are read upside down
/// as surely as the right way up, long ones never are. The worst quarter does not count.
fn weighed(mut rows: Vec<(f32, f32)>) -> f32 {
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    rows.truncate((rows.len() * 3).div_ceil(4));
    let letters: f32 = rows.iter().map(|r| r.1).sum();
    if letters > 0.0 { rows.iter().map(|r| r.0 * r.1).sum::<f32>() / letters } else { 1.0 }
}

/// A letter or a digit alone in its cell has no word to explain it; the other cells of its column have. In a column of
/// grades «в» is "B", in a column of numbers «з» is 3.
fn by_column(read: &mut [(Rect, bool, Line)], grids: &[Grid], scale: f32) {
    for g in grids {
        for x in g.xs.windows(2) {
            let own: Vec<usize> = (0..read.len())
                .filter(|&i| {
                    let a = &read[i].0;
                    let (cx, cy) = (a.left.midpoint(a.right) / scale, a.top.midpoint(a.bottom) / scale);
                    cx > x[0] && cx < x[1] && cy > g.top() && cy < g.bottom()
                })
                .collect();
            let single: Vec<usize> = own.iter().copied().filter(|&i| read[i].2.letters.len() == 1).collect();
            let letter = |i: usize| read[i].2.letters[0].ch;
            let grade = |c: char| twin(c.to_uppercase().next().unwrap_or(c), true).unwrap_or(c).to_ascii_uppercase();
            // One of them may be misread.
            let graded = single.iter().filter(|&&i| ('A'..='F').contains(&grade(letter(i)))).count();
            let grades = graded * 10 >= single.len() * 9;
            // Cyrillic has no such letters, so the column is Latin.
            let latin = single.iter().filter(|&&i| "DF".contains(letter(i))).count();
            let capital = single.iter().filter(|&&i| letter(i).is_uppercase()).count();
            let number =
                |i: &&usize| read[**i].2.letters.iter().all(|l| l.ch.is_ascii_digit() || ",./- ".contains(l.ch));
            let numbers = own.iter().filter(number).count();
            let sure = |i: usize, least: f32| read[i].2.trust > least;
            let known: Vec<(usize, char)> = if grades && latin > 0 && capital * 3 > single.len() && single.len() > 3 {
                let known = |i: &&usize| sure(**i, 0.6) && ('A'..='F').contains(&grade(letter(**i)));
                single.iter().filter(known).map(|&i| (i, grade(letter(i)))).collect()
            } else if numbers > 3 && numbers * 3 > own.len() * 2 {
                single.iter().filter(|&&i| "зЗ3".contains(letter(i)) && sure(i, 0.55)).map(|&i| (i, '3')).collect()
            } else {
                continue;
            };
            for (i, ch) in known {
                let line = &mut read[i].2;
                line.letters[0].ch = ch;
                line.letters[0].sure = line.letters[0].sure.max(0.9);
                line.cyrillic = line.letters.clone();
                (line.trust, line.foreign) = (line.trust.max(0.9), true);
                line.split.clear();
            }
        }
    }
}

/// A dash alone in its cell means «nothing», and the finder of rows often passes it by: it is known by its shape.
fn lone_dashes(picture: &Picture, light: &Light, grids: &[Grid], known: &[Rect], scale: f32) -> Vec<Rect> {
    let mut out = Vec::new();
    for cell in grids.iter().filter(|g| !g.open).flat_map(Grid::cells) {
        let whole = Rect {
            left: cell.left * scale,
            right: cell.right * scale,
            top: cell.top * scale,
            bottom: cell.bottom * scale,
        };
        if known.iter().any(|k| overlap(k, &whole) > 0.1) {
            continue;
        }
        // Only the middle: a border that leans a little reaches into the cell.
        let (wide, high) = (whole.right - whole.left, whole.bottom - whole.top);
        let inner = Rect {
            left: whole.left + 0.12 * wide,
            right: whole.right - 0.12 * wide,
            top: whole.top + 0.25 * high,
            bottom: whole.bottom - 0.22 * high,
        };
        let (mut x0, mut x1, mut y0, mut y1, mut ink) = (usize::MAX, 0, usize::MAX, 0, 0usize);
        for y in inner.top as usize..(inner.bottom as usize).min(picture.height) {
            for x in
                (inner.left as usize..(inner.right as usize).min(picture.width)).filter(|&x| light.dark(picture, x, y))
            {
                (x0, x1, y0, y1) = (x0.min(x), x1.max(x + 1), y0.min(y), y1.max(y + 1));
                ink += 1;
            }
        }
        if ink == 0 {
            continue;
        }
        let (wide, high) = ((x1 - x0) as f32 / scale, (y1 - y0) as f32 / scale);
        let bar = ink * 10 > (x1 - x0) * (y1 - y0) * 6 && (1.3..9.0).contains(&wide) && high < 2.0 && wide > 1.4 * high;
        let aside =
            (x0.midpoint(x1) as f32 - whole.left.midpoint(whole.right)).abs() > 0.2 * (whole.right - whole.left);
        // A part of a letter goes on above or below.
        if bar && !aside && y0 > inner.top as usize + 1 && y1 + 1 < inner.bottom as usize {
            let (y, half) = (y0.midpoint(y1) as f32, 4.0 * scale);
            let (top, bottom) = ((y - half).max(whole.top), (y + half).min(whole.bottom));
            out.push(Rect { left: x0 as f32 - 1.0, right: x1 as f32 + 1.0, top, bottom });
        }
    }
    out
}

/// A row that is one sure number and scraps of a stamp: the places of the scraps. Empty when it is not such a row.
fn torn(letters: &[Letter], split: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let words: Vec<&[Letter]> = letters.split(|l| l.ch == ' ').filter(|w| !w.is_empty()).collect();
    let place = |w: &[Letter]| (w[0].at, w[w.len() - 1].at);
    let sure = |w: &[Letter]| {
        let (from, to) = place(w);
        w.iter().filter(|l| l.ch.is_ascii_digit()).count() > 2
            && w.iter().all(|l| l.sure > 0.85 && (l.ch.is_ascii_digit() || "/,.-".contains(l.ch)))
            && !split.iter().any(|s| s.0 < to && s.1 > from)
    };
    let (good, bad): (Vec<&[Letter]>, Vec<&[Letter]>) = words.into_iter().partition(|w| sure(w));
    let count = |w: &[&[Letter]]| w.iter().map(|w| w.len()).sum::<usize>();
    if good.len() == 1 && count(&good) > count(&bad) { bad.into_iter().map(place).collect() } else { vec![] }
}

/// Did the readers count a different number of letters in a word in capitals? «РШЕННЯ» and «РШШЕННЯ»: neither is right.
fn other_count(own: &[Letter], other: &[Letter]) -> bool {
    let words = |l: &[Letter]| -> Vec<Vec<Letter>> {
        l.split(|l| !l.ch.is_alphabetic()).filter(|w| !w.is_empty()).map(<[Letter]>::to_vec).collect()
    };
    let (own, other) = (words(own), words(other));
    let capital = |w: &[Letter]| w.iter().all(|l| l.ch.is_uppercase());
    own.len() == other.len()
        && own.iter().zip(&other).any(|(a, b)| a.len() > 3 && capital(a) && capital(b) && a.len() != b.len())
}

/// Did the second reading only add narrow letters to words in capitals? A new digit is never believed.
fn only_narrow(own: &[Letter], other: &[Letter]) -> bool {
    let mut rest = own.iter().map(|l| l.ch).peekable();
    let mut added = 0;
    for l in other {
        if rest.peek() == Some(&l.ch) {
            rest.next();
        } else if "ІЇI".contains(l.ch) {
            added += 1;
        } else {
            return false;
        }
    }
    rest.peek().is_none() && (1..3).contains(&added)
}

fn cyrillic(c: char) -> bool {
    ('\u{400}'..='\u{52F}').contains(&c)
}

#[derive(Clone)]
struct Letter {
    ch: char,
    /// How sure the model is, from 0 to 1.
    sure: f32,
    /// The middle of the letter, as a share of the box width.
    at: f32,
}

/// «БІК» and «Він» are read as "BIK" and "Bih" without a doubt, so confidence alone proves nothing. The first model must
/// have seen a letter that Cyrillic lacks, or a long word in capitals must consist of such letters in part.
fn surely_latin(own: &[Letter], other: &[Letter]) -> bool {
    let strange = |l: &Letter| l.ch.is_ascii_alphabetic() && twin(l.ch, false).is_none_or(|c| "ЈЅјѕ".contains(c));
    own.iter().any(strange)
        || other.len() >= 5 && other.iter().all(|l| l.ch.is_ascii_uppercase()) && other.iter().any(strange)
}

/// A name or a number with a letter that the model was not sure of.
fn shaky(word: &[Letter]) -> bool {
    let important = word.iter().any(|l| l.ch.is_ascii_digit())
        || word.iter().filter(|l| l.ch.is_alphabetic()).count() > 1 && word.iter().any(|l| l.ch.is_uppercase());
    important && word.iter().any(|l| l.ch.is_alphanumeric() && l.sure < SHAKY)
}

/// An account number with a wrong checksum, or a date like «01,12.2024».
fn suspicious(glyphs: &[Glyph]) -> bool {
    let words: Vec<String> = glyphs
        .chunk_by(|_, next| !next.gap)
        .map(|w| {
            w.iter()
                .map(|g| g.ch)
                .filter(|&c| plain_digit(c).is_none())
                .collect::<String>()
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_string()
        })
        .collect();
    // «284756¹»: a mark, or the last digit of a number that seemed raised? Only a person can tell.
    let mark = |w: &[Glyph]| w.iter().any(|g| plain_digit(g.ch).is_some()) && w.iter().any(|g| g.ch.is_ascii_digit());
    if glyphs.chunk_by(|_, next| !next.gap).any(mark) {
        return true;
    }
    let date = |w: &String| {
        let signs: Vec<char> = w.chars().filter(|c| !c.is_ascii_digit()).collect();
        let sizes: Vec<usize> = w.split(|c: char| !c.is_ascii_digit()).map(str::len).collect();
        matches!(sizes[..], [1 | 2, 2, 4]) && signs[0] != signs[1]
    };
    // «3Y64»: a letter of the country became a digit. A group inside a longer number may look the same.
    let code = |w: &String| w.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let misread = |from: usize| {
        let start = &words[from].as_bytes()[..2];
        let inside = from > 0 && code(&words[from - 1]) && words[from - 1].contains(|c: char| c.is_ascii_digit());
        code(&words[from]) && start.iter().any(u8::is_ascii_uppercase) && !inside
    };
    let account = |from: usize| {
        let start = words[from].as_bytes();
        if start.len() < 4
            || !(start[..2].iter().all(u8::is_ascii_uppercase) || misread(from))
            || !start[2..4].iter().all(u8::is_ascii_digit)
        {
            return false;
        }
        // The number may be printed in groups of four.
        let mut whole = String::new();
        for word in &words[from..] {
            if !word.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) || whole.len() + word.len() > 34 {
                break;
            }
            whole.push_str(word);
            if is_account(&whole.chars().collect::<Vec<_>>()) {
                return false;
            }
        }
        whole.len() >= 15
    };
    // The bottom lines of a passport have a fixed length: a lost sign shows.
    let all: Vec<char> = glyphs.iter().map(|g| g.ch).collect();
    let machine = all.windows(3).any(|w| w == ['<'; 3]) && !matches!(all.len(), 30 | 36 | 44);
    machine || words.iter().any(date) || (0..words.len()).any(account)
}

/// More threads read a page hardly faster and use much more power.
const THREADS: usize = 4;

/// A line reading model and its characters.
struct Reader {
    model: Session,
    signs: Vec<char>,
    /// The same shape in the other alphabet.
    twins: Vec<Option<usize>>,
    /// This model loses letters unless the line is followed by empty space.
    tail: bool,
}

pub struct Eyes {
    lines: Session,
    /// Stamps and pictures on the sheet. May be absent.
    regions: Option<Session>,
    /// Cyrillic and basic Latin.
    letters: Reader,
    /// The same letters, read by a larger and slower model: for rows the first one is not sure of. May be absent.
    careful: Option<Reader>,
    /// An older reader. It errs in other places, so it is a witness for digits. May be absent.
    witness: Option<Reader>,
    /// All of Latin; reads Italian, account numbers and codes more accurately.
    latin: Reader,
    /// The person has turned the sheet: which side is up is not guessed.
    pub(crate) as_given: bool,
}

/// A slant that moves the edge of a sheet by about a hundredth of its side.
const FAR: f32 = 0.02;

/// The box of a row and its slant.
type Found = (Rect, f32);

impl Eyes {
    /// The recognition files are in one folder: `onnxruntime`, `lines.onnx`,
    /// `letters` and `latin` (`.onnx` and `.txt`).
    pub fn open(folder: &Path) -> Option<Self> {
        static STARTED: OnceLock<Option<Environment>> = OnceLock::new();
        let library = folder.join(if cfg!(windows) { "onnxruntime.dll" } else { "libonnxruntime.so" });
        // Full path: Windows may have its own old library with the same name.
        // A clean Windows has no Microsoft libraries, and it will not look for them next to `onnxruntime.dll`.
        if cfg!(windows) {
            for name in ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll"] {
                let _ = ort::util::preload_dylib(folder.join(name));
            }
        }
        let start = || ort::init_from(&library).ok()?.with_telemetry(false).build().ok();
        let started = STARTED.get_or_init(|| library.is_file().then(start).flatten()).as_ref()?;
        let session = |name: &str| {
            Session::builder(started)
                .ok()?
                .with_intra_threads(speed::threads(THREADS))
                .ok()?
                // Threads that wait for work in a loop heat the processor for nothing.
                .with_config_entry("session.intra_op.allow_spinning", "0")
                .ok()?
                .with_log_level(ort::logging::LogLevel::Error)
                .ok()?
                .commit_from_file(folder.join(name))
                .ok()
        };
        let reader = |name: &str, list: &str| {
            let tail = name != list;
            // The zeroth character is "nothing", the last one is a space.
            let list = std::fs::read_to_string(folder.join(format!("{list}.txt"))).ok()?;
            let signs = std::iter::once('\0').chain(list.lines().map(|l| l.chars().next().unwrap_or(' '))).chain([' ']);
            let signs: Vec<char> = signs.collect();
            let twins =
                signs.iter().map(|&c| twin(c, cyrillic(c)).and_then(|t| signs.iter().position(|&s| s == t))).collect();
            Some(Reader { model: session(&format!("{name}.onnx"))?, signs, twins, tail })
        };
        Some(Self {
            lines: session("lines.onnx")?,
            regions: session("layout.onnx"),
            letters: reader("letters-small", "letters").or_else(|| reader("letters", "letters"))?,
            careful: reader("letters-medium", "letters"),
            witness: folder.join("letters-small.onnx").is_file().then(|| reader("letters", "letters")).flatten(),
            latin: reader("latin", "latin")?,
            as_given: false,
        })
    }

    /// Reads the image and lays it out as one Word page in `page`. Returns confidence from 0 to 1.
    pub fn read(&mut self, picture: &Picture, page: &mut Page) -> Option<f32> {
        // A photo is made as large as a sheet of paper; a page of a PDF knows its own size.
        let cut = scan::sheet(picture);
        let scale = match &cut {
            None if page.width > 0.0 => picture.width as f32 / page.width,
            _ => SCALE,
        };
        let (mut picture, found, turned) = self.upright(cut.as_ref().unwrap_or(picture))?;
        let (cx, cy) = (picture.width as f32 / 2.0, picture.height as f32 / 2.0);
        let slopes: Vec<_> = found
            .iter()
            .filter(|(a, _)| a.right - a.left > 6.0 * (a.bottom - a.top) || a.right - a.left > cx / 2.0)
            .map(|(a, slope)| (a.left.midpoint(a.right) - cx, a.top.midpoint(a.bottom) - cy, *slope, a.right - a.left))
            .collect();
        let mut bent = bend(&slopes, (cx, cy), 0.006);
        let turn = bent.map_or(0.0, |b| -b.slant[0]);
        let edge = |x: fn(&Rect) -> f32, off: f32| {
            let points: Vec<_> = found.iter().map(|(a, _)| (x(a) - cx, a.top.midpoint(a.bottom) - cy)).collect();
            upright_edge(&points, cx * 2.0, cy * 2.0, turn, off)
        };
        let (lean, lean_by_x) = match (edge(|a| a.left, 0.05), edge(|a| a.right, 0.05)) {
            (Some(a), Some(b)) if b.1 - a.1 > cx * 0.6 => {
                let k = (b.0 - a.0) / (b.1 - a.1);
                (a.0 - k * a.1, k)
            }
            // One edge alone that contradicts the rows is a line through indents: the true one is closer to them.
            (Some(a), None) | (None, Some(a)) if (a.0 - turn).abs() > 0.03 => {
                (edge(|a| a.left, 0.025).or_else(|| edge(|a| a.right, 0.025)).map_or(turn, |n| n.0), 0.0)
            }
            (Some(a), _) | (None, Some(a)) => (a.0, 0.0),
            // A sheet that only lies askew.
            _ => (turn, 0.0),
        };
        // The boxes know only how a whole line lies. How it curves is seen in the levelled picture.
        for _ in 0..2 {
            let first = bent.unwrap_or(Bend::flat((cx, cy)));
            let level = if bent.is_some() { picture.unbend(first) } else { picture.clone() };
            let mut more = curves(&level, &found.iter().map(|(a, slope)| first.moved(a, *slope)).collect::<Vec<_>>());
            more.extend(strokes(&level, 0));
            let Some(more) = bend(&more, (cx, cy), 0.0015) else { break };
            bent = Some(Bend { slant: std::array::from_fn(|i| first.slant[i] + more.slant[i]), ..first });
        }
        // Borders of a table show what is upright better than the ends of rows.
        let flat = bent.map(|b| picture.unbend(b));
        let (lean, lean_by_x) = upright_strokes(flat.as_ref().unwrap_or(&picture)).unwrap_or((lean, lean_by_x));
        if bent.is_some() || lean.abs() + lean_by_x.abs() * cx > 0.003 {
            let bend = bent.get_or_insert(Bend::flat((cx, cy)));
            (bend.lean, bend.lean_by_x) = (lean, lean_by_x);
            picture = picture.unbend(*bend);
        }
        let bent = bent.is_some_and(|b| b.slant.iter().chain([&b.lean, &b.lean_by_x]).any(|v| v.abs() > FAR));
        page.moved = cut.is_some() || turned || bent;
        let (mut seen, glyphs, sure) = self.see(&picture, scale)?;
        (page.width, page.height) = (seen.width, seen.height);
        page.glyphs = glyphs;
        page.lines = seen.rules.clone();
        page.turned.clear();
        page.images.clear();
        page.quality = Quality::Seen;
        let own = scan_page::for_text(&seen);
        page.unstamped = scan_page::spread(own.as_ref().unwrap_or(&seen))
            .or_else(|| own.map(|s| scan_page::page(s, &|r| piece(&picture, r, scale))));
        // The text form says these places in words of its own.
        scan_page::keep_room(&mut seen);
        let (mut blocks, margins) = scan_page::page(seen, &|r| piece(&picture, r, scale));
        let sure = scan_page::sure(&mut blocks, sure);
        page.blocks = Some((blocks, margins));
        Some(sure)
    }

    /// Reads the pictures with text on an otherwise ordinary page: a scan or a screenshot put into a document.
    /// The answer is how sure the worst reading is; the page keeps it for each picture.
    pub fn read_pictures(&mut self, page: &mut Page) -> Option<f32> {
        page.read_pictures(|picture, place| self.picture_blocks(picture, place))
    }

    /// The text of a picture that lies at `place` of an otherwise ordinary page, as blocks for a text area as wide as
    /// the picture. `None`: it is a photo, a logo, or nothing could be read, so the picture itself must stay.
    pub(crate) fn picture_blocks(&mut self, picture: &Picture, place: &Rect) -> Option<(Vec<Block>, f32)> {
        let scale = picture.width as f32 / (place.right - place.left).max(1.0);
        // The rest counts in dots of a page, so the picture is brought to the size it has there.
        let fitting = ((scale / SCALE - 1.0).abs() > 0.1).then(|| {
            let side = |v: f32| ((v * SCALE) as usize).clamp(8, 5000);
            picture.resized(side(place.right - place.left), side(place.bottom - place.top))
        });
        let picture = fitting.as_ref().unwrap_or(picture);
        let scale = picture.width as f32 / (place.right - place.left).max(1.0);
        let (seen, _, sure) = self.see(picture, scale)?;
        if sure < 0.8 {
            return None;
        }
        let mut blocks = scan_page::inset(seen, place, &|r| piece(picture, r, scale))?;
        let sure = scan_page::sure(&mut blocks, sure);
        Some((blocks, sure))
    }

    /// Everything on a straight sheet: rows of text, tables, rules, and pictures of what is not text.
    fn see(&mut self, picture: &Picture, scale: f32) -> Option<(Seen, Vec<Glyph>, f32)> {
        let regions = self.regions.as_mut().and_then(|m| scan_regions::find(m, picture)).unwrap_or_default();
        let known: Vec<Rect> = regions.iter().map(|r| r.1).collect();
        let even = scan_ink::without_fold(picture);
        let picture = even.as_ref().unwrap_or(picture);
        let (fills, flat) = scan_ink::fills(picture, &known, scale);
        let picture = flat.as_ref().unwrap_or(picture);
        let (light, paint) = (Light::of(picture), Paint::of(picture));
        let mut all = scan_ink::rules(picture, &light, &paint, scale);
        // The border of a painted cell is lost in its paint.
        let drawn = all.clone();
        let edges: Vec<scan_ink::Rule> = fills.iter().flat_map(|f| f.edges(scale)).collect();
        all.extend(edges.iter().copied());
        // The top and the bottom of a round stamp are nearly straight.
        all.retain(|r| {
            let (x, y) = (r.left.midpoint(r.right) as f32, r.top.midpoint(r.bottom) as f32);
            !regions.iter().any(|(kind, s)| {
                let high = s.bottom - s.top;
                let edge = (y - s.top).min(s.bottom - y).abs() < high * 0.12;
                let short = ((r.right - r.left) as f32) < (s.right - s.left) * 0.6;
                let inside = x > s.left && x < s.right && y > s.top - 3.0 && y < s.bottom + 3.0;
                *kind == Kind::Seal && short && inside && (edge || !r.flat)
            })
        });
        let points = |r: &scan_ink::Rule| {
            let (x, y) = (r.left.midpoint(r.right) as f32 / scale, r.top.midpoint(r.bottom) as f32 / scale);
            let end = |v: usize| v as f32 / scale;
            if r.flat {
                Rect { left: end(r.left), right: end(r.right), top: y, bottom: y }
            } else {
                Rect { left: x, right: x, top: end(r.top), bottom: end(r.bottom) }
            }
        };
        let sheet = (picture.width as f32 / scale, picture.height as f32 / scale);
        let drawn: Vec<Rect> = drawn.iter().filter(|r| r.flat).map(points).collect();
        let (grids, mut rules) = scan_page::grids(&all.iter().map(points).collect::<Vec<_>>(), sheet);
        // The end of the paint that is no border of a cell is not a line either, unless a line is drawn there.
        rules.retain(|l| {
            let along = |e: &Rect| (e.top - l.top).abs() < 1.5 && e.left < l.right && e.right > l.left;
            let painted = edges.iter().filter(|e| e.flat).map(points).any(|e| along(&e));
            !painted || drawn.iter().any(along)
        });
        // Only real rules are wiped off; a stroke that nobody claimed may be a part of a stamp.
        let real: Vec<scan_ink::Rule> = all
            .into_iter()
            .filter(|r| {
                let p = points(r);
                let near = |l: &Rect| {
                    (l.top == l.bottom) == r.flat
                        && p.left >= l.left - 3.0
                        && p.right <= l.right + 3.0
                        && p.top >= l.top - 3.0
                        && p.bottom <= l.bottom + 3.0
                };
                rules.iter().chain(grids.iter().flat_map(|g| &g.lines)).any(near)
            })
            .collect();
        let mut bare = picture.clone();
        scan_ink::erase(&mut bare, &paint, &real);
        let (black, coloured) = paint.without(&bare);
        let seals: Vec<Rect> = regions.iter().filter(|r| r.0 == Kind::Seal).map(|r| r.1).collect();
        // Print is read without the stamps that lie over it, then coloured print is added.
        let mut areas: Vec<(Rect, bool)> =
            self.areas(&black, &grids, &seals, scale)?.into_iter().map(|a| (a, false)).collect();
        // What a coloured pen leaves behind is not print.
        areas.retain(|(a, _)| share(&coloured, picture.width, a) < 0.6 * ink(&light, &bare, a));
        if coloured.iter().filter(|c| **c).count() * 4000 > coloured.len() {
            for a in self.areas(&bare, &grids, &seals, scale)? {
                let own = share(&coloured, picture.width, &a);
                let known = areas.iter().any(|(b, _)| overlap(&a, b) > 0.3);
                if own > 0.02 && !known {
                    areas.push((a, true));
                }
            }
        }
        // The other side of thin paper shows through: such rows are much paler than the rest.
        let strength = |a: &Rect, own: bool| depth(&light, if own { &bare } else { &black }, a);
        let mut usual: Vec<f32> = areas.iter().map(|(a, own)| strength(a, *own)).collect();
        usual.sort_by(f32::total_cmp);
        let usual = usual.get(usual.len() * 2 / 3).copied().unwrap_or(0.0);
        areas.retain(|(a, own)| strength(a, *own) > 0.4 * usual);
        areas = rows_apart(areas, |a, own| two_rows(&light, &black, a, own, scale));
        // The finder misses a single digit in a cell, and a dash that means «nothing».
        let mut dashes: Vec<Rect> = Vec::new();
        for cell in grids.iter().flat_map(scan_page::Grid::cells) {
            let [left, top, right, bottom] = [cell.left, cell.top, cell.right, cell.bottom].map(|v| v * scale);
            let cell = Rect { left: left + 5.0, top: top + 5.0, right: right - 5.0, bottom: bottom - 5.0 };
            let used =
                |a: &Rect| a.left < cell.right && a.right > cell.left && a.top < cell.bottom && a.bottom > cell.top;
            if !areas.iter().any(|a| used(&a.0))
                && let Some((a, dash)) = lonely(&light, &black, &cell, scale)
            {
                if dash {
                    dashes.push(a);
                }
                areas.push((a, false));
            }
        }
        let mut read = Vec::new();
        for (area, own) in areas {
            let sheet = if own { &bare } else { &black };
            if dashes.contains(&area) {
                let letters = || vec![Letter { ch: '-', sure: 1.0, at: 0.5 }];
                let line = Line {
                    letters: letters(),
                    trust: 1.0,
                    cyrillic: letters(),
                    foreign: false,
                    split: vec![],
                    odd: false,
                };
                read.push((area, own, line));
                continue;
            }
            let pen = own || slanted(sheet, &area, 150.0);
            let mut line = self.row(sheet, &area, pen)?;
            if line.trust < SURE && line.letters.len() < 3 {
                // One letter is read better with some paper around it.
                let more = 0.6 * (area.bottom - area.top);
                let (left, right) = ((area.left - more).max(0.0), (area.right + more).min(sheet.width as f32));
                let other = self.row(sheet, &Rect { left, right, ..area }, pen)?;
                if other.trust > line.trust && other.letters.len() == line.letters.len() {
                    let at =
                        |v: f32| ((left + v * (right - left) - area.left) / (area.right - area.left)).clamp(0.0, 1.0);
                    line = other;
                    line.letters.iter_mut().chain(&mut line.cyrillic).for_each(|l| l.at = at(l.at));
                }
            }
            read.push((area, own, line));
        }
        by_column(&mut read, &grids, scale);
        let known: Vec<Rect> = read.iter().map(|r| r.0).chain(regions.iter().map(|r| r.1)).collect();
        for area in lone_dashes(&black, &light, &grids, &known, scale) {
            let letters = vec![Letter { ch: '-', sure: CLEAR, at: 0.5 }];
            let cyrillic = letters.clone();
            read.push((
                area,
                false,
                Line { letters, cyrillic, trust: CLEAR, foreign: false, split: vec![], odd: false },
            ));
        }
        let within = |a: &Rect, r: &Rect| {
            let (x, y) = (a.left.midpoint(a.right), a.top.midpoint(a.bottom));
            let wide = a.right - a.left < 1.05 * (r.right - r.left);
            wide && x > r.left && x < r.right && y > r.top && y < r.bottom
        };
        // A picture full of clear text is not a picture.
        let regions: Vec<(Kind, Rect)> = regions
            .into_iter()
            .filter(|(kind, r)| {
                let clear = read.iter().filter(|(a, _, l)| within(a, r) && l.trust > 0.95 && l.letters.len() > 6);
                *kind == Kind::Seal || clear.count() < 5
            })
            // A stamp melted with signatures looks like a picture to the model. A round logo stands alone.
            .map(|(kind, r)| {
                let (wide, high) = ((r.right - r.left) / scale, (r.bottom - r.top) / scale);
                if kind == Kind::Seal || wide.min(high) < 50.0 || wide.max(high) > 420.0 {
                    return (kind, r);
                }
                let r = Rect { left: r.left.max(0.0).floor(), top: r.top.max(0.0).floor(), ..r };
                let dots = bare.cut(&r);
                match kinds::ring(&dots, None, scale) {
                    Some(o) if kinds::is_blue(&dots) || !kinds::beyond(&dots, &[o], scale).is_empty() => {
                        let o = kinds::Ring { x: o.x + r.left, y: o.y + r.top, ..o };
                        (Kind::Seal, o.rect())
                    }
                    _ => (kind, r),
                }
            })
            .collect();
        // Confidently read lines decide which alphabet the page is in.
        let firm = |f: fn(char) -> bool| {
            read.iter().filter(|r| r.2.trust > CLEAR).flat_map(|r| &r.2.letters).filter(|l| f(l.ch)).count()
        };
        let russian = firm(cyrillic) > 3 * firm(|c| c.is_ascii_alphabetic());
        let mut out = Seen {
            width: picture.width as f32 / scale,
            height: picture.height as f32 / scale,
            rows: Vec::new(),
            grids,
            rules,
            cuts: Vec::new(),
            fields: Vec::new(),
        };
        let (mut glyphs, mut taken) = (Vec::new(), Vec::new());
        // Rows of a pen, and words of the document that a stamp made unreadable.
        let (mut hands, mut unread): (Vec<Rect>, Vec<Rect>) = (Vec::new(), Vec::new());
        // Rows inside of stamps and pictures, and whether they are coloured.
        let mut under: Vec<(Rect, bool)> = Vec::new();
        let mut whole: Vec<Rect> = regions.iter().map(|r| r.1).collect();
        let has_colour = |r: &Rect| share(&coloured, picture.width, r) > 0.25 * ink(&light, &bare, r);
        let mut heights: Vec<f32> = read.iter().map(|r| r.0.bottom - r.0.top).collect();
        heights.sort_by(f32::total_cmp);
        let usual_high = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
        let (mut sure, mut count) = (0.0, 0usize);
        let read_areas: Vec<Rect> = read.iter().map(|r| r.0).collect();
        let sure_areas: Vec<Rect> = read.iter().filter(|r| r.2.trust > 0.75).map(|r| r.0).collect();
        for (area, own, mut line) in read {
            let latin = line.letters.iter().any(|l| l.ch.is_ascii_alphabetic());
            if russian && latin && line.trust < CLEAR && !line.foreign {
                line.letters = line.cyrillic;
            }
            tidy(&mut line.letters);
            if russian {
                account(&mut line.letters);
            }
            // The alphabets doubt between «с» and «С» in a row of capitals, and that alone makes the trust low.
            if line.trust > 0.62 && line.trust < 0.8 && line.split.is_empty() && capitals(&mut line.letters) {
                (line.trust, line.odd) = (0.8, true);
            }
            let shown = line.letters.iter().filter(|l| l.ch != ' ').count();
            if shown == 0 {
                continue;
            }
            let color = if own { paint.ink(&bare, &light, &area) } else { None };
            // Pens and stamps are blue or violet.
            let pen = own && color.is_none_or(|c| c[2] > c[0].saturating_add(12));
            // Letters of a stamp belong to its picture. Black print under a coloured stamp is still print. In a black
            // and white scan the letters of a stamp are capitals, and a row under it counts when it is certain.
            let clear = line.trust > 0.93
                && line.split.is_empty()
                && shown > 4
                && area.bottom - area.top > 0.75 * usual_high
                && line.letters.iter().any(|l| l.ch.is_lowercase() || l.ch.is_ascii_digit());
            // A number in a cell is print also when the edge of a stamp touches it; only the rest of the row is stamp.
            let (x, y) = (area.left.midpoint(area.right) / scale, area.top.midpoint(area.bottom) / scale);
            let mut clear = clear;
            if !clear && !own && area.bottom - area.top > 0.75 * usual_high && out.grids.iter().any(|g| g.holds(x, y)) {
                let torn = torn(&line.letters, &line.split);
                clear = !torn.is_empty();
                line.split.extend(torn);
            }
            let stamped = regions.iter().any(|(kind, r)| {
                within(&area, r)
                    && !(*kind == Kind::Seal && !own && line.trust > 0.82 && has_colour(r))
                    && !(*kind == Kind::Seal && clear)
            });
            // Handwriting is one picture when a part of it is in doubt; in print only the word is.
            let lost: f32 = line.split.iter().map(|s| s.1 - s.0 + 0.02).sum();
            let hand = pen || slanted(if own { &bare } else { &black }, &area, 150.0);
            let doubted = hand && lost > if pen { 0.0 } else { 0.3 };
            let mut doubt = !line.split.is_empty() || line.odd && !stamped;
            // A dash in a cell of a table means «nothing».
            let dash = line.trust > 0.85
                && matches!(&line.letters[..], [l] if "-–—".contains(l.ch))
                && out
                    .grids
                    .iter()
                    .any(|g| g.holds(area.left.midpoint(area.right) / scale, area.top.midpoint(area.bottom) / scale));
            if dash && !stamped {
                let (x0, x1, y) = (area.left / scale, area.right / scale, area.top.midpoint(area.bottom) / scale);
                let size = (usual_high / scale * 0.75).clamp(6.0, 14.0);
                let middle = x0.midpoint(x1);
                let half = (0.17 * size).min((x1 - x0) / 2.0);
                let ink = 0.02 * size * size;
                let word = scan_page::Word { text: "-".into(), left: middle - half, right: middle + half, ink };
                let base = y + 0.25 * size;
                out.rows.push(scan_page::Row {
                    written: vec![],
                    words: vec![word],
                    base,
                    size,
                    italic: false,
                    color: None,
                    soiled: false,
                    stamp: false,
                    doubt,
                });
                taken.push((area, own));
                continue;
            }
            if stamped || doubted || !printed(&line.letters, line.trust, pen) {
                // Handwriting, a stamp, dirt: a picture says more than guessed letters.
                whole.push(area);
                if stamped {
                    under.push((area, own));
                } else if hand {
                    hands.push(area);
                } else if area.bottom - area.top > 0.5 * usual_high {
                    unread.push(area);
                }
                continue;
            }
            sure += line.trust * shown as f32;
            count += shown;
            doubt |= nonsense(&line.letters) || line.letters.split(|l| l.ch == ' ').any(shaky);
            let sheet = if own { &bare } else { &black };
            let mut row = place(sheet, &area, line.letters, scale);
            if russian {
                number_sign(&mut row.glyphs);
            }
            doubt |= suspicious(&row.glyphs);
            if row.glyphs.is_empty() {
                continue;
            }
            let mut found = words(sheet, &area, &row, color, scale);
            // What is left of a pen beside the print looks like digits.
            let dyed = |w: &scan_page::Word| {
                let own = Rect { left: w.left * scale, right: w.right * scale, ..area };
                share(&coloured, picture.width, &own) / ink(&light, &bare, &own).max(0.001)
            };
            let seal = regions.iter().any(|(kind, r)| *kind == Kind::Seal && overlap(&area, r) > 0.0);
            if fills.iter().any(|f| f.dark() && f.share(&area) > 0.6) {
                found.color = Some([255; 3]);
            }
            found.soiled = !own && (seal || share(&coloured, picture.width, &area) > 0.02);
            let width = area.right - area.left;
            let split = |w: &scan_page::Word| {
                let at = |v: f32| (v * scale - area.left) / width;
                line.split.iter().any(|s| s.0 < at(w.right) && s.1 > at(w.left))
            };
            let first = found.words.first().map(|w| w.left);
            let tick = |w: &scan_page::Word| {
                let own = Rect { left: w.left * scale, right: w.right * scale, ..area };
                Some(w.left) == first && w.text.chars().count() < 3 && frame(&light, sheet, &own)
            };
            // A full stop as wide and high as a letter holds a letter that the reader dropped.
            let swallowed = |w: &scan_page::Word| {
                let own = Rect { left: w.left * scale, right: w.right * scale, ..area };
                w.text.chars().all(|c| ".,·•".contains(c)) && missed(&light, sheet, &own, row.size * scale)
            };
            // «83,» under the edge of a stamp was 83,7: the last digit is hidden, and no reader says so.
            let hidden = |w: &scan_page::Word| {
                let (left, right) = (w.left * scale, w.right * scale);
                let under = |r: &Rect| left < r.right && right > r.left && area.top < r.bottom && area.bottom > r.top;
                broken_off(&w.text) && regions.iter().any(|(kind, r)| *kind == Kind::Seal && under(r))
            };
            doubt |= found.words.iter().any(hidden);
            let print = |w: &scan_page::Word| {
                !split(w)
                    && !tick(w)
                    && !swallowed(w)
                    && !hidden(w)
                    && (own || seal || w.text.chars().count() > 4 || dyed(w) < 0.45)
            };
            let mut good: Vec<bool> = found.words.iter().map(print).collect();
            // A word that leaves the row as a picture leaves a hole in a sentence; a box with a tick does not.
            doubt |= found.words.iter().zip(&good).any(|(w, good)| !good && !tick(w));
            // A number stays whole: «1 318», a phone. So does a s p a c e d word.
            let number = |w: &scan_page::Word| {
                w.text.contains(|c: char| c.is_ascii_digit()) && !w.text.contains(char::is_alphabetic)
            };
            let one = |a: &scan_page::Word, b: &scan_page::Word| {
                let letter = |w: &scan_page::Word| w.text.chars().count() == 1 && w.text.contains(char::is_alphabetic);
                b.left - a.right < 0.7 * row.size && number(a) && number(b)
                    || b.left - a.right < 1.2 * row.size && letter(a) && letter(b)
            };
            // Ink between the words is a letter that the reader dropped: it must not vanish. Beside a number it may be a
            // digit of it, and «318» with a picture of 1 over it would be read as a whole number.
            let more = row.size * scale;
            let mut gaps: Vec<(f32, f32)> = Vec::new();
            let ends = (area.left / scale, area.right / scale);
            for i in 0..=found.words.len() {
                let (before, after) = (i.checked_sub(1).and_then(|i| found.words.get(i)), found.words.get(i));
                let (from, to) = (before.map_or(ends.0, |w| w.right), after.map_or(ends.1, |w| w.left));
                let gap = Rect { left: from * scale + 0.08 * more, right: to * scale - 0.08 * more, ..area };
                if gap.right - gap.left <= 0.3 * more || !missed(&light, sheet, &gap, more) {
                    continue;
                }
                if to - from < 1.2 * row.size {
                    if after.is_some_and(number) {
                        good[i] = false;
                    }
                    if i > 0 && before.is_some_and(number) {
                        good[i - 1] = false;
                    }
                }
                whole.push(gap);
                unread.extend((seal && !own).then_some(gap));
                gaps.push((from + 0.01, to - 0.01));
                doubt = true;
            }
            // The box of a row may end at the rim of a stamp: «308-44» was 308-44-12. What is cut short looks whole, so ink
            // that goes on from the row is said to be unread. After a word it must follow without a space.
            let high = more.min(usual_high);
            let ends = [(found.words.last(), true), (found.words.first(), false)];
            for (w, after) in ends.into_iter().filter_map(|(w, after)| Some((w?, after))) {
                let letter = if after { w.text.chars().next_back() } else { w.text.chars().next() };
                if own || !letter.is_some_and(char::is_alphanumeric) {
                    continue;
                }
                let strip = |from: f32, to: f32| {
                    let (left, right) = if after {
                        (w.right * scale + from * high, w.right * scale + to * high)
                    } else {
                        (w.left * scale - to * high, w.left * scale - from * high)
                    };
                    Rect { left, right, ..area }
                };
                let next = strip(0.05, 0.85);
                let stamped = regions.iter().any(|(kind, r)| *kind == Kind::Seal && overlap(&next, r) > 0.4);
                let other = |a: &Rect| overlap(&next, a) > 0.5 && (a.left - area.left).abs() > 1.0;
                let goes_on = number(w) || missed(&light, sheet, &strip(0.05, 0.3), 0.5 * high);
                if stamped && goes_on && !sure_areas.iter().any(other) && missed(&light, sheet, &next, high) {
                    unread.push(next);
                    doubt = true;
                }
            }
            let mut from = 0;
            for near in found.words.chunk_by(one) {
                let own = &mut good[from..from + near.len()];
                let all = own.iter().all(|g| *g);
                own.fill(all);
                from += near.len();
            }
            // Beside a picture the box of a word is narrow, otherwise it would take a part of the picture.
            let place = |left: f32, right: f32, ends: (bool, bool)| Rect {
                left: left * scale - if ends.0 { 0.3 } else { 0.08 } * more,
                right: right * scale + if ends.1 { 0.3 } else { 0.08 } * more,
                top: area.top - 0.12 * more,
                bottom: area.bottom + 0.12 * more,
            };
            // A word that is not text becomes a picture. So does everything in the row that gave no letters: a box
            // with a tick, dots, a sign.
            let mut from = 0;
            for near in good.chunk_by(|a, b| a == b) {
                let (first, last) = (&found.words[from], &found.words[from + near.len() - 1]);
                if !near[0] {
                    let place = Rect { left: first.left * scale - 2.0, right: last.right * scale + 2.0, ..area };
                    whole.push(place);
                    unread.extend((seal && !own).then_some(place));
                    hands.extend(hand.then_some(place));
                }
                from += near.len();
            }
            let mut pictures = gaps;
            pictures.extend(found.words.iter().zip(&good).filter(|w| !w.1).map(|w| (w.0.left, w.0.right)));
            let mut keep = good.iter();
            found.words.retain(|_| keep.next().copied().unwrap_or(true));
            glyphs.extend(
                row.glyphs
                    .iter()
                    .filter(|g| {
                        let middle = g.left.midpoint(g.right);
                        found.words.iter().any(|w| w.left <= middle && w.right >= middle)
                    })
                    .cloned(),
            );
            let apart = |a: &scan_page::Word, b: &scan_page::Word| {
                b.left - a.right > 1.5 * row.size || pictures.iter().any(|p| p.0 > a.left && p.1 < b.right)
            };
            for near in found.words.chunk_by(|a, b| !apart(a, b)) {
                let (left, right) = (near[0].left, near[near.len() - 1].right);
                let free = |from: f32, to: f32| !pictures.iter().any(|p| p.1 > from && p.0 < to);
                let ends = (free(left - row.size, left), free(right, right + row.size));
                taken.push((place(left, right, ends), own));
            }
            if !found.words.is_empty() {
                found.doubt = doubt;
                found.stamp = own && regions.iter().any(|(k, r)| *k == Kind::Seal && within(&area, r) && has_colour(r));
                out.rows.push(found);
            }
        }
        let rest = Rest {
            picture: &bare,
            light: &light,
            paint: &paint,
            coloured: &coloured,
            read: &taken,
            whole: &whole,
            scale,
        };
        out.cuts = rest.cuts();
        // White letters stay white only where their ground is painted again.
        for r in &mut out.rows {
            let (x, y) = (r.words[0].left + 1.0, r.base - 0.3 * r.size);
            if r.color == Some([255; 3]) && !out.grids.iter().any(|g| g.holds(x, y)) {
                r.color = None;
            }
        }
        for g in &mut out.grids {
            let shade = |cell: Rect| {
                let [left, top, right, bottom] = [cell.left, cell.top, cell.right, cell.bottom].map(|v| v * scale);
                let area = Rect { left, top, right, bottom };
                let own = fills.iter().find(|f| f.share(&area) > 0.55)?;
                Some([2, 1, 0].map(|c| own.colour[c] as u8))
            };
            // Crumbs along the edges of a painted cell are not a picture.
            out.cuts.retain(|c| {
                let Place::OnPage { left, top, .. } = c.place else { return true };
                let wide = Rect {
                    left: (left - 3.0) * scale,
                    top: (top - 3.0) * scale,
                    right: (left + c.width + 3.0) * scale,
                    bottom: (top + c.height + 3.0) * scale,
                };
                let (short, long) = (c.width.min(c.height), c.width.max(c.height));
                !(fills.iter().any(|f| f.share(&wide) > 0.2) && (short < 5.0 && long > 12.0 || long < 6.0))
            });
            // A painted cell hides the picture that lies behind the text: the picture matters more.
            let hides = |cell: &Rect| {
                out.cuts.iter().any(|c| {
                    let Place::OnPage { left, top, .. } = c.place else { return false };
                    left < cell.right - 1.0
                        && left + c.width > cell.left + 1.0
                        && top < cell.bottom - 1.0
                        && top + c.height > cell.top + 1.0
                })
            };
            g.shades = g.cells().into_iter().map(|c| if hides(&c) { None } else { shade(c) }).collect();
            let plain: Vec<Rect> =
                g.cells().into_iter().zip(&g.shades).filter(|c| c.1.is_none()).map(|c| c.0).collect();
            for r in out.rows.iter_mut().filter(|r| r.color == Some([255; 3])) {
                let (x, y) = (r.words[0].left + 1.0, r.base - 0.3 * r.size);
                if plain.iter().any(|c| x > c.left && x < c.right && y > c.top && y < c.bottom) {
                    r.color = None;
                }
            }
        }
        let mut seals: Vec<(Rect, Option<kinds::Ring>)> = regions
            .iter()
            .filter(|r| r.0 == Kind::Seal)
            .map(|(_, r)| {
                let pad = 0.2 * (r.right - r.left).max(r.bottom - r.top);
                let (x, y) = ((r.left - pad).max(0.0).floor(), (r.top - pad).max(0.0).floor());
                let part = bare.cut(&Rect { left: x, top: y, right: r.right + pad, bottom: r.bottom + pad });
                let own = Rect { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y };
                let ring = kinds::ring(&part, Some(&own), scale);
                (*r, ring.map(|o| kinds::Ring { x: o.x + x, y: o.y + y, ..o }))
            })
            .collect();
        // A stamp that the model has not seen. A round logo stands alone, a stamp lies over something.
        for c in &out.cuts {
            let Place::OnPage { left, top, .. } = c.place else { continue };
            let [l, t, r, b] = [left, top, left + c.width, top + c.height].map(|v| v * scale);
            let own = Rect { left: l, top: t, right: r, bottom: b };
            let fits = c.width.min(c.height) > 50.0 && c.width.max(c.height) < 420.0;
            if !fits || regions.iter().any(|(_, r)| overlap(&own, r) > 0.3) {
                continue;
            }
            let Some(dots) = kinds::opened(&c.bytes, c.width, scale) else { continue };
            let Some(ring) = kinds::ring(&dots, None, scale) else { continue };
            if kinds::is_blue(&dots) || !kinds::beyond(&dots, &[ring], scale).is_empty() {
                let ring = kinds::Ring { x: ring.x + l, y: ring.y + t, ..ring };
                seals.push((ring.rect(), Some(ring)));
            }
        }
        // Is this ink a piece of a printed row?
        let in_row = |a: &Rect| {
            out.rows.iter().any(|r| {
                let (base, size) = (r.base * scale, r.size * scale);
                let ends = (r.words[0].left * scale, r.words[r.words.len() - 1].right * scale);
                let level = a.top > base - 1.35 * size && a.bottom < base + 0.55 * size && a.bottom > base - 0.4 * size;
                level && a.left < ends.1 + 9.0 * size && a.right > ends.0 - 3.0 * size
            })
        };
        // Black rows under a coloured stamp belong to the document. So do those outside of the rim, and those that go
        // on where a printed row breaks off.
        unread.extend(under.iter().filter(|(_, own)| !own).map(|u| u.0).filter(|a| {
            let (x, y) = (a.left.midpoint(a.right), a.top.midpoint(a.bottom));
            let in_seal = seals.iter().find(|(r, _)| within(a, r));
            let outside = in_seal.is_some_and(|(r, ring)| has_colour(r) || ring.is_some_and(|o| !o.has(x, y)));
            outside || in_row(a)
        }));
        // Black ink level with a row that no reader has seen under a coloured stamp.
        for (seal, _) in seals.iter().filter(|(r, _)| has_colour(r)) {
            for r in &out.rows {
                let (base, size) = (r.base * scale, r.size * scale);
                if base < seal.top || base - size > seal.bottom {
                    continue;
                }
                let used = |x: f32| r.words.iter().any(|w| x > w.left * scale - size && x < w.right * scale + size);
                // Letters of the stamp in one large box hide nothing.
                let known = |a: &Rect| read_areas.iter().any(|b| overlap(a, b) > 0.3 && b.bottom - b.top < 1.9 * size);
                let ends = (r.words[0].left * scale, r.words[r.words.len() - 1].right * scale);
                let step = 0.5 * size;
                let from = seal.left.max(ends.0 - 20.0 * size) - 2.0 * size;
                let count = ((seal.right.min(ends.1 + 20.0 * size) + 4.0 * size - from) / step).max(0.0) as usize;
                let part = |i: usize| {
                    let left = from + i as f32 * step;
                    Rect { left, top: base - 0.75 * size, right: left + step, bottom: base }
                };
                let full = |i: &usize| {
                    let a = part(*i);
                    a.left > 0.0 && !used(a.left.midpoint(a.right)) && !known(&a) && ink(&light, &black, &a) > 0.08
                };
                let full: Vec<Rect> = (0..count).filter(full).map(part).collect();
                unread.extend(joined(full, 0.8 * size).into_iter().filter(|a| a.right - a.left > 2.0 * size));
            }
        }
        // A signature under the stamp.
        for ring in seals.iter().filter_map(|s| s.1) {
            for l in out.rules.iter().filter(|l| l.bottom - l.top < 1.0 && (40.0..260.0).contains(&(l.right - l.left)))
            {
                let Some(r) = out.rows.iter().find(|r| (r.base - l.top).abs() < 0.6 * r.size) else { continue };
                let (size, y) = (r.size * scale, l.top * scale);
                let (left, right) = ((l.left * scale).max(ring.x - ring.r), (l.right * scale).min(ring.x + ring.r));
                if right - left < 0.3 * (l.right - l.left) * scale || (y - ring.y).abs() > ring.r {
                    continue;
                }
                let (left, top) = ((l.left * scale).floor(), (y - 1.7 * size).max(0.0).floor());
                let part = bare.cut(&Rect { left, top, right: l.right * scale, bottom: y + 0.9 * size });
                let own = kinds::Ring { x: ring.x - left, y: ring.y - top, ..ring };
                if let Some(s) = kinds::stroke(&part, &own, y - top, size, scale) {
                    let (left, right) = (s.left + left, s.right + left);
                    hands.push(Rect { left, right, top: s.top + top, bottom: s.bottom + top });
                }
            }
        }
        // A pen over the stamp: letters of the rim are rarely level with a row.
        hands.extend(under.iter().filter(|(a, own)| *own && in_row(a)).map(|u| u.0));
        let spot = |r: &Rect| {
            let [left, top, right, bottom] = [r.left, r.top, r.right, r.bottom].map(|v| v / scale);
            crate::blocks::spot(&Rect { left, top, right, bottom })
        };
        let mut counted = vec![false; seals.len()];
        for c in &mut out.cuts {
            let Place::OnPage { left, top, .. } = c.place else { continue };
            let [l, t, r, b] = [left, top, left + c.width, top + c.height].map(|v| v * scale);
            let own = Rect { left: l, top: t, right: r, bottom: b };
            let near = |list: &[Rect]| list.iter().any(|r| overlap(&own, r) > 0.5);
            let dots = kinds::opened(&c.bytes, c.width, scale);
            let looks = dots.as_ref().map(|p| kinds::of(p, (c.width, c.height)));
            // The frame of a page goes round the stamp and is no part of it.
            let much = |r: &Rect| {
                (own.right - own.left) * (own.bottom - own.top) > 8.0 * (r.right - r.left) * (r.bottom - r.top)
            };
            let frame = c.width > 0.7 * out.width && c.height > 0.7 * out.height;
            let framed = frame && !regions.iter().any(|(_, r)| overlap(&own, r) > 0.5 && !much(r));
            // The model may see one stamp twice, once together with the signature beside it: the box with a rim counts.
            let mut here = (0..seals.len()).filter(|&n| overlap(&own, &seals[n].0) > 0.3 && !much(&seals[n].0));
            let rimmed = here.clone().find(|&n| seals[n].1.is_some());
            let Some(n) = rimmed.or_else(|| here.next()) else {
                c.what.kind = match looks {
                    _ if framed => Shows::Decoration,
                    _ if seals.iter().filter_map(|s| s.1).any(|o| {
                        let o = kinds::Ring { x: o.x - l, y: o.y - t, ..o };
                        dots.as_ref().is_some_and(|p| kinds::on_rim(p, &o, scale))
                    }) =>
                    {
                        Shows::Decoration
                    }
                    Some(Shows::Tick(on)) => Shows::Tick(on),
                    _ if near(&hands) => Shows::Hand,
                    _ if regions.iter().any(|(_, r)| overlap(&own, r) > 0.5) => Shows::Picture,
                    // A row of print is as high as the others: a logo is higher.
                    _ if near(&whole) && b - t < 1.9 * usual_high => Shows::Unread,
                    _ if c.height < 14.0 && c.width < 30.0 => Shows::Unread,
                    // Ink as high as a row and level with one: a date or a number of a pen that no finder saw.
                    Some(Shows::Picture) if b - t < 2.4 * usual_high && in_row(&own) => Shows::Unread,
                    other => other.unwrap_or_default(),
                };
                continue;
            };
            let (area, ring) = &seals[n];
            let mut lost: Vec<Rect> = unread.extract_if(.., |r| overlap(r, &own) > 0.2).collect();
            let mut hand: Vec<Rect> = hands.extract_if(.., |r| overlap(r, &own) > 0.5).collect();
            c.what.kind = match ring {
                Some(ring) => {
                    let ring = kinds::Ring { x: ring.x - l, y: ring.y - t, ..*ring };
                    let more = dots.map(|p| kinds::beyond(&p, &[ring], scale)).unwrap_or_default();
                    let more = more.into_iter().map(|m| Rect {
                        left: m.left + l,
                        top: m.top + t,
                        right: m.right + l,
                        bottom: m.bottom + t,
                    });
                    let words = |m: &Rect| lost.iter().chain(&hand).any(|w| overlap(m, w) > 0.5);
                    let (rows, signs): (Vec<Rect>, Vec<Rect>) = more.filter(|m| !words(m)).partition(in_row);
                    // A crumb is what is left of the rim or of a signature that is a picture of its own. The end of a
                    // row, «173» of «строка 1173», is small too, but has the height of letters.
                    let large = |m: &&Rect| {
                        let (wide, high) = (m.right - m.left, m.bottom - m.top);
                        let print = (0.4..0.95).contains(&(high / usual_high.max(1.0))) && wide > 0.8 * usual_high;
                        wide.max(high) > 14.0 * scale || print && wide > 1.2 * high
                    };
                    c.what.beside = signs.iter().filter(large).map(spot).collect();
                    let (pen, print): (Vec<Rect>, Vec<Rect>) = rows.into_iter().partition(has_colour);
                    hand.extend(pen);
                    lost.extend(print);
                    Shows::Stamp
                }
                // Without a rim only the colour is sure enough.
                None if has_colour(area) => Shows::Stamp,
                None => Shows::Picture,
            };
            let wide = 1.5 * usual_high;
            let parts = |list| joined(list, wide).into_iter().flat_map(|a| parted(a, &out.rows, &out.rules, scale));
            c.what.lost = parts(lost).map(|r| spot(&r)).collect();
            c.what.hand = parts(hand).map(|r| spot(&r)).collect();
            if c.what.kind == Shows::Stamp {
                // A stamp may fall into pieces: it is counted once.
                if std::mem::replace(&mut counted[n], true) {
                    c.what.kind = Shows::Decoration;
                }
                c.what.stamp = Some(spot(&ring.map_or(*area, |r| r.rect())));
            }
        }
        // A high letter hides the end of handwriting from its row: it goes on in a picture close behind it.
        let written: Vec<[f32; 4]> = out
            .cuts
            .iter()
            .filter(|c| matches!(c.what.kind, Shows::Hand | Shows::Unread) && c.width > 2.0 * c.height)
            .filter_map(|c| match c.place {
                Place::OnPage { left, top, .. } => Some([left, top, left + c.width, top + c.height]),
                Place::Inline { .. } => None,
            })
            .collect();
        for c in out.cuts.iter_mut().filter(|c| c.what.kind == Shows::Picture && c.width > 2.0 * c.height) {
            let Place::OnPage { left, top, .. } = c.place else { continue };
            let on = |w: &[f32; 4]| {
                let common = w[3].min(top + c.height) - w[1].max(top);
                let high = w[3] - w[1];
                common > 0.7 * high && c.height < 1.6 * high && (left - w[2]).abs() < high
            };
            let area = [left, top, left + c.width, top + c.height].map(|v| v * scale);
            let area = Rect { left: area[0], top: area[1], right: area[2], bottom: area[3] };
            if has_colour(&area) && written.iter().any(on) {
                c.what.kind = Shows::Unread;
            }
        }
        // Nothing is left of these but the place.
        if let Some(c) = out.cuts.iter_mut().find(|c| c.what.stamp.is_some()) {
            let under = |r: &&Rect| seals.iter().any(|(s, _)| overlap(r, s) > 0.1);
            let more = unread.iter().filter(under).flat_map(|a| parted(*a, &out.rows, &out.rules, scale));
            c.what.lost.extend(more.map(|r| spot(&r)));
        }
        // Handwriting and lost words once more, each alone and as large as the reader takes it. Under a stamp nobody
        // knows whose letters they are.
        let mut places: Vec<Rect> = Vec::new();
        for c in &out.cuts {
            let own = c.what.lost.iter().chain(&c.what.hand).map(|a| {
                let [left, top, right, bottom] = a.map(f32::from);
                Rect { left, top, right, bottom }
            });
            places.extend(own);
            if let (Shows::Hand | Shows::Unread, Place::OnPage { left, top, .. }) = (c.what.kind, &c.place) {
                places.push(Rect { left: *left, top: *top, right: left + c.width, bottom: top + c.height });
            }
        }
        for i in 0..places.len() {
            let at = places[i];
            let [left, top, right, bottom] = [at.left, at.top, at.right, at.bottom].map(|v| v * scale);
            let area = Rect { left, top, right, bottom };
            let (x, y) = (left.midpoint(right), top.midpoint(bottom));
            let stamped = seals.iter().any(|(r, ring)| ring.map_or(overlap(&area, r) > 0.0, |o| o.has(x, y)));
            let pen = !stamped && (has_colour(&area) || slanted(&bare, &area, 150.0));
            // What the rows say already is no news, and a part of the next word would be read as a word of its own.
            let (mut left, mut right) = (left, right);
            let mut known = false;
            // Up to the words beside it.
            let mut room = (0.0f32, bare.width as f32);
            for r in &out.rows {
                if r.base <= at.top + 2.0 || r.base - 0.7 * r.size >= at.bottom - 2.0 {
                    continue;
                }
                for w in &r.words {
                    let common = w.right.min(at.right) - w.left.max(at.left);
                    if w.left.midpoint(w.right) > at.left.midpoint(at.right) {
                        room.1 = room.1.min(w.left * scale - 1.0);
                    } else {
                        room.0 = room.0.max(w.right * scale + 1.0);
                    }
                    known |= common > 0.4 * (at.right - at.left);
                    if common > 0.0 && w.right > at.right {
                        right = right.min(w.left * scale - 1.0);
                    } else if common > 0.0 && w.left < at.left {
                        left = left.max(w.right * scale + 1.0);
                    }
                }
            }
            // Handwriting in two pieces: the last letter of the first is not the beginning of the second.
            for (n, o) in places.iter().enumerate() {
                let common = o.bottom.min(at.bottom) - o.top.max(at.top);
                let level = n != i && common > 0.6 * (o.bottom - o.top).min(at.bottom - at.top);
                if level && o.left < at.left && o.right < at.left + 8.0 && o.right > at.left - 8.0 {
                    left = left.max(o.right * scale);
                    room.0 = room.0.max(o.right * scale);
                }
            }
            let area = Rect { left, right, ..area };
            let text = if stamped || known { None } else { self.alone(&bare, &light, &area, room) };
            let (text, ink) = text.unzip();
            let ink = ink.map(|a| a.map(|v| v / scale));
            out.fields.push(scan_page::Alone { at, text, pen, ink });
        }
        // «№» was read with its number, so its own picture is not needed. It shows where the number begins: rules make the
        // ink of such a place as long as they are.
        let begins = |f: &scan_page::Alone| f.text.as_ref().is_some_and(|t| t.starts_with("№ "));
        for f in out.fields.iter_mut().filter(|f| begins(f)) {
            for c in out.cuts.iter_mut().filter(|c| c.what.kind == Shows::Unread && c.width < 30.0) {
                let Place::OnPage { left, top, .. } = c.place else { continue };
                let own = Rect { left, top, right: left + c.width, bottom: top + c.height };
                let near = Rect { left: f.at.left - 30.0, ..f.at };
                if overlap(&own, &near) > 0.6 {
                    c.what.kind = Shows::Decoration;
                    let [_, top, right, bottom] = f.ink.unwrap_or([f.at.left, f.at.top, f.at.right, f.at.bottom]);
                    f.ink = Some([left, top, right.max(left + 30.0), bottom]);
                    break;
                }
            }
        }
        let mean = if count == 0 { 0.0 } else { sure / count as f32 };
        Some((out, glyphs, mean))
    }

    /// One place alone, cut close to its ink. Two cuts have to give the same words.
    fn alone(&mut self, sheet: &Picture, light: &Light, area: &Rect, room: (f32, f32)) -> Option<(String, [f32; 4])> {
        let (x0, x1) = (area.left.max(0.0) as usize, (area.right as usize).min(sheet.width));
        let (y0, y1) = (area.top.max(0.0) as usize, (area.bottom as usize).min(sheet.height));
        let dark = |x: usize, y: usize| light.dark(sheet, x, y);
        let rows: Vec<usize> = (y0..y1).filter(|y| (x0..x1).filter(|x| dark(*x, *y)).count() > 1).collect();
        let columns: Vec<usize> = (x0..x1).filter(|x| (y0..y1).filter(|y| dark(*x, *y)).count() > 1).collect();
        let (top, bottom) = (*rows.first()? as f32, *rows.last()? as f32 + 1.0);
        let (left, right) = (*columns.first()? as f32, *columns.last()? as f32 + 1.0);
        let high = bottom - top;
        if high < 8.0 || right - left < 0.3 * high || right - left > 40.0 * high {
            return None;
        }
        let mut read = Vec::new();
        for (across, along) in [(0.12, 0.3), (0.28, 0.45)] {
            let own = Rect {
                left: (left - along * high).max(room.0),
                right: (right + along * high).min(room.1),
                top: (top - across * high).max(0.0),
                bottom: (bottom + across * high).min(sheet.height as f32),
            };
            let mut line = self.row(sheet, &own, true)?;
            tidy(&mut line.letters);
            let text: String = line.letters.iter().map(|l| l.ch).collect();
            let good = line.split.is_empty() && !line.odd && line.trust > 0.75 && !nonsense(&line.letters);
            read.push((
                text.trim().to_string(),
                line.trust,
                good && printed(&line.letters, line.trust.max(0.88), false),
            ));
        }
        let [(a, sure, first), (b, other, second)] = &read[..] else { return None };
        // Where the second reader differs, two equal readings that are sure are still worth a doubtful word.
        if a == b && *sure > 0.93 && *other > 0.93 && a.contains(|c: char| c.is_ascii_digit()) {
            return Some((a.clone(), [left, top, right, bottom]));
        }
        let at = [left, top, right, bottom];
        // The wider cut has the sign before the number.
        let signed = *sure > 0.93 && *first && b.strip_prefix('№').is_some_and(|n| n.trim() == a);
        if signed || a == b && a == "№" && *sure > 0.93 && *other > 0.93 {
            return Some((b.clone(), at));
        }
        let own = if *first && (*second && a == b || *sure > 0.95 && a.chars().count() > 1) {
            a
        } else if *second && *other > 0.95 && b.chars().count() > 1 {
            b
        } else {
            return None;
        };
        own.contains(char::is_alphanumeric).then(|| (own.clone(), at))
    }

    /// Boxes of rows, one row in each: not across the border of a cell, not two rows at once, nothing twice.
    fn areas(&mut self, picture: &Picture, grids: &[Grid], seals: &[Rect], scale: f32) -> Option<Vec<Rect>> {
        let mut found: Vec<Rect> = self.find(picture)?.into_iter().map(|f| f.0).collect();
        let mut heights: Vec<f32> = found.iter().map(|f| f.bottom - f.top).collect();
        heights.sort_by(f32::total_cmp);
        let usual = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
        // A stamp may tie many rows into one box, and all of them would be lost. Seen alone, larger, they come apart.
        let knot = |f: &Rect| f.bottom - f.top > 6.0 * usual && f.right - f.left > 10.0 * usual;
        for f in found.extract_if(.., |f| knot(f)).collect::<Vec<_>>() {
            let part = picture.cut(&f);
            let rows = self.find(&part)?.into_iter().map(|(r, _)| Rect {
                left: r.left + f.left.max(0.0).floor(),
                right: r.right + f.left.max(0.0).floor(),
                top: r.top + f.top.max(0.0).floor(),
                bottom: r.bottom + f.top.max(0.0).floor(),
            });
            let rows: Vec<Rect> = rows.filter(|r| r.bottom - r.top < 2.0 * usual).collect();
            if rows.len() > 1 { found.extend(rows) } else { found.push(f) }
        }
        let mut out: Vec<Rect> = Vec::new();
        for f in beside(picture, folded(picture, found), scale) {
            for part in split_rows(picture, f, usual) {
                out.extend(split_cells(part, grids, scale));
            }
        }
        // Between two columns the finder leaves empty slivers, as narrow as a «1».
        let slim = |r: &Rect| r.right - r.left < 0.4 * (r.bottom - r.top);
        if out.iter().any(slim) {
            let light = Light::of(picture);
            out.retain(|r| !slim(r) || inked(&light, picture, r));
        }
        let mut out = whole_rows(&out, grids, seals, scale);
        // Boxes are drawn with a margin: neighbours share the space between them.
        for i in 0..out.len() {
            for j in 0..out.len() {
                let (a, b) = (out[i], out[j]);
                let across = a.right.min(b.right) - a.left.max(b.left);
                let shared = a.bottom - b.top;
                let low = (a.bottom - a.top).min(b.bottom - b.top);
                if i != j && across > 4.0 && a.top < b.top && a.bottom < b.bottom && shared > 0.0 && shared < 0.45 * low
                {
                    out[i].bottom = a.bottom - shared / 2.0;
                    out[j].top = b.top + shared / 2.0;
                }
            }
        }
        let size = |r: &Rect| (r.right - r.left) * (r.bottom - r.top);
        out.sort_by(|a, b| size(b).total_cmp(&size(a)));
        let mut kept: Vec<Rect> = Vec::new();
        for r in out {
            if !kept.iter().any(|k| overlap(&r, k) > 0.6) {
                kept.push(r);
            }
        }
        Some(kept)
    }

    /// The sheet may have been placed sideways or upside down.
    /// Returns it upright, with the boxes of its lines.
    /// The last answer: has it moved so far that a place on it is not the place on the picture as it was given?
    #[allow(clippy::type_complexity)]
    fn upright(&mut self, picture: &Picture) -> Option<(Picture, Vec<(Rect, f32)>, bool)> {
        let mut best = self.levelled(picture)?;
        if best.0 > 0.975 || self.as_given {
            return Some((best.1, best.2, best.3 > FAR));
        }
        let mut from = 0;
        let mut turned = picture.clone();
        for turn in 1..=3 {
            turned = turned.quarter();
            let next = self.levelled(&turned)?;
            // A sheet without legible text is left as is. Rows upside down are read with some confidence too.
            if next.0 > best.0 + if turn - from == 2 { 0.03 } else { 0.1 } {
                (best, from) = (next, turn);
            }
        }
        Some((best.1, best.2, from != 0 || best.3 > FAR))
    }

    /// How legible the sheet is after levelling: slanted lines are illegible in any position. And its slant before.
    fn levelled(&mut self, picture: &Picture) -> Option<(f32, Picture, Vec<Found>, f32)> {
        let slope = tilt(picture);
        let straight = if slope.abs() > 0.0005 { picture.level(slope) } else { picture.clone() };
        let (score, found) = self.legible(&straight)?;
        if let Some(left) = left_slope(score, &found) {
            let again = straight.level(left);
            let (other, boxes) = self.legible(&again)?;
            if other > score {
                return Some((other, again, boxes, (slope + left).abs()));
            }
        }
        Some((score, straight, found, slope.abs()))
    }

    /// How confidently the clearest pieces of lines are read.
    fn legible(&mut self, picture: &Picture) -> Option<(f32, Vec<(Rect, f32)>)> {
        let all = self.find(picture)?;
        if on_its_side(all.iter().map(|b| &b.0)) {
            return Some((0.0, all));
        }
        // Long rows of a photo are bent, and nothing can be read in their boxes; a short piece is nearly straight.
        let mut found: Vec<Rect> = all
            .iter()
            .map(|(f, slope)| {
                let (all, wide) = (f.bottom - f.top, f.right - f.left);
                // The box of a slanted row is much higher than the row.
                let high = (all - slope.abs() * wide).max(0.3 * all);
                // A whole row tells more: upside down a short piece looks like letters too.
                let long = (0.35 / slope.abs().max(0.001)).clamp(8.0, 60.0);
                if wide < 1.1 * long * high {
                    return *f;
                }
                let (x, y) = (f.left.midpoint(f.right), f.top.midpoint(f.bottom));
                let half = (0.5 + 0.5 * long * slope.abs()) * high;
                let side = 0.5 * long * high;
                Rect { left: x - side, right: x + side, top: y - half, bottom: y + half }
            })
            .filter(|f| f.right - f.left > 3.0 * (f.bottom - f.top))
            .collect();
        let mut heights: Vec<f32> = found.iter().map(|f| f.bottom - f.top).collect();
        heights.sort_by(f32::total_cmp);
        let usual = heights.get(heights.len() / 2).copied().unwrap_or(1.0);
        let unlike = |f: &Rect| ((f.bottom - f.top) / usual).ln().abs();
        found.sort_by(|a, b| unlike(a).total_cmp(&unlike(b)));
        // Among rows of the usual height the long ones tell which way is up: cells of a table are read both ways.
        let alike = found.iter().filter(|f| unlike(f) < 0.35).count();
        found.truncate(alike.max(12));
        let long = |f: &Rect| (f.right - f.left) / (f.bottom - f.top);
        found.sort_by(|a, b| long(b).total_cmp(&long(a)));
        found.truncate(12);
        let mut sure = Vec::new();
        for f in &found {
            let (letters, trust) = self.letters.spell(picture, f)?;
            // Rows upside down are read too, even surely, but only a few letters of them.
            let usual = 1.6 * (f.right - f.left) / (f.bottom - f.top);
            let whole = (letters.len() as f32 / usual).min(1.0);
            let score = if printed(&letters, trust, false) { trust * whole } else { 0.7 * trust * whole };
            sure.push((score, usual));
        }
        Some((weighed(sure), all))
    }

    /// Boxes of the lines and the slant of each.
    fn find(&mut self, picture: &Picture) -> Option<Vec<(Rect, f32)>> {
        let long = picture.width.max(picture.height) as f32;
        let k = (1600.0 / long).min(1.0);
        let side = |v: usize| ((v as f32 * k / 32.0).round().max(1.0) * 32.0) as usize;
        let (w, h) = (side(picture.width), side(picture.height));
        let whole = Rect { left: 0.0, top: 0.0, right: picture.width as f32, bottom: picture.height as f32 };
        let points = picture.part(&whole, w, h);
        let mut input = Vec::with_capacity(w * h * 3);
        for (c, (mean, spread)) in [(0.485, 0.229), (0.456, 0.224), (0.406, 0.225)].into_iter().enumerate() {
            input.extend(points.iter().map(|p| (p[c] / 255.0 - mean) / spread));
        }
        let tensor = Tensor::from_array(([1, 3, h, w], input)).ok()?;
        speed::step();
        let out = self.lines.run(ort::inputs![tensor]).ok()?;
        let (_, map) = out[0].try_extract_tensor::<f32>().ok()?;
        if map.len() != w * h {
            return None;
        }
        let (kx, ky) = (picture.width as f32 / w as f32, picture.height as f32 / h as f32);
        Some(blobs(map, w, h).into_iter().map(|b| (b.scaled(kx, ky, &whole), b.slope * ky / kx)).collect())
    }

    /// «ЗАРЕЧЬЕ / ZARECHYE»: seen as one line, one half is read with the letters of the other. So each half is read alone
    /// by the reader of its own alphabet.
    fn two_alphabets(&mut self, picture: &Picture, area: &Rect, letters: &[Letter]) -> Option<(Vec<Letter>, f32)> {
        let bar = |l: &Letter| "/|".contains(l.ch);
        let cut = letters.iter().position(bar)?;
        let words = |w: &[Letter]| w.iter().filter(|l| l.ch.is_alphanumeric()).count();
        if letters.iter().filter(|l| bar(l)).count() != 1 || words(&letters[..cut]) < 3 || words(&letters[cut..]) < 3 {
            return None;
        }
        let end = |l: Option<&Letter>| l.map(|l| l.at);
        let ink = |l: &&Letter| !l.ch.is_whitespace();
        let (before, after) = (end(letters[..cut].iter().rfind(ink))?, end(letters[cut + 1..].iter().find(ink))?);
        let bar = letters[cut].at;
        let width = area.right - area.left;
        // Without a gap around the stroke it is «км/ч» or a number.
        let step = (letters.last()?.at - letters[0].at) / letters.len() as f32;
        if bar - before < 1.2 * step || after - bar < 1.2 * step {
            return None;
        }
        let part = |from: f32, to: f32| Rect { left: area.left + from * width, right: area.left + to * width, ..*area };
        let parts = [(0.0, before.midpoint(bar)), (bar.midpoint(after), 1.0)];
        let mean = |w: &[Letter]| w.iter().map(|l| l.sure).sum::<f32>() / w.len().max(1) as f32;
        let mut halves = Vec::new();
        for (from, to) in parts {
            let own = part(from, to);
            let odds = self.letters.odds(picture, &own, 1.0)?;
            let (free, _) = self.letters.decode(&odds, |_| true)?;
            let (home, _) = self.letters.decode(&odds, |c| !c.is_alphabetic() || cyrillic(c))?;
            let (latin, latin_sure) = self.latin.spell(picture, &own)?;
            // Letters that only one alphabet has.
            let only = |w: &[Letter], c: bool| {
                let of = |l: &&Letter| l.ch.is_alphabetic() && cyrillic(l.ch) == c && twin(l.ch, c).is_none();
                w.iter().filter(of).count()
            };
            let known = latin.iter().map(|l| l.ch).collect::<String>().trim().to_lowercase();
            let foreign = ["photo", "type", "copy"].contains(&known.as_str())
                || only(&free, false) > 0 && only(&free, false) >= only(&free, true) && latin_sure > 0.85;
            let read = if foreign { latin } else { home };
            let place = |l: Letter| Letter { at: from + l.at * (to - from), ..l };
            halves.push((foreign, read.into_iter().map(place).collect::<Vec<_>>()));
        }
        let (second, first) = (halves.pop()?, halves.pop()?);
        // One of each, or the line is read as any other.
        if first.0 == second.0 || mean(&first.1) < 0.8 || mean(&second.1) < 0.8 {
            return None;
        }
        let space = |at: f32| Letter { ch: ' ', sure: 1.0, at };
        let mut out = first.1;
        while out.last().is_some_and(|l| l.ch.is_whitespace()) {
            out.pop();
        }
        out.extend([space(before.midpoint(bar)), Letter { ch: '/', sure: 1.0, at: bar }, space(bar.midpoint(after))]);
        out.extend(second.1.into_iter().skip_while(|l| l.ch.is_whitespace()));
        let trust = mean(&out);
        Some((out, trust))
    }

    /// A whole line: the second model reads Latin and long numbers.
    fn row(&mut self, picture: &Picture, area: &Rect, pen: bool) -> Option<Line> {
        let mut odds = self.letters.odds(picture, area, 1.0)?;
        let (mut letters, mut trust) = self.letters.decode(&odds, |_| true)?;
        let slip = |letters: &[Letter]| letters.iter().any(|l| l.ch.is_alphanumeric() && l.sure < 0.55);
        // A wrong digit looks as good as a right one, so a second reader sees all numbers and all handwriting. Where
        // two readers differ the third decides, and without a majority the word is in doubt.
        let digits = |letters: &[Letter]| letters.iter().any(|l| l.ch.is_ascii_digit());
        let mut old = None;
        let capitals = |letters: &[Letter]| {
            letters.iter().any(|l| l.ch.is_uppercase()) && !letters.iter().any(|l| l.ch.is_lowercase())
        };
        if digits(&letters)
            && let Some(witness) = &mut self.witness
        {
            old = Some(witness.spell(picture, area)?.0);
        }
        let mut odd = false;
        let mut split = old.as_ref().map(|o| differences(&letters, o, false)).unwrap_or_default();
        if (trust < SURE || pen || slip(&letters) || !split.is_empty())
            && let Some(careful) = &mut self.careful
        {
            let second = careful.odds(picture, area, 1.0)?;
            let (other, sure) = careful.decode(&second, |_| true)?;
            let against = |a: &[Letter]| old.as_ref().map(|o| differences(a, o, false));
            let known = |a: &[Letter]| against(a).is_some_and(|d| d.is_empty());
            let better = !other.is_empty() && !known(&letters) && (known(&other) || sure > trust - 0.02);
            let (mine, theirs) = if better { (other, letters) } else { (letters, other) };
            if better {
                (odds, trust) = (second, sure);
            }
            split = differences(&mine, &theirs, pen);
            odd = other_count(&mine, &theirs);
            if !pen && let Some(others) = against(&mine) {
                split.retain(|s| others.iter().any(|o| o.0 < s.1 && o.1 > s.0));
            }
            letters = mine;
        }
        // Narrow letters stick to their neighbours in bold capitals: «РШЕННЯ». Stretched, they come apart.
        if !pen && capitals(&letters) && letters.len() < 40 {
            let wide = self.letters.odds(picture, area, 1.3)?;
            let (other, sure) = self.letters.decode(&wide, |_| true)?;
            if sure > 0.85 && only_narrow(&letters, &other) {
                (letters, odds, trust) = (other, wide, sure.max(trust));
                odd = true;
                split.clear();
            }
        }
        let (own, _) = self.letters.decode(&odds, |c| !c.is_alphabetic() || cyrillic(c))?;
        if !pen && let Some((letters, trust)) = self.two_alphabets(picture, area, &letters) {
            return Some(Line { letters, trust, cyrillic: own, foreign: true, split: Vec::new(), odd: false });
        }
        let count = |f: fn(char) -> bool| letters.iter().filter(|l| f(l.ch)).count();
        let (latin, all) = (count(|c| c.is_ascii_alphabetic()), count(char::is_alphabetic));
        if latin * 3 > all * 2 {
            let (other, sure) = self.latin.spell(picture, area)?;
            let whole = other.len() * 10 >= letters.len() * 8;
            let (letters, trust) = if whole && sure > trust - 0.05 { (other, sure) } else { (letters, trust) };
            return Some(Line { letters, trust, cyrillic: own, foreign: false, split, odd });
        }
        let mut foreign = false;
        let width = area.right - area.left;
        let mut to = letters.len();
        while to > 0 {
            let from = letters[..to].iter().rposition(|l| !l.ch.is_alphanumeric()).map_or(0, |i| i + 1);
            let word = &letters[from..to];
            let digits = word.iter().filter(|l| l.ch.is_ascii_digit()).count();
            // A passport has two letters, and they are Cyrillic. Three or more occur in accounts and personal numbers.
            if digits >= 6 && word.len() >= digits + 3 {
                let edge = |i: usize| letters.get(i).map(|l| l.at);
                let start = from.checked_sub(1).and_then(edge).map_or(0.0, |p| p.midpoint(word[0].at));
                let end = edge(to).map_or(1.0, |n| n.midpoint(word[word.len() - 1].at));
                let part = Rect { left: area.left + start * width, right: area.left + end * width, ..*area };
                // Zeros in a row stick together, so we also read them stretched. An account number checks itself.
                let mut best: Option<Vec<Letter>> = None;
                for stretch in [1.25, 1.0, 1.5] {
                    let (other, sure) = self.latin.stretched(picture, &part, stretch)?;
                    let account = is_account(&other.iter().map(|l| l.ch).collect::<Vec<_>>());
                    if account || best.is_none() && sure > 0.8 && other.len().abs_diff(word.len()) <= 3 {
                        best = Some(other);
                    }
                    if account {
                        break;
                    }
                }
                if let Some(other) = best {
                    let other = other.into_iter().map(|l| Letter { at: start + l.at * (end - start), ..l });
                    letters.splice(from..to, other.collect::<Vec<_>>());
                }
            } else if word.len() >= 3 && word.iter().all(|l| l.ch.is_alphabetic()) {
                // «АГЛАЯ / AHLAYA»: the first model may spell a Latin word with similar Cyrillic letters.
                let mean = |w: &[Letter]| w.iter().map(|l| l.sure).sum::<f32>() / w.len().max(1) as f32;
                let known = mean(word);
                if known < 0.9 || word.iter().any(|l| !cyrillic(l.ch)) {
                    let edge = |i: usize| letters.get(i).map(|l| l.at);
                    let start = from.checked_sub(1).and_then(edge).map_or(0.0, |p| p.midpoint(word[0].at));
                    let end = edge(to).map_or(1.0, |n| n.midpoint(word[word.len() - 1].at));
                    let part = Rect { left: area.left + start * width, right: area.left + end * width, ..*area };
                    let (mut other, _) = self.latin.spell(picture, &part)?;
                    while other.last().is_some_and(|l| !l.ch.is_alphanumeric()) {
                        other.pop();
                    }
                    let skip = other.iter().take_while(|l| !l.ch.is_alphanumeric()).count();
                    other.drain(..skip);
                    let latin =
                        other.iter().all(|l| l.ch.is_ascii_alphabetic()) && surely_latin(&letters[from..to], &other);
                    if latin && other.len().abs_diff(word.len()) <= 1 && mean(&other) > known.max(0.985) {
                        foreign = true;
                        let other = other.into_iter().map(|l| Letter { at: start + l.at * (end - start), ..l });
                        letters.splice(from..to, other.collect::<Vec<_>>());
                    }
                }
            }
            to = from.saturating_sub(1);
        }
        Some(Line { letters, trust, cyrillic: own, foreign, split, odd })
    }
}

impl Reader {
    fn spell(&mut self, picture: &Picture, area: &Rect) -> Option<(Vec<Letter>, f32)> {
        self.stretched(picture, area, 1.0)
    }

    fn stretched(&mut self, picture: &Picture, area: &Rect, stretch: f32) -> Option<(Vec<Letter>, f32)> {
        let odds = self.odds(picture, area, stretch)?;
        self.decode(&odds, |_| true)
    }

    /// Probabilities of all characters along the line.
    fn odds(&mut self, picture: &Picture, area: &Rect, stretch: f32) -> Option<Vec<f32>> {
        let ratio = (area.right - area.left) / (area.bottom - area.top).max(1.0);
        let w = (48.0 * ratio * stretch).round().clamp(16.0, 4000.0) as usize;
        let points = picture.part(area, w, 48);
        let wide = if self.tail { (w * 2).max(640) } else { w };
        let mut input = vec![0f32; wide * 48 * 3];
        for (i, p) in points.iter().enumerate() {
            (0..3).for_each(|c| input[(c * 48 + i / w) * wide + i % w] = p[c] / 127.5 - 1.0);
        }
        let tensor = Tensor::from_array(([1, 3, 48, wide], input)).ok()?;
        speed::step();
        let out = self.model.run(ort::inputs![tensor]).ok()?;
        let (shape, odds) = out[0].try_extract_tensor::<f32>().ok()?;
        let signs = self.signs.len();
        // Only the part of the answer that is about the line itself.
        let steps = (odds.len() / signs * w).div_ceil(wide);
        (usize::try_from(*shape.last()?).ok()? == signs).then(|| odds[..steps * signs].to_vec())
    }

    fn decode(&self, odds: &[f32], allowed: impl Fn(char) -> bool) -> Option<(Vec<Letter>, f32)> {
        let signs = self.signs.len();
        let open: Vec<bool> = self.signs.iter().map(|&c| allowed(c)).collect();
        let steps = odds.len() / signs;
        let (mut letters, mut sure, mut last) = (Vec::new(), 0.0, 0);
        for (i, row) in odds.chunks_exact(signs).enumerate() {
            let (best, p) = row.iter().enumerate().filter(|(n, _)| open[*n]).max_by(|a, b| a.1.total_cmp(b.1))?;
            if best != 0 && best != last {
                // Choosing between «А» and "A" is not a doubt about what is written.
                let sure_of = p + self.twins[best].map_or(0.0, |t| row[t]);
                sure += p;
                letters.push(Letter { ch: self.signs[best], sure: sure_of, at: (i as f32 + 0.5) / steps as f32 });
            }
            last = best;
        }
        let trust = if letters.is_empty() { 0.0 } else { sure / letters.len() as f32 };
        Some((letters, trust))
    }
}

/// Checksum of an account number (IBAN).
fn is_account(text: &[char]) -> bool {
    if !(15..=34).contains(&text.len()) || !text[..2].iter().all(char::is_ascii_uppercase) {
        return false;
    }
    let rest = text[4..].iter().chain(&text[..4]).try_fold(0u32, |rest, c| {
        let value = c.to_digit(36).filter(|_| !c.is_ascii_lowercase())?;
        Some((rest * if value > 9 { 100 } else { 10 } + value) % 97)
    });
    rest == Some(1)
}

struct Blob {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
    slope: f32,
}

impl Blob {
    /// The model marks the middle of the line, so the box is widened to whole letters.
    fn scaled(&self, kx: f32, ky: f32, whole: &Rect) -> Rect {
        let (w, h) = ((self.right - self.left + 1) as f32, (self.bottom - self.top + 1) as f32);
        let grow = w * h * 1.4 / (2.0 * (w + h));
        Rect {
            left: ((self.left as f32 - grow) * kx).max(0.0),
            right: ((self.right as f32 + 1.0 + grow) * kx).min(whole.right),
            top: ((self.top as f32 - grow) * ky).max(0.0),
            bottom: ((self.bottom as f32 + 1.0 + grow) * ky).min(whole.bottom),
        }
    }
}

/// Connected blobs on the line map.
fn blobs(map: &[f32], w: usize, h: usize) -> Vec<Blob> {
    let mut seen = vec![false; map.len()];
    let mut out = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] <= 0.2 {
            continue;
        }
        seen[start] = true;
        let (mut queue, mut next) = (vec![start], 0);
        while next < queue.len() {
            let i = queue[next];
            next += 1;
            let (x, y) = (i % w, i / w);
            for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                if nx < w && ny < h && !seen[ny * w + nx] && map[ny * w + nx] > 0.2 {
                    seen[ny * w + nx] = true;
                    queue.push(ny * w + nx);
                }
            }
        }
        let n = queue.len() as f32;
        if queue.iter().map(|&i| map[i]).sum::<f32>() / n < 0.45 {
            continue;
        }
        let xs = || queue.iter().map(|i| i % w);
        let ys = || queue.iter().map(|i| i / w);
        let (left, right) = (xs().min().unwrap_or(0), xs().max().unwrap_or(0));
        let (top, bottom) = (ys().min().unwrap_or(0), ys().max().unwrap_or(0));
        if right - left < 2 || bottom - top < 2 {
            continue;
        }
        let (mx, my) = (xs().sum::<usize>() as f32 / n, ys().sum::<usize>() as f32 / n);
        let (mut along, mut both) = (0.0, 0.0);
        for i in &queue {
            let (dx, dy) = ((i % w) as f32 - mx, (i / w) as f32 - my);
            along += dx * dx;
            both += dx * dy;
        }
        out.push(Blob { left, right, top, bottom, slope: both / along.max(1.0) });
    }
    out
}

/// How much of the smaller box lies in the other one.
fn overlap(a: &Rect, b: &Rect) -> f32 {
    let (w, h) = (a.right.min(b.right) - a.left.max(b.left), a.bottom.min(b.bottom) - a.top.max(b.top));
    let size = |r: &Rect| (r.right - r.left) * (r.bottom - r.top);
    w.max(0.0) * h.max(0.0) / size(a).min(size(b)).max(1.0)
}

/// Pieces of one row that lie close together.
fn joined(mut list: Vec<Rect>, wide: f32) -> Vec<Rect> {
    list.sort_by(|a, b| a.left.total_cmp(&b.left));
    let mut out: Vec<Rect> = Vec::new();
    for r in list {
        let level = |o: &&mut Rect| {
            let common = o.bottom.min(r.bottom) - o.top.max(r.top);
            common > 0.4 * (o.bottom - o.top).min(r.bottom - r.top) && r.left - o.right < wide
        };
        match out.iter_mut().find(level) {
            Some(o) => {
                (o.top, o.right, o.bottom) = (o.top.min(r.top), o.right.max(r.right), o.bottom.max(r.bottom));
            }
            None => out.push(r),
        }
    }
    out
}

/// Areas after `part`. A piece that another area holds already is not read a second time.
fn rows_apart(areas: Vec<(Rect, bool)>, part: impl Fn(Rect, bool) -> Vec<(Rect, bool)>) -> Vec<(Rect, bool)> {
    let held = |p: &Rect, i: usize| {
        areas.iter().enumerate().any(|(k, (o, _))| {
            let wide = o.right.min(p.right) - o.left.max(p.left);
            let high = o.bottom.min(p.bottom) - o.top.max(p.top);
            k != i && wide > 0.8 * (p.right - p.left) && high > 0.6 * (p.bottom - p.top)
        })
    };
    let mut out = Vec::with_capacity(areas.len());
    for (i, (a, own)) in areas.iter().enumerate() {
        let parts = part(*a, *own);
        let single = parts.len() == 1;
        out.extend(parts.into_iter().filter(|(p, _)| single || !held(p, i)));
    }
    out
}

/// Strokes of a pen or a stamp make the finder take two rows for one: they part where there is hardly any ink.
fn two_rows(light: &Light, sheet: &Picture, area: Rect, own: bool, scale: f32) -> Vec<(Rect, bool)> {
    let (y0, y1) = (area.top.max(0.0) as usize, (area.bottom as usize).min(sheet.height));
    let (x0, x1) = (area.left.max(0.0) as usize, (area.right as usize).min(sheet.width));
    let high = y1.saturating_sub(y0);
    if own || (high as f32) < 19.0 * scale || (high as f32) > 40.0 * scale || x1.saturating_sub(x0) < 2 * high {
        return vec![(area, own)];
    }
    let row = |y: usize| (x0..x1).filter(|&x| light.dark(sheet, x, y)).count();
    let ink: Vec<usize> = (y0..y1).map(row).collect();
    let most = |part: &[usize]| {
        let mut part = part.to_vec();
        part.sort_unstable();
        part.get(part.len() * 3 / 4).copied().unwrap_or(0)
    };
    let least = (high * 3 / 10..high * 7 / 10).min_by_key(|&y| ink[y]);
    match least {
        Some(y) if (y.min(high - y) as f32) < 7.0 * scale => vec![(area, own)],
        Some(y) if ink[y] * 6 < most(&ink[..y]).min(most(&ink[y..])) => {
            let edge = (y0 + y) as f32;
            vec![(Rect { bottom: edge, ..area }, own), (Rect { top: edge, ..area }, own)]
        }
        _ => vec![(area, own)],
    }
}

/// Ink that runs from a line to sign on into what stands behind it is a signature and a name.
fn parted(a: Rect, rows: &[scan_page::Row], rules: &[Rect], scale: f32) -> Vec<Rect> {
    for r in rows {
        let (base, size) = (r.base * scale, r.size * scale);
        let near = |l: &&Rect| l.bottom - l.top < 1.0 && (l.top - r.base).abs() < 0.6 * r.size;
        for l in rules.iter().filter(near) {
            let end = l.right * scale;
            let before = r.words.last().is_some_and(|w| w.right < l.left + r.size);
            let level = a.top < base - 0.3 * size && a.bottom > base - 0.6 * size;
            if !before
                || !level
                || a.right < end + 2.0 * size
                || a.left > end + 3.0 * size
                || a.left < l.left * scale - size
            {
                continue;
            }
            let name =
                Rect { left: a.left.max(end + 0.2 * size), top: base - 0.8 * size, bottom: base + 0.2 * size, ..a };
            let sign = Rect { right: end, top: a.top.max(base - 1.6 * size), ..a };
            let mut out = vec![name];
            if sign.right - sign.left > size {
                out.push(sign);
            }
            return out;
        }
    }
    vec![a]
}

/// A number that ends with a comma: a part of it may be missing.
fn broken_off(word: &str) -> bool {
    word.ends_with(',') && word.chars().all(|c| c.is_ascii_digit() || ",.".contains(c))
}

/// Is there a stroke as high as a letter in this place? `size` is that of the row, in pixels.
fn missed(light: &Light, picture: &Picture, area: &Rect, size: f32) -> bool {
    let xs = area.left.max(0.0) as usize..(area.right as usize).min(picture.width);
    let ys = area.top.max(0.0) as usize..(area.bottom as usize).min(picture.height);
    let rows: Vec<usize> = ys.map(|y| xs.clone().filter(|&x| light.dark(picture, x, y)).count()).collect();
    // A row of ink from end to end is a rule, a low one the corner of a stamp or dust.
    let wide = (0.7 * (area.right - area.left)).max(1.3 * size);
    let run = rows.split(|n| *n < 2 || *n as f32 > wide).map(<[usize]>::len).max().unwrap_or(0);
    run as f32 > 0.5 * size
}

/// Is this a small empty or ticked box? Readers take it for a letter.
fn frame(light: &Light, picture: &Picture, area: &Rect) -> bool {
    let (x0, x1) = (area.left.max(3.0) as usize - 3, (area.right as usize + 3).min(picture.width));
    let (y0, y1) = (area.top.max(0.0) as usize, (area.bottom as usize).min(picture.height));
    let rows: Vec<usize> = (y0..y1).map(|y| (x0..x1).filter(|&x| light.dark(picture, x, y)).count()).collect();
    let columns: Vec<usize> = (x0..x1).map(|x| (y0..y1).filter(|&y| light.dark(picture, x, y)).count()).collect();
    let ends = |v: &[usize]| Some((v.iter().position(|n| *n > 0)?, v.iter().rposition(|n| *n > 0)?));
    let (Some((top, bottom)), Some((left, right))) = (ends(&rows), ends(&columns)) else { return false };
    let (wide, high) = (right - left + 1, bottom - top + 1);
    let full = |v: &[usize], from: usize, to: usize, whole: usize| {
        let part = (to - from) / 4 + 1;
        let side = |r: std::ops::Range<usize>| v[r].iter().max().is_some_and(|n| *n * 10 >= whole * 9);
        side(from..from + part) && side(to + 1 - part..to + 1)
    };
    let square = wide >= 10 && wide * 4 > high * 3 && high * 4 > wide * 3;
    // The corners of «В» are round.
    let part = (wide / 8).max(2);
    let corner = |x: usize, y: usize| {
        let all = (y..y + part).flat_map(|y| (x..x + part).map(move |x| (x0 + x, y0 + y)));
        all.filter(|&(x, y)| x < picture.width && y < picture.height && light.dark(picture, x, y)).count() * 2
            > part * part
    };
    let (far, low) = (right + 1 - part.min(right), bottom + 1 - part.min(bottom));
    let sharp = square && corner(left, top) && corner(far, top) && corner(left, low) && corner(far, low);
    sharp && full(&rows, top, bottom, wide) && full(&columns, left, right, high)
}

fn share(marked: &[bool], width: usize, area: &Rect) -> f32 {
    let height = marked.len() / width.max(1);
    let (mut own, mut all) = (0.0, 1.0);
    for y in area.top as usize..(area.bottom as usize).min(height) {
        for x in area.left as usize..(area.right as usize).min(width) {
            own += f32::from(marked[y * width + x]);
            all += 1.0;
        }
    }
    own / all
}

/// Slips of the readers that the letters around give away: «РАСЧёТ», «1;150.00».
fn tidy(letters: &mut [Letter]) {
    for i in 0..letters.len() {
        let near = |n: Option<usize>| n.and_then(|n| letters.get(n)).map(|l| l.ch);
        let (before, after) = (near(i.checked_sub(1)), near(Some(i + 1)));
        let ch = letters[i].ch;
        let capital = |c: Option<char>| c.is_some_and(char::is_uppercase);
        if "ёїй".contains(ch) && capital(before) && !after.is_some_and(char::is_lowercase) && (capital(after) || i > 1)
        {
            letters[i].ch = ch.to_uppercase().next().unwrap_or(ch);
        }
        // «СПРАў», «ВОБЛАСЦі»: these two are small only when the reader takes them for others.
        if "ўі".contains(ch) {
            let word = |c: &&Letter| c.ch.is_alphabetic();
            let near: Vec<char> = letters[..i]
                .iter()
                .rev()
                .take_while(word)
                .chain(letters[i + 1..].iter().take_while(word))
                .map(|l| l.ch)
                .collect();
            if near.iter().filter(|c| c.is_uppercase()).count() > 2
                && near.iter().all(|c| c.is_uppercase() || "ўі".contains(*c))
            {
                letters[i].ch = ch.to_uppercase().next().unwrap_or(ch);
            }
        }
        // «Ю. д.», «г. Б. Савчин»: initials are capitals.
        let far = |n: usize| letters[i + 1..].iter().map(|l| l.ch).filter(|c| *c != ' ').nth(n);
        let past = |n: usize| letters[..i].iter().rev().map(|l| l.ch).filter(|c| *c != ' ').nth(n);
        let alone = !before.is_some_and(char::is_alphanumeric) && after == Some('.');
        let next = capital(far(1)) && far(2) == Some('.');
        let last =
            past(0) == Some('.') && capital(past(1)) && past(2).is_none_or(|c| c.is_lowercase()) && far(1).is_none();
        if ch.is_lowercase() && alone && (next || last) {
            letters[i].ch = ch.to_uppercase().next().unwrap_or(ch);
        }
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        if ch == ';' && digit(before) && digit(after) {
            letters[i].ch = ',';
        }
    }
}

/// A row of capitals that was read with small letters among them: «ПрИсТАНИ». No word is written so.
fn capitals(letters: &mut [Letter]) -> bool {
    let bumps = letters.windows(2).filter(|p| p[0].ch.is_lowercase() && p[1].ch.is_uppercase()).count();
    let own = |f: fn(char) -> bool| letters.iter().filter(|l| f(l.ch)).count();
    if bumps < 2 || own(char::is_uppercase) < own(char::is_lowercase) {
        return false;
    }
    letters.iter_mut().for_each(|l| l.ch = l.ch.to_uppercase().next().unwrap_or(l.ch));
    true
}

/// The box of the only thing that stands in an otherwise empty cell, when it is as large as a letter.
fn lonely(light: &Light, picture: &Picture, cell: &Rect, scale: f32) -> Option<(Rect, bool)> {
    let xs = cell.left.max(0.0) as usize..(cell.right.max(0.0) as usize).min(picture.width);
    let ys = cell.top.max(0.0) as usize..(cell.bottom.max(0.0) as usize).min(picture.height);
    let dark = |x: usize, y: usize| light.dark(picture, x, y);
    // Dust is not wide enough to count.
    let columns: Vec<usize> = xs.clone().filter(|&x| ys.clone().filter(|&y| dark(x, y)).count() > 3).collect();
    if columns.is_empty() {
        // A dash: low, wide and near the middle.
        let columns: Vec<usize> = xs.filter(|&x| ys.clone().filter(|&y| dark(x, y)).count() > 1).collect();
        let (left, right) = (*columns.first()? as f32, *columns.last()? as f32);
        let y = ys.clone().find(|&y| dark(columns[columns.len() / 2], y))? as f32;
        let (wide, half) = ((right - left) / scale, 6.0 * scale);
        let inside = y - half > cell.top - 4.0 && y + half < cell.bottom + 4.0;
        return ((2.0..12.0).contains(&wide) && columns.len() as f32 > 0.8 * (right - left) && inside)
            .then_some((Rect { left: left - half, right: right + half, top: y - half, bottom: y + half }, true));
    }
    let (left, right) = (*columns.first()?, *columns.last()?);
    let rows: Vec<usize> = ys.filter(|&y| (left..=right).filter(|&x| dark(x, y)).count() > 1).collect();
    let (top, bottom) = (*rows.first()? as f32, *rows.last()? as f32);
    let high = bottom - top;
    let pad = 0.35 * high;
    (4.0..18.0).contains(&(high / scale)).then(|| {
        let own = Rect {
            left: (left as f32 - pad).max(cell.left),
            right: (right as f32 + pad).min(cell.right),
            top: (top - pad).max(cell.top),
            bottom: (bottom + pad).min(cell.bottom),
        };
        (own, false)
    })
}

/// How dark the letters in the box are: 0 is paper, 1 is black.
fn depth(light: &Light, picture: &Picture, area: &Rect) -> f32 {
    let (ys, xs) = (
        area.top as usize..(area.bottom as usize).min(picture.height),
        area.left as usize..(area.right as usize).min(picture.width),
    );
    let mut all: Vec<f32> =
        ys.flat_map(|y| xs.clone().map(move |x| (x, y))).map(|(x, y)| 1.0 - light.share(picture, x, y)).collect();
    all.sort_by(f32::total_cmp);
    all.get(all.len() * 97 / 100).copied().unwrap_or(0.0)
}

/// The share of dark points in the box.
fn ink(light: &Light, picture: &Picture, area: &Rect) -> f32 {
    let (mut own, mut all) = (0.0, 1.0);
    for y in area.top as usize..(area.bottom as usize).min(picture.height) {
        for x in area.left as usize..(area.right as usize).min(picture.width) {
            own += f32::from(light.dark(picture, x, y));
            all += 1.0;
        }
    }
    own / all
}

/// Two columns of text may stand so close that the finder joins their rows: a free strip that runs down many rows
/// parts them.
fn beside(picture: &Picture, mut found: Vec<Rect>, scale: f32) -> Vec<Rect> {
    let (width, height) = (picture.width, picture.height);
    let (gap, step) = ((2.8 * scale) as usize, 2);
    let from = width / 4;
    let places = (width / 2).saturating_sub(gap) / step;
    // For every place: where the free strip that is open now began.
    let mut since = vec![0usize; places];
    let mut strips: Vec<(usize, usize, usize)> = Vec::new();
    let mut ink = vec![0u32; width + 1];
    for y in 0..=height {
        if y < height {
            for x in 0..width {
                ink[x + 1] = ink[x] + u32::from(picture.grey(x, y) < 150);
            }
        }
        for (i, since) in since.iter_mut().enumerate() {
            let x = from + i * step;
            if y == height || ink[x + gap] > ink[x] + 1 {
                if y.saturating_sub(*since) as f32 > 62.0 * scale {
                    strips.push((x + gap / 2, *since, y));
                }
                *since = y + 1;
            }
        }
    }
    strips.sort_by_key(|s| std::cmp::Reverse(s.2 - s.1));
    for _ in 0..4 {
        let crossing = |s: &&(usize, usize, usize)| {
            let x = s.0 as f32;
            let inside = |f: &&Rect| {
                let middle = f.top.midpoint(f.bottom);
                middle > s.1 as f32 && middle < s.2 as f32
            };
            let own: Vec<&Rect> = found.iter().filter(inside).collect();
            let over = own.iter().filter(|f| f.left < x - 6.0 && f.right > x + 6.0).count();
            let near = |v: f32| (v - x).abs() < 40.0 * scale;
            let left = own.iter().filter(|f| f.right < x + 6.0 && near(f.right)).count();
            let right = own.iter().filter(|f| f.left > x - 6.0 && near(f.left)).count();
            over > 0 && left + over > 4 && right + over > 4
        };
        let Some(&(x, top, bottom)) = strips.iter().find(crossing) else { break };
        // The middle of the free strip.
        let same = strips.iter().filter(|s| s.1 < bottom && s.2 > top && s.0.abs_diff(x) < 2 * gap).map(|s| s.0);
        let same: Vec<usize> = same.collect();
        let x = (same.iter().sum::<usize>() / same.len().max(1)) as f32;
        let mut out = Vec::new();
        for f in found {
            let middle = f.top.midpoint(f.bottom);
            if f.left < x - 6.0 && f.right > x + 6.0 && middle > top as f32 && middle < bottom as f32 {
                out.extend([Rect { right: x, ..f }, Rect { left: x, ..f }]);
            } else {
                out.push(f);
            }
        }
        found = out;
    }
    found
}

/// On a sheet with two pages the finder joins two lines over the fold: they are cut there.
fn folded(picture: &Picture, found: Vec<Rect>) -> Vec<Rect> {
    if picture.width < picture.height || found.len() < 14 {
        return found;
    }
    let width = picture.width as f32;
    let over = |x: f32| found.iter().filter(|f| f.left < x && f.right > x).count();
    let places = (0..50).map(|i| width * (0.4 + 0.004 * i as f32));
    let Some(least) = places.clone().map(over).min().filter(|n| *n > 0 && *n * 5 < found.len()) else { return found };
    let free: Vec<f32> = places.filter(|x| over(*x) == least).collect();
    let x = free[free.len() / 2];
    let mut out = Vec::new();
    for f in found {
        let high = f.bottom - f.top;
        let (from, to) = ((x - 2.5 * high).max(f.left) as usize, (x + 2.5 * high).min(f.right).max(0.0) as usize);
        if f.left > x || f.right < x || to <= from {
            out.push(f);
            continue;
        }
        let ys = f.top.max(0.0) as usize..(f.bottom as usize).min(picture.height);
        let (mut best, mut run) = ((0, 0), 0);
        for c in from..to.min(picture.width) {
            run = if ys.clone().any(|y| picture.grey(c, y) < 150) { 0 } else { run + 1 };
            best = best.max((run, c));
        }
        if (best.0 as f32) < 0.3 * high {
            out.push(f);
            continue;
        }
        let cut = (best.1 - best.0 / 2) as f32;
        out.extend([Rect { right: cut, ..f }, Rect { left: cut, ..f }]);
    }
    out
}

/// A box that is much higher than the others may hold two rows: they are cut where there is no ink.
fn split_rows(picture: &Picture, area: Rect, usual: f32) -> Vec<Rect> {
    let height = area.bottom - area.top;
    if height < usual * 1.55 || area.right - area.left < height * 1.2 {
        return vec![area];
    }
    let (x0, x1) = (area.left as usize, (area.right as usize).min(picture.width));
    let (y0, y1) = (area.top as usize, (area.bottom as usize).min(picture.height));
    let ink: Vec<usize> = (y0..y1).map(|y| (x0..x1).filter(|&x| picture.grey(x, y) < 140).count()).collect();
    let n = ink.len();
    let most = ink.iter().copied().max().unwrap_or(0);
    let Some(cut) = (n * 3 / 10..n * 7 / 10).min_by_key(|&i| ink[i] * 100 + i.abs_diff(n / 2)) else {
        return vec![area];
    };
    let full = |part: &[usize]| part.iter().copied().max().unwrap_or(0) * 4 > most;
    if ink[cut] * 12 > most || !full(&ink[..cut]) || !full(&ink[cut..]) {
        return vec![area];
    }
    let y = (y0 + cut) as f32;
    vec![Rect { bottom: y, ..area }, Rect { top: y, ..area }]
}

/// The slope that is left in a levelled sheet. The edges of a photographed sheet may have been taken for rows; the boxes
/// of rows know better. Rows that stand upright are for the next quarter turn: levelled here, the sheet would come
/// right inside a page that lies, and lose its top and its bottom.
fn left_slope(score: f32, found: &[Found]) -> Option<f32> {
    let long = found.iter().filter(|(f, _)| f.right - f.left > 5.0 * (f.bottom - f.top) || f.right - f.left > 400.0);
    let mut slopes: Vec<f32> = long.map(|f| f.1).collect();
    slopes.sort_by(f32::total_cmp);
    let left = slopes.get(slopes.len() / 2).copied()?;
    (score < 0.95 && slopes.len() > 3 && (0.02..0.4).contains(&left.abs())).then_some(left)
}

/// Is there a stroke in this place, not only the end of a letter beside it?
fn inked(light: &Light, picture: &Picture, r: &Rect) -> bool {
    let rows = r.top.max(0.0) as usize..(r.bottom.max(0.0) as usize).min(picture.height);
    let all = rows.len();
    let dark = rows.filter(|&y| {
        (r.left.max(0.0) as usize..(r.right.max(0.0) as usize).min(picture.width)).any(|x| light.dark(picture, x, y))
    });
    dark.count() * 3 > all
}

/// The finder may cut a row at a single digit: «1», «3» and «18 orders» are one number and are read together.
fn whole_rows(boxes: &[Rect], grids: &[Grid], seals: &[Rect], scale: f32) -> Vec<Rect> {
    let high = |r: &Rect| r.bottom - r.top;
    // A piece of a row under a stamp stays apart: together they would be read worse than the clear part alone.
    let under = |r: &Rect| seals.iter().any(|s| overlap(r, s) > 0.0);
    let near = |a: &Rect, b: &Rect| {
        let (a, b) = if a.left <= b.left { (a, b) } else { (b, a) };
        let h = high(a).min(high(b));
        let shared = a.bottom.min(b.bottom) - a.top.max(b.top);
        let gap = b.left - a.right;
        let y = a.top.max(b.top).midpoint(a.bottom.min(b.bottom)) / scale;
        let (from, to) = ((a.right - 0.5 * h) / scale, (b.left + 0.5 * h) / scale);
        let wall = |g: &Grid| g.xs.iter().any(|&x| x > from && x < to && g.wall(true, x, y - 1.0, y + 1.0));
        // A sliver between two columns is no letter, and would tie them together.
        let letter = |r: &Rect| (0.2 * high(r)..1.3 * high(r)).contains(&(r.right - r.left));
        (letter(a) || letter(b))
            && shared > 0.75 * high(a).max(high(b))
            && gap > -0.5 * h
            && gap < 0.45 * h
            && !grids.iter().any(wall)
            && !under(a)
            && !under(b)
    };
    let mut left: VecDeque<Rect> = boxes.iter().copied().collect();
    let mut out = Vec::new();
    while let Some(first) = left.pop_front() {
        let mut group = vec![first];
        let mut next = 0;
        while let Some(own) = group.get(next).copied() {
            next += 1;
            let (more, rest): (VecDeque<Rect>, VecDeque<Rect>) = left.into_iter().partition(|b| near(&own, b));
            left = rest;
            group.extend(more);
        }
        out.push(group[1..].iter().fold(first, |a, b| Rect {
            left: a.left.min(b.left),
            right: a.right.max(b.right),
            top: a.top.min(b.top),
            bottom: a.bottom.max(b.bottom),
        }));
    }
    out
}

/// Words of two cells are never one row.
fn split_cells(area: Rect, grids: &[Grid], scale: f32) -> Vec<Rect> {
    let (top, bottom) = (area.top / scale, area.bottom / scale);
    let middle = top.midpoint(bottom);
    let mut out = vec![area];
    for g in grids.iter().filter(|g| middle > g.top() && middle < g.bottom()) {
        for &x in g.xs.iter().filter(|x| g.wall(true, **x, middle - 1.0, middle + 1.0)) {
            let Some(last) = out.last().copied() else { continue };
            let at = x * scale;
            if at > last.left && at < last.right {
                let parts = [Rect { right: at - 1.0, ..last }, Rect { left: at + 1.0, ..last }];
                // A border at the very end of the box only touched it. A box as narrow as the border stays whole.
                let wide: Vec<Rect> = parts.into_iter().filter(|p| p.right - p.left > 5.0).collect();
                if !wide.is_empty() {
                    out.pop();
                    out.extend(wide);
                }
            }
        }
    }
    out
}

/// Words nobody writes. A reader makes them up from rows it cannot read: upside down, blurred, half hidden. Each may
/// look like a word and the mean of a row may be high, but in most of such words some letters are guesses.
fn nonsense(letters: &[Letter]) -> bool {
    let (mut all, mut bad) = (0, 0);
    for w in letters.split(|l| l.ch == ' ') {
        let own: Vec<&Letter> = w.iter().filter(|l| l.ch.is_alphanumeric()).collect();
        // Short words are too often a mark or an initial.
        if own.len() < 3 {
            continue;
        }
        let guessed = own.iter().filter(|l| l.sure < 0.6).count() * 4 >= own.len();
        let weak = own.iter().map(|l| l.sure).sum::<f32>() < 0.83 * own.len() as f32;
        // Letters that look alike are put right later; «ж» and "w" do not stand in one word.
        let only = |to_latin: bool| {
            own.iter().any(|l| l.ch.is_alphabetic() && cyrillic(l.ch) == to_latin && twin(l.ch, to_latin).is_none())
        };
        all += own.len();
        bad += if guessed || weak || only(true) && only(false) { own.len() } else { 0 };
    }
    all >= 6 && bad * 5 > all * 2
}

/// Whether these letters are print that was really read. Models always answer something, also about a signature.
fn printed(letters: &[Letter], trust: f32, pen: bool) -> bool {
    let words: Vec<&[Letter]> = letters.split(|l| l.ch == ' ').filter(|w| !w.is_empty()).collect();
    let shown: usize = words.iter().map(|w| w.len()).sum();
    let strange = |w: &&&[Letter]| {
        let own = |f: fn(char) -> bool| w.iter().filter(|l| f(l.ch)).count();
        let (alphabetic, digits) = (own(char::is_alphabetic), own(|c| c.is_ascii_digit()));
        let bump = w.windows(2).any(|p| p[0].ch.is_lowercase() && p[1].ch.is_uppercase());
        let vowels = own(|c| "аеёиоуыэюяіїєўaeiouy".contains(c.to_lowercase().next().unwrap_or(c)));
        let mute = alphabetic >= 5 && vowels == 0 && own(char::is_lowercase) > 2;
        let mixed = digits > 0 && digits < 4 && own(char::is_lowercase) > 0 && w[0].ch.is_ascii_digit();
        bump || mute || mixed || alphabetic + digits == 0 && w.len() > 1
    };
    let odd = words.iter().filter(strange).map(|w| w.len()).sum::<usize>() as f32 / shown.max(1) as f32;
    let bare = !letters.iter().any(|l| l.ch.is_alphanumeric());
    let mut need = 0.78 + 0.17 * odd;
    if shown <= 3 {
        need = need.max(0.88);
    }
    if shown <= 6 {
        need = need.max(0.84);
    }
    if pen {
        need = need.max(0.96);
    }
    trust >= need && !(bare && (shown < 2 || pen)) && (trust > 0.95 || !nonsense(letters))
}

/// Letters of a row as words, with what tells ordinary letters from bold ones.
fn words(picture: &Picture, area: &Rect, row: &Placed, color: Option<[u8; 3]>, scale: f32) -> scan_page::Row {
    let (y0, y1) = (area.top as usize, (area.bottom.ceil() as usize).min(picture.height));
    let (x0, x1) = (area.left as usize, (area.right.ceil() as usize).min(picture.width));
    let mut greys: Vec<u8> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| picture.grey(x, y))).collect();
    greys.sort_unstable();
    let at = |share: usize| f32::from(greys.get(greys.len() * share / 100).copied().unwrap_or(255));
    let (black, paper) = (at(1), at(75).max(1.0));
    let ink = |left: f32, right: f32| {
        let mut sum = 0.0;
        for y in y0..y1 {
            for x in ((left * scale) as usize).max(x0)..((right * scale).ceil() as usize).min(x1) {
                let v = 1.0 - f32::from(picture.grey(x, y)) / paper;
                // Noise of the paper is not ink.
                sum += if v > 0.15 { v } else { 0.0 };
            }
        }
        sum / (scale * scale)
    };
    let words = row
        .glyphs
        .chunk_by(|_, next| !next.gap)
        .map(|w| {
            let (left, right) = (w[0].left, w[w.len() - 1].right);
            Word { text: w.iter().map(|g| g.ch).collect(), left, right, ink: ink(left, right) }
        })
        .collect();
    let base = row.glyphs[0].base;
    scan_page::Row {
        written: vec![],
        words,
        base,
        size: row.size,
        italic: slanted(picture, area, black.midpoint(paper)),
        color,
        soiled: false,
        stamp: false,
        doubt: false,
    }
}

/// Upright letters gather into columns as they are, italic ones after leaning them back.
fn slanted(picture: &Picture, area: &Rect, ink: f32) -> bool {
    let (y0, y1) = (area.top as usize, (area.bottom as usize).min(picture.height));
    let (x0, x1) = (area.left as usize, (area.right as usize).min(picture.width));
    let high = y1.saturating_sub(y0);
    if high < 10 || x1.saturating_sub(x0) < high * 3 {
        return false;
    }
    let sharp = |lean: f32| {
        let mut columns = vec![0f32; x1 - x0 + high + 2];
        for y in y0..y1 {
            let move_by = lean * (y - y0) as f32;
            for x in x0..x1 {
                if f32::from(picture.grey(x, y)) < ink {
                    let at = (x - x0) as f32 + move_by;
                    let part = at.fract();
                    columns[at as usize] += 1.0 - part;
                    columns[at as usize + 1] += part;
                }
            }
        }
        columns.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>()
    };
    let upright = sharp(0.0).max(sharp(0.05));
    let leaning = [0.2, 0.25, 0.3].into_iter().map(sharp).fold(0.0, f32::max);
    leaning > upright * 1.12
}

struct Placed {
    glyphs: Vec<Glyph>,
    size: f32,
}

/// Places a line's letters on the sheet: where their bottom is, their size, where the spaces between words are.
fn place(picture: &Picture, area: &Rect, letters: Vec<Letter>, scale: f32) -> Placed {
    let (x0, x1) = (area.left as usize, (area.right.ceil() as usize).min(picture.width));
    let (y0, y1) = (area.top as usize, (area.bottom.ceil() as usize).min(picture.height));
    let (ink, faint) = {
        let mut greys: Vec<u8> =
            (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| picture.grey(x, y)).collect();
        greys.sort_unstable();
        // Letters take up a small part of the box: between the darkest and the usual background.
        let (black, paper) = (greys.get(greys.len() / 50), greys.get(greys.len() * 7 / 10));
        let paper = paper.copied().unwrap_or(255);
        let ink = black.copied().unwrap_or(0).midpoint(paper);
        // The thin crossbars of «П» and «Н» are pale in a scan: they are not empty space.
        (ink, ink.midpoint(paper))
    };
    let rows: Vec<f32> = (y0..(y1 + 2).min(picture.height))
        .map(|y| (x0..x1).filter(|&x| picture.grey(x, y) < ink).count() as f32)
        .collect();
    let empty: Vec<bool> = (x0..x1).map(|x| !(y0..y1).any(|y| picture.grey(x, y) < faint)).collect();
    let n = y1.saturating_sub(y0);
    // The next row may begin right under the box: it is no foot of this one.
    let row = |i: usize| rows.get(i).or(rows.last()).copied().unwrap_or(0.0);
    let low = (n / 2..n).max_by(|&a, &b| (row(a) - row(a + 2)).total_cmp(&(row(b) - row(b + 2)))).unwrap_or(n);
    let top = (0..low).find(|&i| row(i) >= 2.0).unwrap_or(0);
    // Almost every line has a capital, a digit or a letter with an ascender.
    let short =
        letters.iter().all(|l| l.ch == ' ' || "авгдежзиклмнопрстухцчшщъыьэюяacegmnopqrsuvwxyz.,-:;".contains(l.ch));
    let size = ((low + 1 - top) as f32 / if short { 0.47 } else { 0.68 }).clamp(n as f32 * 0.4, n as f32);
    let base = (y0 + low + 1) as f32;

    let width = area.right - area.left;
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut gap = true;
    let mut foot = base;
    // In a stretched line the model sees letters where there is only paper.
    let bare = |l: &Letter| {
        let (at, near) = ((l.at * width) as usize, (0.15 * size) as usize);
        l.sure < 0.8 && (at.saturating_sub(near)..=at + near).all(|c| empty.get(c).copied().unwrap_or(true))
    };
    let letters: Vec<Letter> =
        letters.into_iter().map(|l| if l.ch != ' ' && bare(&l) { Letter { ch: ' ', ..l } } else { l }).collect();
    let shown: Vec<f32> = letters.iter().filter(|l| l.ch != ' ').map(|l| l.at).collect();
    for letter in letters {
        if letter.ch == ' ' {
            gap = true;
            continue;
        }
        let i = glyphs.len();
        let before = if i == 0 { 0.0 } else { shown[i - 1].midpoint(letter.at) };
        let after = shown.get(i + 1).map_or(1.0, |n| n.midpoint(letter.at));
        // The model sometimes loses a space, but on the sheet it shows as a wide empty strip.
        if i > 0 && !gap {
            let cols = (shown[i - 1] * width) as usize..((letter.at * width) as usize).min(empty.len());
            let mut run = 0;
            let widest = empty[cols].iter().fold(0, |best: usize, &e| {
                run = if e { run + 1 } else { 0 };
                best.max(run)
            });
            // Digits have empty space around them even without a space character, especially the one.
            let digit = glyphs[i - 1].ch.is_ascii_digit() || letter.ch.is_ascii_digit();
            gap = widest as f32 > size * if digit { 0.35 } else { 0.17 };
        }
        // Empty strips at a letter's edges are the gap between letters.
        let (from, to) = ((before * width) as usize, ((after * width) as usize).min(empty.len()));
        let full = |c: &usize| !empty[*c];
        // A speck before the first letter or after the last one is not a part of the letter.
        let touching = |cols: &mut dyn Iterator<Item = usize>| {
            let (mut end, mut free) = (None, 0.0);
            for c in cols {
                if empty[c] {
                    free += 1.0;
                } else if end.is_some() && free > 0.2 * size {
                    break;
                } else {
                    (end, free) = (Some(c), 0.0);
                }
            }
            end
        };
        let middle = ((letter.at * width) as usize).min(empty.len());
        let from = if i == 0 { touching(&mut (0..middle).rev()).unwrap_or(middle) } else { from };
        let to = if i + 1 == shown.len() { touching(&mut (middle..to)).map_or(to, |c| c + 1) } else { to };
        let (from, to) = ((from..to).find(full).unwrap_or(from), (from..to).rfind(full).map_or(to, |c| c + 1));
        // Its neighbours may lean over it: only the middle tells where it stands.
        let (inner, outer) = (
            ((from as f32 + middle as f32 * 0.5) / 1.5) as usize,
            ((to as f32 + middle as f32 * 0.5) / 1.5).ceil() as usize,
        );
        let own: Vec<usize> = (y0..y1)
            .filter(|&y| (x0 + inner..x0 + outer.max(inner)).filter(|&x| picture.grey(x, y) < ink).count() > 1)
            .collect();
        let (first, last) = (own.first().copied().unwrap_or(0), own.last().copied().unwrap_or(0));
        // A footnote mark is small and stands above the bottom of the line and of the letter before it: in a photo
        // the whole end of a line may be higher.
        let raised = letter.ch.is_ascii_digit()
            && i > 0
            && !gap
            && (glyphs[i - 1].ch.is_alphanumeric() || "%»)".contains(glyphs[i - 1].ch))
            && last > 0
            && base.min(foot) - last as f32 > 0.24 * size
            && ((last - first) as f32) < 0.6 * size;
        if !raised {
            foot = if last > 0 { last as f32 } else { base };
        }
        let ch = if raised { superscript(letter.ch).unwrap_or(letter.ch) } else { letter.ch };
        let (mut left, right) = ((x0 + from) as f32 / scale, (x0 + to) as f32 / scale);
        // `layout` judges spaces by position on the sheet, so positions are adjusted to the decision already made.
        if let Some(last) = glyphs.last_mut() {
            let (middle, half) = (last.right.midpoint(left), if gap { 0.12 * size / scale } else { 0.0 });
            last.right = if gap { last.right.min(middle - half) } else { middle };
            left = if gap { left.max(middle + half) } else { middle };
        }
        glyphs.push(Glyph {
            ch,
            left,
            right: right.max(left),
            base: base / scale,
            size: 0.0,
            bold: false,
            italic: false,
            font: "Times New Roman",
            gap: std::mem::take(&mut gap),
            ..Glyph::default()
        });
    }
    only_marks(&mut glyphs);
    one_mark(&mut glyphs);
    one_alphabet(&mut glyphs);
    one_dash(&mut glyphs);
    Placed { glyphs, size: size / scale }
}

/// The first pair with the letter counts: a Latin "Y" becomes the usual «У», never the Kazakh letter.
const TWINS: [(&str, &str); 3] =
    [("АВЕКМНОРСТУХІЈЅаеорсухіјѕ", "ABEKMHOPCTYXIJSaeopcyxijs"), ("Ёёї", "Ëëï"), ("Үү", "Yy")];

fn twin(ch: char, to_latin: bool) -> Option<char> {
    TWINS.iter().find_map(|(cyr, lat)| {
        let (from, to) = if to_latin { (cyr, lat) } else { (lat, cyr) };
        from.chars().position(|c| c == ch).and_then(|i| to.chars().nth(i))
    })
}

const RAISED: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹";

/// A part of the sheet as a grey picture on white, `r` in points.
fn piece(picture: &Picture, r: &Rect, scale: f32) -> Option<crate::blocks::Picture> {
    let side = |v: f32, end: usize| ((v * scale).round().max(0.0) as usize).min(end);
    let (x0, x1) = (side(r.left, picture.width), side(r.right, picture.width));
    let (y0, y1) = (side(r.top, picture.height), side(r.bottom, picture.height));
    let dot = |x: usize, y: usize| {
        let i = (y * picture.width + x) * 3;
        picture.data[i..i + 3].iter().map(|v| u32::from(*v)).sum::<u32>() / 3
    };
    let grey: Vec<u32> = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).map(|(x, y)| dot(x, y)).collect();
    let mut sorted = grey.clone();
    sorted.sort_unstable();
    // Most of a line of text is paper.
    let paper = (*sorted.get(sorted.len() * 7 / 10)?).max(1);
    let pixels: Vec<u8> = grey.iter().map(|v| (v * 255 / paper).min(255) as u8).flat_map(|v| [v, v, v, 255]).collect();
    let bytes = crate::blocks::png(x1 - x0, y1 - y0, &pixels)?;
    let place = Place::OnPage { left: x0 as f32 / scale, top: y0 as f32 / scale, behind: true };
    let (width, height) = ((x1 - x0) as f32 / scale, (y1 - y0) as f32 / scale);
    Some(crate::blocks::Picture {
        bytes,
        format: crate::blocks::Format::Png,
        width,
        height,
        place,
        sort: crate::blocks::Sort::Plain,
        what: Content { kind: Shows::Unread, ..Content::default() },
    })
}

/// Makes the whole page one picture: for a page on which the reading broke off.
pub(crate) fn keep(picture: &Picture, page: &mut Page) -> bool {
    let Some(bytes) = crate::look::page(picture) else { return false };
    let (wide, high) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
    let sheet = if wide > high { (842.0, 595.0) } else { (595.0, 842.0) };
    let (width, height) = if page.width > 0.0 && page.height > 0.0 { (page.width, page.height) } else { sheet };
    let k = (width / wide).min(height / high);
    let (own_width, own_height) = (wide * k, high * k);
    let place = Place::OnPage { left: (width - own_width) / 2.0, top: 0.0, behind: true };
    let format = crate::blocks::Format::Jpeg;
    let what = Content { kind: Shows::Sheet, ..Content::default() };
    let cut = crate::blocks::Picture {
        bytes,
        format,
        width: own_width,
        height: own_height,
        place,
        what,
        sort: crate::blocks::Sort::Plain,
    };
    let seen = Seen {
        width,
        height,
        rows: Vec::new(),
        grids: Vec::new(),
        rules: Vec::new(),
        cuts: vec![cut],
        fields: Vec::new(),
    };
    *page = Page {
        width,
        height,
        quality: Quality::Seen,
        blocks: Some(scan_page::page(seen, &|_| None)),
        ..Page::default()
    };
    true
}

/// The footnote mark of this digit: it stays apart from the number or the word before it.
pub fn superscript(digit: char) -> Option<char> {
    RAISED.chars().nth(digit.to_digit(10)? as usize)
}

/// The digit of a raised mark.
pub fn plain_digit(mark: char) -> Option<char> {
    RAISED.chars().position(|c| c == mark).and_then(|n| char::from_digit(u32::try_from(n).ok()?, 10))
}

/// A mark has one or two digits, does not start with a zero and ends the word. Anything else is a mistake of
/// measuring, and the digits stay ordinary.
fn only_marks(glyphs: &mut [Glyph]) {
    let mut from = 0;
    while from < glyphs.len() {
        let run = glyphs[from..].iter().take_while(|g| plain_digit(g.ch).is_some()).count();
        let next = glyphs.get(from + run);
        let ends = next.is_none_or(|g| g.gap || !g.ch.is_alphanumeric() && !",.-–/".contains(g.ch))
            || next.is_some_and(|g| ",.".contains(g.ch))
                && glyphs.get(from + run + 1).is_none_or(|g| g.gap || !g.ch.is_ascii_digit());
        if run > 2 || !ends || run > 0 && glyphs[from].ch == '⁰' {
            for g in &mut glyphs[from..from + run] {
                g.ch = plain_digit(g.ch).unwrap_or(g.ch);
            }
        }
        from += run.max(1);
    }
}

/// «684–07-91»: one number has the same dashes everywhere.
fn one_dash(glyphs: &mut [Glyph]) {
    for word in glyphs.chunk_by_mut(|_, next| !next.gap) {
        let between = |w: &[Glyph], i: usize| {
            i > 0 && w[i - 1].ch.is_ascii_digit() && w.get(i + 1).is_some_and(|g| g.ch.is_ascii_digit())
        };
        if (0..word.len()).any(|i| word[i].ch == '-' && between(word, i)) {
            for i in 0..word.len() {
                if matches!(word[i].ch, '–' | '—') && between(word, i) {
                    word[i].ch = '-';
                }
            }
        }
    }
}

/// «No 47»: the model has seen the sign «№». In a line of Latin text the letters are left as they are.
fn number_sign(glyphs: &mut Vec<Glyph>) {
    let own = glyphs.iter().filter(|g| cyrillic(g.ch)).count();
    let other = glyphs.iter().filter(|g| g.ch.is_alphabetic() && !cyrillic(g.ch)).count();
    if other > own + 6 {
        return;
    }
    let mut i = 0;
    while i + 1 < glyphs.len() {
        let start = i == 0 || glyphs[i].gap || !glyphs[i - 1].ch.is_alphanumeric();
        if start
            && glyphs[i].ch == 'N'
            && "oо".contains(glyphs[i + 1].ch)
            && !glyphs[i + 1].gap
            && glyphs.get(i + 2).is_some_and(|g| g.ch.is_ascii_digit())
            || start && i + 2 == glyphs.len() && i > 0 && glyphs[i].ch == 'N' && "oо".contains(glyphs[i + 1].ch)
        {
            glyphs[i].ch = '№';
            glyphs[i].right = glyphs[i + 1].right;
            glyphs.remove(i + 1);
        }
        i += 1;
    }
}

/// «р/с» before a long number is said in Latin letters when the rest of the row is Latin.
fn account(letters: &mut [Letter]) {
    let is = |i: usize, c: char| letters.get(i).is_some_and(|l| l.ch == c);
    if is(0, 'p') && is(1, '/') && is(2, 'c') && is(3, ' ') {
        (letters[0].ch, letters[2].ch) = ('р', 'с');
    }
}

/// «Соф’'я»: the model sometimes sees one apostrophe twice.
fn one_mark(glyphs: &mut Vec<Glyph>) {
    let mark = |c: char| "'’ʼ‘".contains(c);
    let mut i = 1;
    while i + 1 < glyphs.len() {
        let inside = i > 1 && glyphs[i - 2].ch.is_alphabetic() && glyphs[i + 1].ch.is_alphabetic();
        if inside && mark(glyphs[i - 1].ch) && mark(glyphs[i].ch) && !glyphs[i].gap && !glyphs[i + 1].gap {
            glyphs.remove(i);
        } else {
            i += 1;
        }
    }
}

/// «MИНCК»: one word never mixes two alphabets, yet their letters look the same.
fn one_alphabet(glyphs: &mut [Glyph]) {
    let latin = |c: char| c.is_alphabetic() && !cyrillic(c);
    // «ООО» read as three zeros. In the number "100 000" there are other digits nearby.
    for i in 0..glyphs.len().saturating_sub(2) {
        let zeros = glyphs[i..i + 3].iter().all(|g| g.ch == '0') && !glyphs[i + 1].gap && !glyphs[i + 2].gap;
        let alone = |n: Option<&Glyph>| n.is_none_or(|g| !g.ch.is_ascii_digit() && !",.".contains(g.ch));
        if zeros && alone(i.checked_sub(1).and_then(|p| glyphs.get(p))) && alone(glyphs.get(i + 3)) && glyphs.len() > 3
        {
            glyphs[i..i + 3].iter_mut().for_each(|g| g.ch = 'О');
        }
    }
    let own = glyphs.iter().filter(|g| cyrillic(g.ch)).count();
    let russian = own > glyphs.iter().filter(|g| latin(g.ch)).count();
    for i in 0..glyphs.len() {
        let before = i.checked_sub(1).filter(|_| !glyphs[i].gap).map(|p| glyphs[p].ch);
        let after = glyphs.get(i + 1).filter(|g| !g.gap).map(|g| g.ch);
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let small = |c: Option<char>| c.is_some_and(char::is_lowercase);
        let letter = |c: Option<char>| c.is_some_and(char::is_alphabetic);
        glyphs[i].ch = match glyphs[i].ch {
            // «2200з0», «З4А»: the digit three looks like a letter.
            'з' | 'З' if digit(after) && !letter(before) || digit(before) && digit(after) => '3',
            'о' | 'О' | 'o' | 'O' if digit(after) && (digit(before) || matches!(before, Some('/' | '.'))) => '0',
            // "Telefon0", "c0de".
            '0' if small(before) && !digit(after) => {
                if russian {
                    'о'
                } else {
                    'o'
                }
            }
            // The initial in «Міхневіч Ў. І.» is Cyrillic next to such letters.
            c if russian && latin(c) && before.is_none() && matches!(after, Some('.' | '-')) => {
                let near = |g: Option<&Glyph>| g.is_some_and(|g| cyrillic(g.ch));
                let name = i >= 2 && glyphs[i - 1].ch == '.' && near(glyphs.get(i - 2))
                    || glyphs.get(i + 2).is_some_and(|g| cyrillic(g.ch) && (after == Some('-') || g.gap && i > 0));
                // A birth certificate has a Roman numeral in its series: «I-АР».
                twin(c, false).filter(|_| name && !(c == 'I' && after == Some('-'))).unwrap_or(c)
            }
            c => c,
        };
    }
    let mut from = 0;
    while from < glyphs.len() {
        let to = (from + 1..glyphs.len())
            .find(|&i| glyphs[i].gap || !glyphs[i].ch.is_alphanumeric())
            .unwrap_or(glyphs.len());
        let word = &mut glyphs[from..to];
        let digits = word.iter().filter(|g| g.ch.is_ascii_digit()).count();
        let letters: Vec<char> = word.iter().map(|g| g.ch).filter(|c| c.is_alphabetic()).collect();
        let own_cyrillic = letters.iter().filter(|&&c| cyrillic(c) && twin(c, true).is_none()).count();
        let own_latin = letters.iter().filter(|&&c| latin(c) && twin(c, false).is_none()).count();
        let mixed = letters.iter().any(|&c| cyrillic(c)) && letters.iter().any(|&c| latin(c));
        // Account numbers are written in Latin letters.
        let capitals = letters.iter().all(|c| c.is_uppercase());
        let account =
            own_cyrillic == 0 && (digits >= 10 && letters.len() >= 2 || capitals && digits > 0 && letters.len() >= 5);
        // The heading of a bank code is an English word on any page.
        let code = letters.len() == 3
            && word.len() == 3
            && letters.iter().zip("BIC".chars()).all(|(&c, own)| c == own || twin(c, true) == Some(own));
        let to_latin = match (own_cyrillic, own_latin) {
            _ if account || code => Some(true),
            (0, 1..) if mixed => Some(true),
            (1.., 0) if mixed => Some(false),
            // «Стankevич»: the model slipped into Latin in the middle of a Russian word.
            (1.., 1..) if own_cyrillic >= 2 => {
                for g in word.iter_mut() {
                    let sound = "nkvirstlmdbguzf".find(g.ch).and_then(|i| "нквирстлмдбгузф".chars().nth(i));
                    g.ch = twin(g.ch, false).or(sound).unwrap_or(g.ch);
                }
                None
            }
            (0, 0) if mixed => Some(letters.iter().filter(|&&c| latin(c)).count() * 2 > letters.len()),
            _ => None,
        };
        if let Some(to_latin) = to_latin {
            for g in word {
                g.ch = twin(g.ch, to_latin).unwrap_or(g.ch);
            }
        }
        from = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(word: &str) -> Vec<Glyph> {
        let mut gap = false;
        word.chars()
            .filter_map(|ch| {
                let before = std::mem::replace(&mut gap, ch == ' ');
                (ch != ' ').then_some((ch, before))
            })
            .map(|(ch, gap)| Glyph {
                ch,
                left: 0.0,
                right: 1.0,
                base: 1.0,
                size: 1.0,
                bold: false,
                italic: false,
                font: "",
                gap,
                ..Glyph::default()
            })
            .collect()
    }

    fn fixed(word: &str) -> String {
        let mut glyphs = row(word);
        one_mark(&mut glyphs);
        one_alphabet(&mut glyphs);
        glyphs.iter().map(|g| g.ch).collect()
    }

    fn read(text: &str) -> Vec<Letter> {
        let n = text.chars().count() as f32;
        text.chars().enumerate().map(|(i, ch)| Letter { ch, sure: 0.9, at: (i as f32 + 0.5) / n }).collect()
    }

    #[test]
    fn a_sheet_on_its_side_is_not_turned_back_inside_a_lying_page() {
        let rows = |slope: f32| -> Vec<Found> {
            (0..6u8)
                .map(|n| (Rect { left: 100.0, right: 700.0, top: f32::from(n) * 60.0, bottom: 800.0 }, slope))
                .collect()
        };
        assert_eq!(left_slope(0.7, &rows(0.05)), Some(0.05));
        assert_eq!(left_slope(0.7, &rows(-0.3)), Some(-0.3));
        // Rows of a sheet that lies on its side are nearly upright.
        assert_eq!((left_slope(0.7, &rows(9.0)), left_slope(0.7, &rows(-30.0))), (None, None));
        assert_eq!((left_slope(0.7, &rows(0.01)), left_slope(0.97, &rows(0.05))), (None, None));
    }

    #[test]
    fn a_row_with_an_area_of_its_own_is_not_read_twice() {
        let area = |left, top, right, bottom| Rect { left, top, right, bottom };
        let halves = |a: Rect, own: bool| {
            let middle = (a.top + a.bottom) / 2.0;
            if a.bottom - a.top < 30.0 {
                return vec![(a, own)];
            }
            vec![(Rect { bottom: middle, ..a }, own), (Rect { top: middle, ..a }, own)]
        };
        let tall = (area(10.0, 10.0, 200.0, 50.0), false);
        let lower = (area(10.0, 31.0, 260.0, 49.0), false);
        let beside = (area(300.0, 31.0, 400.0, 49.0), false);
        let tops =
            |areas: Vec<(Rect, bool)>| -> Vec<f32> { rows_apart(areas, halves).iter().map(|(a, _)| a.top).collect() };
        assert_eq!(tops(vec![tall, lower]), [10.0, 31.0]);
        assert_eq!(tops(vec![tall, beside]), [10.0, 30.0, 31.0]);
    }

    #[test]
    fn two_readers_must_agree_on_digits() {
        let split = differences(&read("within 30 days"), &read("within 80 days"), false);
        assert_eq!(split.len(), 1);
        assert!(split[0].0 > 0.4 && split[0].1 < 0.7, "{split:?}");
        assert!(differences(&read("wlthin 30 days"), &read("within 30 days"), false).is_empty());
        assert_eq!(differences(&read("wlthin 30 days"), &read("within 30 days"), true).len(), 1);
    }

    #[test]
    fn square_numbers_do_not_hide_a_sheet_on_its_side() {
        let own = |wide: f32, high: f32| Rect { left: 0.0, right: wide, top: 0.0, bottom: high };
        let sheet = |turned: bool| {
            let turn = |w: f32, h: f32| if turned { own(h, w) } else { own(w, h) };
            let mut boxes = vec![own(30.0, 28.0); 40];
            boxes.extend(vec![turn(300.0, 30.0); 12]);
            boxes.extend(vec![turn(30.0, 120.0); 3]);
            boxes
        };
        assert!(on_its_side(sheet(true).iter()) && !on_its_side(sheet(false).iter()));
        assert!(!on_its_side([].iter()));
    }

    #[test]
    fn long_rows_tell_which_way_is_up() {
        // Six short rows of a table are sure in both positions, the six long ones only in one.
        let page = |long: f32| [(0.98, 8.0); 6].into_iter().chain([(long, 60.0); 6]).collect::<Vec<_>>();
        assert!(weighed(page(0.99)) > weighed(page(0.45)) + 0.2);
        assert_eq!(weighed(vec![]), 1.0);
    }

    #[test]
    fn a_narrow_box_on_a_border_stays() {
        let flat = |y: f32| Rect { left: 0.0, right: 200.0, top: y, bottom: y };
        let down = |x: f32| Rect { left: x, right: x, top: 0.0, bottom: 90.0 };
        let rules = [flat(0.0), flat(90.0), down(0.0), down(100.0), down(200.0)];
        let (grids, _) = scan_page::grids(&rules, (600.0, 800.0));
        assert_eq!(grids.len(), 1);
        let area = |left: f32, right: f32| Rect { left, right, top: 30.0, bottom: 45.0 };
        assert_eq!(split_cells(area(96.0, 104.0), &grids, 1.0).len(), 1);
        assert_eq!(split_cells(area(50.0, 150.0), &grids, 1.0).len(), 2);
    }

    #[test]
    fn a_dropped_letter_is_noticed() {
        let mut p = Picture { width: 200, height: 60, data: vec![250; 200 * 60 * 3] };
        let area = Rect { left: 20.0, top: 10.0, right: 60.0, bottom: 45.0 };
        (30..36).for_each(|x| p.data[(35 * 200 + x) * 3..][..3].fill(10));
        assert!(!missed(&Light::of(&p), &p, &area, 30.0));
        (15..36).for_each(|y| p.data[(y * 200 + 30) * 3..][..15].fill(10));
        assert!(missed(&Light::of(&p), &p, &area, 30.0));
    }

    #[test]
    fn a_page_that_cannot_be_read_stays_as_a_picture() {
        for (width, height, known) in [(200, 280, 0.0), (300, 200, 612.0)] {
            let picture = Picture { width, height, data: vec![120; width * height * 3] };
            let mut page = Page { width: known, height: known, ..Page::default() };
            assert!(keep(&picture, &mut page));
            let empty = Page { width: 595.0, height: 842.0, quality: Quality::Seen, ..Page::default() };
            let package = crate::layout::traced(&[page, empty]).0;
            let file = crate::docx::Package::read(&package.write().unwrap()).unwrap();
            assert_eq!(file.part_str("word/document.xml").unwrap().matches("<pic:pic").count(), 1);
        }
    }

    #[test]
    fn slips_are_put_right() {
        let fixed = |t: &str| {
            let mut own = read(t);
            tidy(&mut own);
            own.iter().map(|l| l.ch).collect::<String>()
        };
        assert_eq!((fixed("РАСЧёТЫ"), fixed("УКРАїНИ")), ("РАСЧЁТЫ".into(), "УКРАЇНИ".into()));
        assert_eq!((fixed("её Ёж"), fixed("1;150.00; 2")), ("её Ёж".into(), "1,150.00; 2".into()));
        assert_eq!((fixed("Швець Ю. д."), fixed("г. Б. Савчин")), ("Швець Ю. Д.".into(), "Г. Б. Савчин".into()));
        assert_eq!(fixed("г. Минск, д. 9"), "г. Минск, д. 9");
        assert!(only_narrow(&read("РШЕННЯ"), &read("РІШЕННЯ")));
        assert!(!only_narrow(&read("№ 28"), &read("№ 218")) && !only_narrow(&read("РІШЕННЯ"), &read("РШЕННЯ")));
    }

    #[test]
    fn made_up_words_are_not_print() {
        let row = |text: &str, sure: &str| -> Vec<Letter> {
            let mut row = read(text);
            row.iter_mut().zip(sure.bytes()).for_each(|(l, s)| l.sure = f32::from(s - b'0') / 9.0);
            row
        };
        // As a contract upside down was read.
        let made_up = row("аренды непжы пжиомщен", "999998999679995586989");
        assert!(nonsense(&made_up) && !printed(&made_up, 0.88, false));
        assert!(nonsense(&row("Bоwжней иwжи", "999999999999")), "two alphabets in a word");
        // One doubtful word in a row, a code, a name.
        assert!(!nonsense(&row("Рашэнне можа быць абскарджана", "99999999939989999999999999999")));
        assert!(!nonsense(&row("МР 3127745 выдан", "9999999999999999")));
        assert!(!nonsense(&row("ул", "33")), "too short to judge");
    }

    #[test]
    fn a_word_has_one_alphabet() {
        assert_eq!(fixed("M\u{418}\u{41D}C\u{41A}"), "МИНСК");
        assert_eq!(fixed("L\u{43E}renz\u{43E}"), "Lorenzo");
        assert_eq!(fixed("Стankevич"), "Станкевич");
        assert_eq!((fixed("000«Вереск»"), fixed("100000,50")), ("ООО«Вереск»".into(), "100000,50".into()));
        assert_eq!((fixed("2200з0"), fixed("З4А")), ("220030".into(), "34А".into()));
        assert_eq!((fixed("09/о3/1968"), fixed("Telefon0")), ("09/03/1968".into(), "Telefono".into()));
        assert_eq!((fixed("З.П."), fixed("D704X"), fixed("100")), ("З.П.".into(), "D704X".into(), "100".into()));
        // An account number read as Cyrillic.
        assert_eq!(fixed("\u{412}Y86\u{410}\u{41A}\u{412}\u{412}30120000751930000000"), "BY86AKBB30120000751930000000");
        assert_eq!(fixed("АКВВВУ2Х"), "AKBBBY2X");
        // A Kazakh letter in place of "Y", and the word before such a code.
        assert_eq!(
            (fixed("\u{410}\u{41A}\u{412}\u{412}\u{412}\u{4AE}2\u{425}"), fixed("\u{412}\u{406}\u{421}")),
            ("AKBBBY2X".into(), "BIC".into())
        );
        assert_eq!((fixed("ВІН"), fixed("ВІСІМ")), ("ВІН".into(), "ВІСІМ".into()));
        for word in ["НАВОСЕР", "СОВЕТСК", "КАРТОЧКА", "МОСКВА", "ВЕС", "БИК", "АВС"]
        {
            assert_eq!(fixed(word), word);
        }
        assert_eq!(fixed("МР2847561"), "МР2847561");
        for (cyr, lat) in TWINS {
            assert_eq!(cyr.chars().count(), lat.chars().count());
        }
    }

    #[test]
    fn doubtful_names_and_numbers_are_noticed() {
        let word = |s: &str, sure: f32| s.chars().map(|ch| Letter { ch, sure, at: 0.0 }).collect::<Vec<_>>();
        assert!(shaky(&word("1985", 0.4)) && shaky(&word("Лапшина", 0.4)));
        assert!(!shaky(&word("договор", 0.4)) && !shaky(&word("1985", 0.95)));
        assert!(suspicious(&row("паспорт МР 284756¹ выдан")) && suspicious(&row("от 14.07.198⁵")));
        assert!(!suspicious(&row("белорусских рублей¹.")));
        assert!(suspicious(&row("от 01,12.2024")) && !suspicious(&row("от 01.12.2024 на 1,275.50")));
        assert!(
            !suspicious(&row("счёт GB29NWBK60161331926819, банк")) && !suspicious(&row("GB29 NWBK 6016 1331 9268 19"))
        );
        let bottom = format!("P<BLRSURNAME<<NAME{}", "<".repeat(26));
        assert!(!suspicious(&row(&bottom)) && suspicious(&row(&bottom[1..])));
        assert!(suspicious(&row("счёт GB29NWBK60161331926818")) && suspicious(&row("GB29 NWBK 6016 1331 9268 18")));
        assert!(
            suspicious(&row("счёт 6B29NWBK60161331926819")) && suspicious(&row("IBAN 6B29 NWBK 6016 1331 9268 19"))
        );
        assert!(!suspicious(&row("IT60 X054 2811 1010 0000 0123 456")), "a group inside is not a beginning");
    }

    #[test]
    fn an_initial_is_cyrillic_and_an_apostrophe_is_single() {
        assert_eq!(fixed("Міхневіч Ў. I."), "МіхневічЎ.\u{406}.");
        assert_eq!(fixed("Соф’'я"), "Соф’я");
        assert_eq!(fixed("I-АР"), "I-АР");
    }

    #[test]
    fn a_sheet_in_waves_is_flattened() {
        let (w, h) = (1600, 1000);
        let wave = |x: usize| 14.0 * (x as f32 / 1600.0 * std::f32::consts::TAU).sin();
        let mut p = Picture { width: w, height: h, data: vec![250; w * h * 3] };
        for i in 1..9 {
            for x in 100..1500 {
                let y = (i * 100) as f32 + wave(x);
                (0..3).for_each(|d| p.data[((y as usize + d) * w + x) * 3..][..3].fill(20));
            }
        }
        let b = bend(&strokes(&p, 0), (800.0, 500.0), 0.0015).unwrap();
        let off = |x: usize| (b.down(x as f32 - 800.0, 0.0) - wave(x)).abs();
        assert!((200..1400).step_by(50).all(|x| off(x) < 4.0), "{b:?}");
    }

    #[test]
    fn a_column_explains_a_lonely_letter() {
        let flat = |y: f32| Rect { left: 0.0, right: 200.0, top: y, bottom: y };
        let down = |x: f32| Rect { left: x, right: x, top: 0.0, bottom: 100.0 };
        let mut rules: Vec<Rect> = (0..6).map(|i| flat(20.0 * i as f32)).collect();
        rules.extend([down(0.0), down(100.0), down(200.0)]);
        let (grids, _) = scan_page::grids(&rules, (600.0, 800.0));
        let put = |left: &[&str], right: &[&str]| {
            let column = |x: f32, all: &[&str]| -> Vec<(Rect, bool, Line)> {
                let one = |(i, t): (usize, &&str)| {
                    let letters = read(t);
                    let top = 20.0 * i as f32 + 4.0;
                    let line = Line {
                        cyrillic: letters.clone(),
                        letters,
                        trust: 0.8,
                        foreign: false,
                        split: vec![],
                        odd: false,
                    };
                    (Rect { left: x, right: x + 10.0, top, bottom: top + 12.0 }, false, line)
                };
                all.iter().enumerate().map(one).collect()
            };
            let mut all = column(40.0, left);
            all.extend(column(140.0, right));
            by_column(&mut all, &grids, 1.0);
            all.iter().map(|r| r.2.letters.iter().map(|l| l.ch).collect::<String>()).collect::<Vec<_>>()
        };
        assert_eq!(
            put(&["А", "в", "D", "С", "D"], &["4", "з", "10", "7", "3"]),
            ["A", "B", "D", "C", "D", "4", "3", "10", "7", "3"]
        );
        // Points of a list and words stay as they are.
        let same = ["а", "б", "в", "з", "д", "вода", "з", "4", "дом", "лес"];
        assert_eq!(put(&same[..5], &same[5..]), same);
    }

    #[test]
    fn an_empty_sliver_is_no_digit() {
        let mut p = Picture::blank(200, 60);
        (12..32).for_each(|y| p.data[(y * 200 + 101) * 3..][..9].fill(0));
        let own = |left: f32| Rect { left, right: left + 6.0, top: 8.0, bottom: 36.0 };
        let light = Light::of(&p);
        assert!(inked(&light, &p, &own(100.0)) && !inked(&light, &p, &own(50.0)));
    }

    #[test]
    fn a_dash_alone_in_its_cell_is_found() {
        let flat = |y: f32| Rect { left: 0.0, right: 300.0, top: y, bottom: y };
        let down = |x: f32| Rect { left: x, right: x, top: 0.0, bottom: 60.0 };
        let mut rules: Vec<Rect> = [0.0, 30.0, 60.0].map(flat).to_vec();
        rules.extend([0.0, 100.0, 200.0, 300.0].map(down));
        let (grids, _) = scan_page::grids(&rules, (600.0, 800.0));
        let mut p = Picture::blank(320, 80);
        let mut bar = |x: usize, y: usize, wide: usize, high: usize| {
            (y..y + high).for_each(|y| p.data[(y * 320 + x) * 3..][..3 * wide].fill(0));
        };
        bar(48, 15, 4, 1);
        // A letter, a speck, and a dash beside a number that is known.
        bar(148, 10, 4, 9);
        bar(250, 15, 1, 1);
        bar(48, 45, 4, 1);
        let known = [Rect { left: 40.0, right: 60.0, top: 38.0, bottom: 52.0 }];
        let found = lone_dashes(&p, &Light::of(&p), &grids, &known, 1.0);
        assert!(matches!(found[..], [Rect { left: 47.0, right: 53.0, .. }]), "{found:?}");
    }

    #[test]
    fn a_number_without_its_end_is_noticed() {
        assert!(broken_off("83,") && broken_off("1.246,"));
        assert!(!broken_off("83,7") && !broken_off("83.") && !broken_off("дом,"));
    }

    #[test]
    fn a_number_cut_at_a_digit_is_one_row() {
        let own = |left: f32, right: f32| Rect { left, right, top: 100.0, bottom: 114.0 };
        let cut = [own(92.0, 253.0), own(253.0, 259.0), own(261.0, 269.0), own(269.0, 543.0)];
        assert_eq!(whole_rows(&cut, &[], &[], 1.0), [own(92.0, 543.0)]);
        // Two columns, and a number that stands apart from its text.
        assert_eq!(whole_rows(&[own(0.0, 200.0), own(204.0, 400.0)], &[], &[], 1.0).len(), 2);
        assert_eq!(whole_rows(&[own(0.0, 8.0), own(20.0, 400.0)], &[], &[], 1.0).len(), 2);
        // Two columns with a sliver of the gap between them.
        assert_eq!(whole_rows(&[own(0.0, 200.0), own(200.0, 202.0), own(202.0, 400.0)], &[], &[], 1.0).len(), 3);
        // A border between them.
        let flat = |y: f32| Rect { left: 0.0, right: 200.0, top: y, bottom: y };
        let down = |x: f32| Rect { left: x, right: x, top: 90.0, bottom: 130.0 };
        let (grids, _) =
            scan_page::grids(&[flat(90.0), flat(130.0), down(0.0), down(50.0), down(200.0)], (600.0, 800.0));
        assert_eq!(whole_rows(&[own(40.0, 48.0), own(52.0, 150.0)], &grids, &[], 1.0).len(), 2);
        // The piece under a stamp stays apart.
        assert_eq!(whole_rows(&cut, &[], &[own(90.0, 110.0)], 1.0), [cut[0], own(253.0, 543.0)]);
    }

    #[test]
    fn readers_that_count_other_letters_are_noticed() {
        assert!(other_count(&read("РШЕННЯ"), &read("РШШЕННЯ")));
        assert!(!other_count(&read("РІШЕННЯ суду"), &read("РИШЕННЯ суду")));
        assert!(!other_count(&read("рішення"), &read("ріщшення")) && !other_count(&read("ООО"), &read("ОООО")));
    }

    #[test]
    fn a_number_under_the_edge_of_a_stamp_is_print() {
        assert_eq!(torn(&read("*з. 162/4,5"), &[]).len(), 1);
        assert!(torn(&read("*з. 162/4,5"), &[(0.0, 1.0)]).is_empty(), "the readers differ");
        assert!(torn(&read("УЧЕБНАЯ 17"), &[]).is_empty());
    }

    #[test]
    fn a_line_through_indents_is_not_the_edge() {
        // Eight rows begin at the margin, which leans by 0.01; nine paragraphs are indented more and more.
        let margin = (0..8).map(|i| (-600.0 + i as f32 * 1.0, i as f32 * 100.0 - 400.0));
        let indents = (0..9).map(|i| (-560.0 + i as f32 * 4.0, i as f32 * 100.0 - 450.0));
        let points: Vec<_> = margin.chain(indents).collect();
        let slope = |off: f32| upright_edge(&points, 1600.0, 2300.0, 0.0, off).unwrap().0;
        assert!((slope(0.05) - 0.04).abs() < 0.002 && (slope(0.025) - 0.01).abs() < 0.002);
    }

    #[test]
    fn borders_show_what_is_upright() {
        let (w, h) = (1200, 1600);
        let mut p = Picture { width: w, height: h, data: vec![250; w * h * 3] };
        for i in 0..3 {
            for y in 200..1400 {
                let x = 200 + i * 400 + (y - 200) / 50;
                p.data[(y * w + x) * 3..][..9].fill(20);
            }
        }
        let (lean, by_x) = upright_strokes(&p).unwrap();
        assert!((lean - 0.02).abs() < 0.004 && by_x.abs() * 600.0 < 0.004, "{lean} {by_x}");
        assert!(upright_strokes(&Picture { width: w, height: h, data: vec![250; w * h * 3] }).is_none());
    }

    #[test]
    fn a_photo_at_an_angle_is_flattened() {
        // Slopes grow from top to bottom, one line is measured wrong.
        let mut lines: Vec<_> = (-5..=5).map(|i| (0.0, i as f32 * 100.0, 0.02 + i as f32 * 0.006, 900.0)).collect();
        lines.push((0.0, 50.0, -0.2, 900.0));
        let b = bend(&lines, (800.0, 1150.0), 0.006).unwrap();
        assert!((b.slope(0.0, 0.0) - 0.02).abs() < 0.002 && (b.slope(0.0, 500.0) - 0.05).abs() < 0.004, "{b:?}");
        let flat: Vec<_> = (0..9).map(|i| (0.0, i as f32 * 100.0, 0.0005, 900.0)).collect();
        assert!(bend(&flat, (800.0, 1150.0), 0.006).is_none());
    }

    #[test]
    fn dashes_and_the_number_sign_are_restored() {
        let dash = |t: &str| {
            let mut g = row(t);
            one_dash(&mut g);
            g.iter().map(|g| g.ch).collect::<String>()
        };
        let marks = |t: &str| {
            let mut g = row(t);
            only_marks(&mut g);
            g.iter().map(|g| g.ch).collect::<String>()
        };
        assert_eq!((marks("рублей¹,"), marks("60¹²")), ("рублей¹,".into(), "60¹²".into()));
        assert_eq!((marks("3⁰⁸¹⁹⁴⁶"), marks("27²,60")), ("3081946".into(), "272,60".into()));
        assert_eq!((dash("684–07-91"), dash("2024–2025")), ("684-07-91".into(), "2024–2025".into()));
        assert_eq!(dash("5–7 63-19"), "5–763-19");
        let sign = |t: &str| {
            let mut g = row(t);
            number_sign(&mut g);
            g.iter().map(|g| g.ch).collect::<String>()
        };
        assert_eq!((sign("Договор No 47"), sign("No47")), ("Договор№47".into(), "№47".into()));
        assert_eq!((sign("Agreement No 47"), sign("No. KH27")), ("AgreementNo47".into(), "No.KH27".into()));
    }

    #[test]
    fn a_raised_digit_is_a_mark() {
        let mut p = Picture::blank(200, 40);
        let mut bar = |xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
            for y in ys {
                xs.clone().for_each(|x| p.data[(y * 200 + x) * 3..][..3].fill(0));
            }
        };
        (0..4).for_each(|i| bar(20 + i * 20..30 + i * 20, 10..32));
        bar(100..106, 6..19);
        let area = Rect { left: 10.0, top: 2.0, right: 116.0, bottom: 38.0 };
        let letters = [15.0, 35.0, 55.0, 75.0, 93.0].iter().zip("50,02".chars());
        let letters = letters.map(|(x, ch)| Letter { ch, sure: 1.0, at: x / 106.0 }).collect();
        assert_eq!(place(&p, &area, letters, SCALE).glyphs.iter().map(|g| g.ch).collect::<String>(), "50,0²");
    }

    #[test]
    fn a_latin_word_needs_proof() {
        let word = |s: &str| s.chars().map(|ch| Letter { ch, sure: 1.0, at: 0.0 }).collect::<Vec<_>>();
        assert!(surely_latin(&word("АНЛАУА"), &word("AHLAYA")) && surely_latin(&word("Persоnаl"), &word("Personal")));
        assert!(!surely_latin(&word("Вiн"), &word("Bih")) && !surely_latin(&word("Серія"), &word("Cepis")));
        assert!(!surely_latin(&word("БIК"), &word("BIK")));
    }

    #[test]
    fn an_account_checks_itself() {
        let check = |s: &str| is_account(&s.chars().collect::<Vec<_>>());
        assert!(check("GB29NWBK60161331926819"));
        assert!(!check("GB29NWBK6016131926819") && !check("GB29NWBK60161331926818") && !check("МР2847561"));
    }

    #[test]
    fn a_tilted_sheet_is_levelled() {
        let mut p = Picture::blank(300, 200);
        for x in 40..260 {
            let y = 80 + (x - 40) / 20;
            (y..y + 4).for_each(|y| p.data[(y * 300 + x) * 3..][..3].fill(0));
        }
        assert!((tilt(&p) - 0.05).abs() < 0.004, "{}", tilt(&p));
        let level = p.level(0.05);
        let row = |x: usize| (0..200).find(|&y| level.grey(x, y) < 128).unwrap();
        assert!(row(60).abs_diff(row(240)) <= 1, "{} {}", row(60), row(240));
        assert_eq!(p.quarter().quarter().quarter().quarter().data, p.data);
    }
}
