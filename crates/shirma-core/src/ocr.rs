//! Reading scans: a page image becomes the same positioned letters as in an ordinary PDF.
//!
//! PP-OCR finds and reads the lines through ONNX Runtime. Everything happens on this computer.

use crate::pdf::{Glyph, Page, Quality, Rect};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use std::sync::OnceLock;

/// Pixels per point: 200 per inch.
pub const SCALE: f32 = 200.0 / 72.0;
/// Below this confidence a person should reread the page.
pub const CLEAR: f32 = 0.9;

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

    fn grey(&self, x: usize, y: usize) -> u8 {
        let i = (y * self.width + x) * 3;
        let [b, g, r] = [self.data[i], self.data[i + 1], self.data[i + 2]].map(u32::from);
        ((b * 29 + g * 150 + r * 77) >> 8) as u8
    }

    /// The colour between pixels; white beyond the edge.
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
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

    /// A quarter turn clockwise.
    fn quarter(&self) -> Self {
        let mut out = Self::blank(self.height, self.width);
        for y in 0..self.height {
            for x in 0..self.width {
                let (from, to) = ((y * self.width + x) * 3, (x * self.height + self.height - 1 - y) * 3);
                out.data[to..to + 3].copy_from_slice(&self.data[from..from + 3]);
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

/// The slant of the sheet. When it is guessed right, text and table lines gather into the sharpest bands.
fn tilt(picture: &Picture) -> f32 {
    let mut points = Vec::new();
    for y in 0..picture.height {
        for x in (y % 3..picture.width).step_by(3) {
            if picture.grey(x, y) < 130 {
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

/// A line that was read. The model sometimes writes a lone surname in Latin, so there is also a reading without it.
struct Line {
    letters: Vec<Letter>,
    trust: f32,
    cyrillic: Vec<Letter>,
}

fn cyrillic(c: char) -> bool {
    ('\u{400}'..='\u{52F}').contains(&c)
}

struct Letter {
    ch: char,
    /// The middle of the letter, as a share of the box width.
    at: f32,
}

/// A line reading model and its characters.
struct Reader {
    model: Session,
    signs: Vec<char>,
}

pub struct Eyes {
    lines: Session,
    /// Cyrillic and basic Latin.
    letters: Reader,
    /// All of Latin; reads Italian, account numbers and codes more accurately.
    latin: Reader,
}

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
        let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).clamp(1, 8));
        let session = |name: &str| {
            Session::builder(started)
                .ok()?
                .with_intra_threads(threads)
                .ok()?
                .with_log_level(ort::logging::LogLevel::Error)
                .ok()?
                .commit_from_file(folder.join(name))
                .ok()
        };
        let reader = |name: &str| {
            // The zeroth character is "nothing", the last one is a space.
            let list = std::fs::read_to_string(folder.join(format!("{name}.txt"))).ok()?;
            let signs = std::iter::once('\0').chain(list.lines().map(|l| l.chars().next().unwrap_or(' '))).chain([' ']);
            Some(Reader { model: session(&format!("{name}.onnx"))?, signs: signs.collect() })
        };
        Some(Self { lines: session("lines.onnx")?, letters: reader("letters")?, latin: reader("latin")? })
    }

    /// Reads the image and puts letters and lines into `page`. Returns confidence from 0 to 1.
    pub fn read(&mut self, picture: &Picture, page: &mut Page) -> Option<f32> {
        let mut picture = self.upright(picture)?;
        let slope = tilt(&picture);
        if slope.abs() > 0.0005 {
            picture = picture.level(slope);
        }
        let ruled = rulings(&mut picture);
        let mut read = Vec::new();
        for area in self.find(&picture)? {
            read.push((area, self.row(&picture, &area)?));
        }
        // Confidently read lines decide which alphabet the page is in.
        let firm = |f: fn(char) -> bool| {
            read.iter().filter(|r| r.1.trust > CLEAR).flat_map(|r| &r.1.letters).filter(|l| f(l.ch)).count()
        };
        let russian = firm(cyrillic) > 3 * firm(|c| c.is_ascii_alphabetic());
        let mut rows = Vec::new();
        let (mut sure, mut count) = (0.0, 0usize);
        for (area, mut line) in read {
            let latin = line.letters.iter().any(|l| l.ch.is_ascii_alphabetic());
            if russian && latin && line.trust < CLEAR {
                line.letters = line.cyrillic;
            }
            let shown = line.letters.iter().filter(|l| l.ch != ' ').count();
            sure += line.trust * shown as f32;
            count += shown;
            if shown > 0 {
                rows.push(place(&picture, &area, line.letters));
            }
        }
        page.width = picture.width as f32 / SCALE;
        page.height = picture.height as f32 / SCALE;
        page.glyphs = even(rows);
        page.lines = ruled;
        page.turned.clear();
        page.images.clear();
        page.quality = Quality::Seen;
        Some(if count == 0 { 0.0 } else { sure / count as f32 })
    }

    /// The sheet may have been placed sideways or upside down.
    fn upright(&mut self, picture: &Picture) -> Option<Picture> {
        let first = self.legible(picture)?;
        if first > 0.85 {
            return Some(picture.clone());
        }
        let mut best = (first, picture.clone());
        let mut turned = picture.clone();
        for _ in 0..3 {
            turned = turned.quarter();
            let score = self.legible(&turned)?;
            // A sheet without legible text is left as is.
            if score > best.0 + 0.1 {
                best = (score, turned.clone());
            }
        }
        Some(best.1)
    }

    /// How confidently the longest lines are read.
    fn legible(&mut self, picture: &Picture) -> Option<f32> {
        let mut found = self.find(picture)?;
        found.sort_by(|a, b| (b.right - b.left).total_cmp(&(a.right - a.left)));
        // Text lying on its side gives tall narrow boxes.
        let tall = found.iter().filter(|f| f.bottom - f.top > 1.5 * (f.right - f.left)).count();
        if tall * 2 > found.len() {
            return Some(0.0);
        }
        found.truncate(8);
        let mut sum = 0.0;
        for f in &found {
            sum += self.letters.spell(picture, f)?.1;
        }
        Some(if found.is_empty() { 1.0 } else { sum / found.len() as f32 })
    }

    fn find(&mut self, picture: &Picture) -> Option<Vec<Rect>> {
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
        let out = self.lines.run(ort::inputs![tensor]).ok()?;
        let (_, map) = out[0].try_extract_tensor::<f32>().ok()?;
        if map.len() != w * h {
            return None;
        }
        let (kx, ky) = (picture.width as f32 / w as f32, picture.height as f32 / h as f32);
        Some(blobs(map, w, h).into_iter().map(|b| b.scaled(kx, ky, &whole)).collect())
    }

    /// A whole line: the second model reads Latin and long numbers.
    fn row(&mut self, picture: &Picture, area: &Rect) -> Option<Line> {
        let odds = self.letters.odds(picture, area, 1.0)?;
        let (mut letters, trust) = self.letters.decode(&odds, |_| true)?;
        let (own, _) = self.letters.decode(&odds, |c| !c.is_alphabetic() || cyrillic(c))?;
        let count = |f: fn(char) -> bool| letters.iter().filter(|l| f(l.ch)).count();
        let (latin, all) = (count(|c| c.is_ascii_alphabetic()), count(char::is_alphabetic));
        if latin * 3 > all * 2 {
            let (other, sure) = self.latin.spell(picture, area)?;
            let whole = other.len() * 10 >= letters.len() * 8;
            let (letters, trust) = if whole && sure > trust - 0.05 { (other, sure) } else { (letters, trust) };
            return Some(Line { letters, trust, cyrillic: own });
        }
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
                    let account = is_account(&other);
                    if account || best.is_none() && sure > 0.8 && other.len().abs_diff(word.len()) <= 3 {
                        best = Some(other);
                    }
                    if account {
                        break;
                    }
                }
                if let Some(other) = best {
                    let other = other.into_iter().map(|l| Letter { ch: l.ch, at: start + l.at * (end - start) });
                    letters.splice(from..to, other.collect::<Vec<_>>());
                }
            }
            to = from.saturating_sub(1);
        }
        Some(Line { letters, trust, cyrillic: own })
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
        let mut input = Vec::with_capacity(w * 48 * 3);
        (0..3).for_each(|c| input.extend(points.iter().map(|p| p[c] / 127.5 - 1.0)));
        let tensor = Tensor::from_array(([1, 3, 48, w], input)).ok()?;
        let out = self.model.run(ort::inputs![tensor]).ok()?;
        let (shape, odds) = out[0].try_extract_tensor::<f32>().ok()?;
        (usize::try_from(*shape.last()?).ok()? == self.signs.len()).then(|| odds.to_vec())
    }

    fn decode(&self, odds: &[f32], allowed: impl Fn(char) -> bool) -> Option<(Vec<Letter>, f32)> {
        let signs = self.signs.len();
        let open: Vec<bool> = self.signs.iter().map(|&c| allowed(c)).collect();
        let steps = odds.len() / signs;
        let (mut letters, mut sure, mut last) = (Vec::new(), 0.0, 0);
        for (i, row) in odds.chunks_exact(signs).enumerate() {
            let (best, p) = row.iter().enumerate().filter(|(n, _)| open[*n]).max_by(|a, b| a.1.total_cmp(b.1))?;
            if best != 0 && best != last {
                sure += p;
                letters.push(Letter { ch: self.signs[best], at: (i as f32 + 0.5) / steps as f32 });
            }
            last = best;
        }
        let trust = if letters.is_empty() { 0.0 } else { sure / letters.len() as f32 };
        Some((letters, trust))
    }
}

/// Checksum of an account number (IBAN).
fn is_account(letters: &[Letter]) -> bool {
    let text: Vec<char> = letters.iter().map(|l| l.ch).collect();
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
        out.push(Blob { left, right, top, bottom });
    }
    out
}

/// Finds the lines of tables and forms and erases them from the image so they are not read as letters.
fn rulings(picture: &mut Picture) -> Vec<Rect> {
    let (w, h) = (picture.width, picture.height);
    let dark: Vec<bool> = (0..w * h).map(|i| picture.grey(i % w, i / w) < 150).collect();
    let across = runs(w, h, 80, |x, y| dark[y * w + x]);
    let down: Vec<[usize; 4]> = runs(h, w, 45, |y, x| dark[y * w + x])
        .into_iter()
        .map(|[top, bottom, left, right]| [left, right, top, bottom])
        // A vertical line without a horizontal one is a letter or the edge of the sheet.
        .filter(|v| across.iter().any(|a| v[0] + 8 >= a[0] && v[1] <= a[1] + 8 && v[2] <= a[3] + 8 && v[3] + 8 >= a[2]))
        .collect();
    let mut out = Vec::new();
    for (list, flat) in [(&across, true), (&down, false)] {
        for &[left, right, top, bottom] in list {
            for y in top.saturating_sub(1)..=(bottom + 1).min(h - 1) {
                for x in left.saturating_sub(1)..=(right + 1).min(w - 1) {
                    picture.data[(y * w + x) * 3..][..3].fill(255);
                }
            }
            let (x, y) = (left.midpoint(right) as f32 / SCALE, top.midpoint(bottom) as f32 / SCALE);
            let end = |v: usize| v as f32 / SCALE;
            out.push(if flat {
                Rect { left: end(left), right: end(right), top: y, bottom: y }
            } else {
                Rect { left: x, right: x, top: end(top), bottom: end(bottom) }
            });
        }
    }
    out
}

/// Long dark segments along the first axis: `[start, end, top, bottom]`.
fn runs(long: usize, short: usize, least: usize, dark: impl Fn(usize, usize) -> bool) -> Vec<[usize; 4]> {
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
    // A thick blob or a line of letters is not a rule: around a rule it is almost empty.
    out.retain(|r| {
        let light = |s: usize| (r[0]..=r[1]).filter(|&l| dark(l, s)).count() * 4 < r[1] - r[0];
        r[3] - r[2] <= 12 && (r[2] < 4 || light(r[2] - 4)) && (r[3] + 4 >= short || light(r[3] + 4))
    });
    out
}

struct Row {
    glyphs: Vec<Glyph>,
    size: f32,
}

/// Places a line's letters on the sheet: where their bottom is, their size, where the spaces between words are.
fn place(picture: &Picture, area: &Rect, letters: Vec<Letter>) -> Row {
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
    let rows: Vec<f32> = (y0..y1).map(|y| (x0..x1).filter(|&x| picture.grey(x, y) < ink).count() as f32).collect();
    let empty: Vec<bool> = (x0..x1).map(|x| !(y0..y1).any(|y| picture.grey(x, y) < faint)).collect();
    let row = |i: usize| rows.get(i).copied().unwrap_or(0.0);
    let n = rows.len();
    let low = (n / 2..n).max_by(|&a, &b| (row(a) - row(a + 2)).total_cmp(&(row(b) - row(b + 2)))).unwrap_or(n);
    let top = (0..low).find(|&i| row(i) >= 2.0).unwrap_or(0);
    // Almost every line has a capital, a digit or a letter with an ascender.
    let short =
        letters.iter().all(|l| l.ch == ' ' || "авгдежзиклмнопрстухцчшщъыьэюяacegmnopqrsuvwxyz.,-:;".contains(l.ch));
    let size = ((low + 1 - top) as f32 / if short { 0.47 } else { 0.68 }).clamp(n as f32 * 0.4, n as f32);
    let base = (y0 + low + 1) as f32;

    let width = area.right - area.left;
    let shown: Vec<f32> = letters.iter().filter(|l| l.ch != ' ').map(|l| l.at).collect();
    let mut glyphs: Vec<Glyph> = Vec::new();
    let mut gap = true;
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
        let (from, to) = ((from..to).find(full).unwrap_or(from), (from..to).rfind(full).map_or(to, |c| c + 1));
        let (mut left, right) = ((x0 + from) as f32 / SCALE, (x0 + to) as f32 / SCALE);
        // `layout` judges spaces by position on the sheet, so positions are adjusted to the decision already made.
        if let Some(last) = glyphs.last_mut() {
            let (middle, half) = (last.right.midpoint(left), if gap { 0.12 * size / SCALE } else { 0.0 });
            last.right = if gap { last.right.min(middle - half) } else { middle };
            left = if gap { left.max(middle + half) } else { middle };
        }
        glyphs.push(Glyph {
            ch: letter.ch,
            left,
            right: right.max(left),
            base: base / SCALE,
            size: 0.0,
            bold: false,
            italic: false,
            font: "Times New Roman",
            gap: std::mem::take(&mut gap),
        });
    }
    one_alphabet(&mut glyphs);
    Row { glyphs, size: size / SCALE }
}

/// Letter size in a scan is measured with an error: close sizes count as one.
fn even(rows: Vec<Row>) -> Vec<Glyph> {
    let mut sizes: Vec<f32> = rows.iter().flat_map(|r| r.glyphs.iter().map(|_| r.size)).collect();
    sizes.sort_by(f32::total_cmp);
    let usual = sizes.get(sizes.len() / 2).copied().unwrap_or(11.0);
    let mut out = Vec::new();
    for row in rows {
        let k = row.size / usual;
        let size = if (0.75..1.3).contains(&k) { usual } else { row.size };
        // Half a point is the usual step in Word.
        let size = (size * 2.0).round() / 2.0;
        out.extend(row.glyphs.into_iter().map(|g| Glyph { size, ..g }));
    }
    out
}

const TWINS: [(&str, &str); 2] = [("АВЕКМНОРСТУХІЈЅаеорсухіјѕ", "ABEKMHOPCTYXIJSaeopcyxijs"), ("Ёёї", "Ëëï")];

fn twin(ch: char, to_latin: bool) -> Option<char> {
    TWINS.iter().find_map(|(cyr, lat)| {
        let (from, to) = if to_latin { (cyr, lat) } else { (lat, cyr) };
        from.chars().position(|c| c == ch).and_then(|i| to.chars().nth(i))
    })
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
        let to_latin = match (own_cyrillic, own_latin) {
            _ if account => Some(true),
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

    fn fixed(word: &str) -> String {
        let mut glyphs: Vec<Glyph> = word
            .chars()
            .map(|ch| Glyph {
                ch,
                left: 0.0,
                right: 1.0,
                base: 1.0,
                size: 1.0,
                bold: false,
                italic: false,
                font: "",
                gap: false,
            })
            .collect();
        one_alphabet(&mut glyphs);
        glyphs.iter().map(|g| g.ch).collect()
    }

    #[test]
    fn a_word_has_one_alphabet() {
        assert_eq!(fixed("M\u{418}\u{41D}C\u{41A}"), "МИНСК");
        assert_eq!(fixed("L\u{43E}renz\u{43E}"), "Lorenzo");
        assert_eq!(fixed("Стankevич"), "Станкевич");
        assert_eq!((fixed("000«Вереск»"), fixed("100000,50")), ("ООО«Вереск»".into(), "100000,50".into()));
        // An account number read as Cyrillic.
        assert_eq!(fixed("\u{412}Y86\u{410}\u{41A}\u{412}\u{412}30120000751930000000"), "BY86AKBB30120000751930000000");
        assert_eq!(fixed("АКВВВУ2Х"), "AKBBBY2X");
        assert_eq!(fixed("МР2847561"), "МР2847561");
        for (cyr, lat) in TWINS {
            assert_eq!(cyr.chars().count(), lat.chars().count());
        }
    }

    #[test]
    fn an_account_checks_itself() {
        let check = |s: &str| is_account(&s.chars().map(|ch| Letter { ch, at: 0.0 }).collect::<Vec<_>>());
        assert!(check("GB29NWBK60161331926819"));
        assert!(!check("GB29NWBK6016131926819") && !check("GB29NWBK60161331926818") && !check("МР2847561"));
    }

    #[test]
    fn rulings_are_found_and_erased() {
        let mut p = Picture::blank(400, 300);
        let mut line = |xs: std::ops::Range<usize>, ys: std::ops::Range<usize>| {
            for y in ys {
                xs.clone().for_each(|x| p.data[(y * 400 + x) * 3..][..3].fill(0));
            }
        };
        line(50..350, 50..52);
        line(50..350, 150..152);
        line(50..52, 50..152);
        line(348..350, 50..152);
        // The letter «П»: too small for a line.
        line(100..104, 80..110);
        let found = rulings(&mut p);
        assert_eq!(found.iter().filter(|r| r.top == r.bottom).count(), 2);
        assert_eq!(found.iter().filter(|r| r.left == r.right).count(), 2);
        assert!(p.grey(200, 51) == 255 && p.grey(102, 90) == 0);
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
