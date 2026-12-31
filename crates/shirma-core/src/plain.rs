//! The text form of a document: running paragraphs, headings and real tables, a few sizes, and no picture. What is not
//! text is said in words at its place, see `named`. It is made of the same blocks as the full copy, so changing the
//! form needs no new reading.

use crate::blocks::{
    Align, Block, Cell, Content, Edge, Para, Picture, Pitch, Place, Run, Shows, Style, Tab, TabKind, Table, spot,
};
use crate::kinds;
use crate::lang::Lang;
use crate::named;
use crate::ocr::SCALE;
use crate::pdf::{Page, Quality, Rect};
use crate::scan_page::{GUESS, HAND, UNREAD};
use crate::twice;
use crate::vault::{Left, LeftOut};
use regex::Regex;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

mod flow;
mod squares;

/// What is the same for the whole document.
pub(crate) struct Plain {
    lang: Lang,
    /// The usual size of the letters.
    body: f32,
    left_out: RefCell<Vec<LeftOut>>,
    /// Of papers that say the same in two languages only this text is taken.
    only: Option<Lang>,
    /// The languages of such papers, and how much of each text was not read.
    twins: RefCell<Vec<([Lang; 2], [usize; 2])>>,
    /// Pages of two halves of which one is left.
    halved: RefCell<Vec<usize>>,
    /// The first rows of the pages so far, with the number of their page.
    heads: RefCell<Vec<(usize, String)>>,
    /// Pages that are a form of labels with a value below each, as a passport.
    labelled: RefCell<Vec<usize>>,
}

/// The letters of the document, as translators hand it in.
const FONT: &str = "Times New Roman";
const TEXT: f32 = 12.0;
const TITLE: f32 = 14.0;

/// Margins that every printer can print and that leave a quiet page: from 1 to 3 cm.
const MARGIN: (f32, f32) = (28.0, 85.0);

impl Plain {
    pub(crate) fn of(pages: &[Page], only: Option<Lang>) -> Self {
        let mut text = String::new();
        let mut sizes: BTreeMap<i32, usize> = BTreeMap::new();
        let mut note = |own: &str, size: f32| {
            let n = own.chars().filter(|c| c.is_alphanumeric()).count();
            *sizes.entry(size.round() as i32).or_default() += n;
        };
        for page in pages {
            if let Some((blocks, _)) = page.unstamped.as_ref().or(page.blocks.as_ref()) {
                each_run(blocks, &mut |r| {
                    note(&r.text, r.style.size);
                    text.extend([r.text.as_str(), " "]);
                });
                continue;
            }
            let mut last = 0.0;
            for g in &page.glyphs {
                if g.gap || (g.base - last).abs() > 0.5 * g.size {
                    text.push(' ');
                }
                last = g.base;
                text.push(g.ch);
                note(g.ch.encode_utf8(&mut [0; 4]), g.size);
            }
        }
        let body = sizes.iter().max_by_key(|s| s.1).map_or(11, |s| *s.0).clamp(9, 14);
        let lang = only.unwrap_or_else(|| twice::main_language(&text));
        Self {
            lang,
            body: body as f32,
            left_out: RefCell::default(),
            only,
            twins: RefCell::default(),
            halved: RefCell::default(),
            heads: RefCell::default(),
            labelled: RefCell::default(),
        }
    }

    /// The two languages the paper says the same in, and the one that was read better: Russian when they are equal.
    pub(crate) fn languages(&self) -> Option<([Lang; 2], Lang)> {
        let twins = self.twins.borrow();
        let langs = twins.first()?.0;
        let mut faults = [0; 2];
        for (own, n) in twins.iter() {
            for (l, n) in own.iter().zip(n) {
                if let Some(i) = langs.iter().position(|o| o == l) {
                    faults[i] += n;
                }
            }
        }
        let better = if faults[0].abs_diff(faults[1]) > 6 {
            langs[usize::from(faults[1] < faults[0])]
        } else if langs.contains(&Lang::Ru) {
            Lang::Ru
        } else {
            langs[usize::from(faults[1] < faults[0])]
        };
        Some((langs, better))
    }

    /// The sheet for the text of this page: one half of a lying sheet is an upright page.
    pub(crate) fn sheet(&self, number: usize, size: (f32, f32)) -> (f32, f32) {
        if size.0 > size.1 && self.halved.borrow().contains(&number) { (size.1, size.0) } else { size }
    }

    pub(crate) fn left_out(self) -> Vec<LeftOut> {
        self.left_out.into_inner()
    }

    /// `number`: of the page, from 0; `page` itself is asked only for its size and how it was read.
    pub(crate) fn page(&self, blocks: Vec<Block>, page: &Page, number: usize) -> Vec<Block> {
        let hard = crate::pdf::is_hard(page.loose.iter().map(|l| l.angle));
        let blocks = squares::lines(if hard { squares::without_codes(blocks) } else { blocks });
        let sheet = (page.width, page.height);
        let mut waiting = Vec::new();
        let mut aside = Vec::new();
        let mut rest = Vec::new();
        let mut written = 0;
        for b in blocks {
            match b {
                Block::Picture(p) if matches!(p.place, Place::OnPage { .. }) => waiting.push(p),
                Block::Table(t) if t.on_page.is_some() => {
                    aside.extend(t.rows.into_iter().flatten().flat_map(|c| c.blocks))
                }
                Block::Frame(f) => aside.extend(f.blocks),
                other => rest.push(other),
            }
        }
        rest = self.one_text(rest, &mut waiting, page, number);
        each_run(&rest, &mut |r| written += r.text.trim().len());
        rest.extend(aside);
        // The upper edge of a stamp looks like a short line.
        let rings: Vec<[i16; 4]> = waiting.iter().filter_map(|p| p.what.stamp).collect();
        rest.retain(|b| {
            let Block::Para(p) = b else { return true };
            let edge = |at: [i16; 4], r: &[i16; 4]| {
                at[0] >= r[0] - 5 && at[2] <= r[2] + 5 && at[3] >= r[1] - 5 && at[1] <= r[3] + 5
            };
            has_text(b) || !p.origin.at.is_some_and(|at| rings.iter().any(|r| edge(at, r)))
        });
        for p in &mut waiting {
            self.name_stamp(p, &mut rest);
        }
        let scene = Scene { sheet, number, written, moved: page.moved };
        let mut near = Vec::new();
        texts(&rest, &mut near);
        let mut labels: Vec<Label> = waiting.iter().flat_map(|p| self.labels(p, &scene)).collect();
        let mut more: Vec<[i16; 4]> = Vec::new();
        for l in &mut labels {
            if let Some(name) = after_post(l, &near) {
                more.extend(name);
                l.kind = Shows::Signature;
                l.said = named::label(l.kind, self.lang).unwrap_or_default();
            } else if is_signature(l, &near) {
                more.extend(name_behind(l, &near));
                l.kind = Shows::Signature;
                l.said = named::label(l.kind, self.lang).unwrap_or_default();
            }
        }
        // In a scan the reader has looked under the stamps itself.
        let own = |p: &&Picture| page.quality != Quality::Seen || p.what.stamp.is_none();
        let rows: Vec<Label> =
            waiting.iter().filter(own).flat_map(|p| self.each_row(p, &scene, &near, &labels)).collect();
        labels.extend(rows);
        self.to_its_row(&mut labels, &near);
        let rings = waiting.iter().filter_map(|p| match p.place {
            Place::OnPage { left, top, .. } => scene.shown(p, (left, top)).stamp,
            Place::Inline { .. } => None,
        });
        more.extend(rings.flat_map(|r| covered(&r, &near, &labels)));
        if let Some(said) = named::label(Shows::Unread, self.lang) {
            let unread = |at| Label { kind: Shows::Unread, at, said: said.clone(), doubt: true, middle: false };
            labels.extend(more.into_iter().map(unread));
        }
        one_signature(&mut labels);
        // The upper strokes of a signature reach into the row above, and there they look like a word.
        let signs: Vec<[i16; 4]> = labels.iter().filter(|l| l.kind == Shows::Signature).map(|l| l.at).collect();
        let stroke = |u: &[i16; 4]| {
            let over = |s: &[i16; 4]| u[0] >= s[0] - 6 && u[2] <= s[2] + 6 && u[1] < s[1] && s[1] - u[3] < 6;
            signs.iter().any(over)
        };
        labels.retain(|l| l.kind != Shows::Unread || !stroke(&l.at));
        one_picture(&mut labels);
        // What stands in a row of writing and is no higher than it is writing.
        for l in labels.iter_mut().filter(|l| l.kind == Shows::Picture) {
            let high = f32::from(l.at[3] - l.at[1]);
            let beside = |p: &&Para| {
                p.origin.at.is_some_and(|at| level(&at, &l.at) && l.at[0] - at[2] < 40 && at[0] - l.at[2] < 40)
            };
            let mut row = near.iter().filter(|p| beside(p)).peekable();
            if high >= 2.6 * self.body || row.peek().is_none() {
                continue;
            }
            // «Подпись владельца», "Director": what is drawn there is a signature.
            let signed = row.any(|p| SIGNING_WORDS.is_match(&text_of(p)));
            let kind = if signed { Shows::Signature } else { Shows::Hand };
            if let Some(said) = named::label(kind, self.lang) {
                (l.kind, l.said, l.doubt) = (kind, said, true);
            }
        }
        // As low as print, wider than high and level with a row: the label of a field, or the end of a row, that a stamp
        // hid from the reader.
        for l in labels.iter_mut().filter(|l| l.kind == Shows::Picture) {
            let beside = |p: &&Para| p.origin.at.is_some_and(|at| level(&at, &l.at));
            let (wide, high) = (f32::from(l.at[2] - l.at[0]), f32::from(l.at[3] - l.at[1]));
            if high < 1.2 * self.body
                && wide > 1.2 * high
                && near.iter().any(beside)
                && let Some(said) = named::label(Shows::Unread, self.lang)
            {
                (l.kind, l.said, l.doubt) = (Shows::Unread, said, true);
            }
        }
        let mut out = self.opened(rest, &mut labels, &scene);
        labels.sort_by_key(|l| (l.at[1], l.at[0]));
        for l in labels {
            put(&mut out, l);
        }
        if let Some(lang) = self.only {
            crate::blocks::each_paragraph(&mut out, &mut |p| one_of_pair(p, lang));
        }
        self.say(&mut out);
        centred(&mut out);
        if self.halved.borrow().contains(&number) {
            // What both halves share stood in the middle of the wide sheet.
            for b in &mut out {
                if let Block::Para(p) = b
                    && p.left > 0.2 * sheet.0
                {
                    (p.left, p.first) = (0.0, 0.0);
                }
            }
        }
        let mut gone = Vec::new();
        without_number(&mut out, page.height, number, &mut gone);
        self.without_head(&mut out, page.height, number, &mut gone);
        let labels = self.labelled.borrow().contains(&number);
        out = flow::run(out, page.quality == Quality::Seen, labels, &mut gone);
        self.left_out.borrow_mut().extend(gone.into_iter().map(|at| LeftOut {
            kind: Left::Caption,
            page: number + 1,
            place: (!page.moved).then(|| share(at, sheet)),
        }));
        let wide = self.sheet(number, sheet).0;
        out.iter_mut().for_each(|b| self.calm(b, false, wide));
        // Word keeps no distance under a table.
        for i in 1..out.len() {
            if matches!(out[i - 1], Block::Table(_))
                && let Block::Para(p) = &mut out[i]
            {
                p.before = 6.0;
            }
        }
        out
    }

    /// The row at the head of every page of a letter or a report is said once, on its first page.
    fn without_head(&self, blocks: &mut Vec<Block>, high: f32, number: usize, gone: &mut Vec<[i16; 4]>) {
        let mut heads = self.heads.borrow_mut();
        let mut new = Vec::new();
        blocks.retain(|b| {
            let Block::Para(p) = b else { return true };
            let Some(at) = p.origin.at.filter(|a| f32::from(a[3]) < 0.1 * high) else { return true };
            let text: String = text_of(p).chars().filter(|c| c.is_alphanumeric()).collect();
            if text.chars().count() < 10 {
                return true;
            }
            if heads.iter().any(|(page, own)| *page < number && *own == text) {
                gone.push(at);
                return false;
            }
            new.push((number, text));
            true
        });
        heads.append(&mut new);
    }

    /// The marks that stand in the rows for words that were not read, see `scan_page::for_text`.
    fn say(&self, blocks: &mut [Block]) {
        crate::blocks::each_paragraph(blocks, &mut |p| {
            for r in &mut p.runs {
                if r.text.contains(GUESS) {
                    r.text.retain(|c| c != GUESS);
                    p.origin.doubt = true;
                }
                // «.М. Name»: a stamp has taken the first initial.
                if HEADLESS.is_match(&r.text) {
                    r.text = HEADLESS.replace_all(&r.text, format!("$1{UNREAD}$2")).into_owned();
                }
                if !r.text.contains([HAND, UNREAD]) {
                    continue;
                }
                let mut text = String::new();
                let mut last = None;
                for c in r.text.chars() {
                    let kind = match c {
                        HAND => Some(Shows::Hand),
                        UNREAD => Some(Shows::Unread),
                        _ => None,
                    };
                    match kind.and_then(|k| named::label(k, self.lang)) {
                        Some(_) if last == Some(c) => {}
                        Some(said) => {
                            if text.ends_with(|c: char| c.is_alphanumeric() || c == ']') {
                                text.push(' ');
                            }
                            text.push_str(&said);
                        }
                        None => {
                            if last.is_some_and(|l| l == HAND || l == UNREAD) && c.is_alphanumeric() {
                                text.push(' ');
                            }
                            text.push(c);
                        }
                    }
                    last = Some(c);
                }
                r.text = text;
                p.origin.doubt = true;
            }
        });
    }

    /// Finds what the page says in two languages, and leaves one of them when it is known which.
    fn one_text(&self, blocks: Vec<Block>, waiting: &mut Vec<Picture>, page: &Page, number: usize) -> Vec<Block> {
        let mut gone: Vec<[i16; 4]> = Vec::new();
        let mut out = Vec::new();
        for b in whole_columns(blocks) {
            let halves = if let Block::Table(t) = &b { sides(t) } else { None };
            let twin = halves.as_ref().and_then(|(a, b)| twice::twin(a, b));
            match (halves, twin) {
                (Some((left, right)), Some(twin)) => match self.chosen(&twin, &left, &right) {
                    Some(n) => {
                        if matches!(&b, Block::Table(t) if tall_halves(t, (page.width, page.height))) {
                            self.halved.borrow_mut().push(number);
                        }
                        out.extend(one_of(&twin, [&left, &right], n, &mut gone));
                    }
                    None => out.push(b),
                },
                _ => out.push(b),
            }
        }
        // One text under the other, or paragraph by paragraph.
        let mut own: [Vec<usize>; 2] = Default::default();
        let mut langs: Vec<Lang> = Vec::new();
        let mut last = None;
        let tongues: Vec<Option<Lang>> = out.iter().map(|b| twice::tongue(&twice::text(b))).collect();
        let many = |l: Lang| tongues.iter().filter(|t| **t == Some(l)).count();
        let slavic = if many(Lang::Be) >= many(Lang::Uk) { Lang::Be } else { Lang::Uk };
        for (i, own_tongue) in tongues.iter().enumerate() {
            // Short Belarusian and Ukrainian lines are taken for each other.
            let l = own_tongue.map(|l| if matches!(l, Lang::Be | Lang::Uk) { slavic } else { l });
            if let Some(l) = l {
                last = langs.iter().position(|o| *o == l);
                if last.is_none() {
                    langs.push(l);
                    last = Some(langs.len() - 1);
                }
            }
            if let Some(list) = last.and_then(|l| own.get_mut(l)) {
                list.push(i);
            }
        }
        if langs.len() == 2 {
            let [a, b] = &own;
            let list = |of: &[usize]| of.iter().map(|i| &out[*i]).collect::<Vec<_>>();
            let (left, right) = (list(a), list(b));
            if let Some(twin) = twice::twin(&left, &right)
                && let Some(n) = self.chosen(&twin, &left, &right)
            {
                let kept = one_of(&twin, [&left, &right], n, &mut gone);
                let first = a.iter().chain(b).min().copied().unwrap_or(0);
                out.truncate(first);
                out.extend(kept);
            }
        }
        self.labels_once(&mut out, page, number);
        if gone.is_empty() {
            return out;
        }
        let inside = |at: &[i16; 4]| {
            let (x, y) = middle(at);
            let within = |g: &[i16; 4]| {
                x > f32::from(g[0]) && x < f32::from(g[2]) && y > f32::from(g[1] - 6) && y < f32::from(g[3] + 6)
            };
            gone.iter().any(within)
        };
        waiting.retain_mut(|p| {
            let Place::OnPage { left, top, .. } = p.place else { return true };
            for list in [&mut p.what.lost, &mut p.what.hand, &mut p.what.beside] {
                list.retain(|at| !inside(at));
            }
            // A signature, or a word that was not read. A larger picture is a picture of the document.
            let small = p.height < 60.0 && p.width < 260.0;
            let at = spot(&Rect { left, top, right: left + p.width, bottom: top + p.height });
            p.what.kind == Shows::Stamp || !(small && inside(&at))
        });
        let (wide, high) = (page.width, page.height);
        let share = |g: &[i16; 4]| {
            let [l, t, r, b] = g.map(f32::from);
            [l / wide, t / high, r / wide, b / high].map(|v| v.clamp(0.0, 1.0))
        };
        let mark = |g| LeftOut { kind: Left::Language, page: number + 1, place: (!page.moved).then(|| share(g)) };
        self.left_out.borrow_mut().extend(gone.iter().map(mark));
        out
    }

    /// «Фамилия / Surname»: a form of labels in two languages, as in a passport. Values stay in both spellings.
    fn labels_once(&self, blocks: &mut Vec<Block>, page: &Page, number: usize) {
        labels_apart(blocks);
        let mut near = Vec::new();
        texts(blocks, &mut near);
        let said: Vec<String> = near.iter().map(|p| text_of(p)).collect();
        let pairs: Vec<(&str, &str)> = said.iter().filter_map(|t| label_pair(t)).collect();
        if pairs.len() < 3 {
            return;
        }
        let whole = |f: fn(&(&str, &str)) -> String| pairs.iter().map(f).collect::<Vec<_>>().join(" ");
        let langs = [twice::main_language(&whole(|p| p.0.into())), Lang::detect(&whole(|p| p.1.into()))];
        if langs[0] == langs[1] {
            return;
        }
        self.twins.borrow_mut().push((langs, [0, 0]));
        self.labelled.borrow_mut().push(number);
        let Some(n) = langs.iter().position(|l| Some(*l) == self.only) else { return };
        let mut gone: Option<[i16; 4]> = None;
        crate::blocks::each_paragraph(blocks, &mut |p| {
            let text = text_of(p);
            let Some((a, b)) = label_pair(&text) else { return };
            let from = text.find(a).unwrap_or(0);
            let end = text.rfind(b).unwrap_or(0) + b.len();
            let own = if n == 0 { a } else { b }.to_string();
            write_over(p, from..end, &own);
            gone = p.origin.at.into_iter().chain(gone).reduce(together);
        });
        let place = gone.filter(|_| !page.moved).map(|g| {
            let [l, t, r, b] = g.map(f32::from);
            [l / page.width, t / page.height, r / page.width, b / page.height].map(|v| v.clamp(0.0, 1.0))
        });
        self.left_out.borrow_mut().push(LeftOut { kind: Left::Language, page: number + 1, place });
    }

    /// Which half stays, as soon as the language is known.
    fn chosen(&self, twin: &twice::Twin, a: &[&Block], b: &[&Block]) -> Option<usize> {
        // What only one text has is missing in the other.
        let alone =
            |n: usize| twin.pairs.iter().filter(|p| if n == 0 { p.0.is_empty() } else { p.1.is_empty() }).count();
        let faults = [a, b].map(|l| l.iter().map(|b| twice::faults(b)).sum::<usize>());
        self.twins.borrow_mut().push((twin.langs, [faults[0] + alone(0), faults[1] + alone(1)]));
        twin.langs.iter().position(|l| Some(*l) == self.only)
    }

    /// A signature as high as two rows belongs to the one where somebody signs.
    fn to_its_row(&self, labels: &mut [Label], near: &[&Para]) {
        let rows = rows(near);
        for l in labels.iter_mut().filter(|l| l.kind == Shows::Signature) {
            if f32::from(l.at[3] - l.at[1]) < 1.7 * self.body {
                continue;
            }
            if let Some(r) = row_of(l, &rows).map(|i| &rows[i]).filter(|r| !r.signs.is_empty()) {
                (l.at[1], l.at[3]) = (r.at[1], r.at[3]);
            }
        }
    }

    /// One drawing may cover several rows: a signature with a date under it, two signatures and a stamp. Each row that has
    /// its ink gets a mark of its own: where one signs a signature, before a date or a number handwriting, else a word that
    /// was not read. Where nobody can tell a signature from the stamp, the paragraph is one to look at.
    fn each_row(&self, p: &Picture, scene: &Scene, near: &[&Para], labels: &[Label]) -> Vec<Label> {
        let Place::OnPage { left, top, .. } = p.place else { return Vec::new() };
        let at = spot(&Rect { left, top, right: left + p.width, bottom: top + p.height });
        let stamp = scene.shown(p, (left, top)).stamp;
        let pen = |l: &Label| l.at == at && matches!(l.kind, Shows::Signature | Shows::Hand);
        if stamp.is_none() && (p.height < 1.7 * self.body || !labels.iter().any(pen)) {
            return Vec::new();
        }
        let Some(dots) = kinds::opened(&p.bytes, p.width, SCALE) else { return Vec::new() };
        let scale = dots.width as f32 / p.width.max(1.0);
        let ring = stamp.map(|ring| {
            let (x, y) = middle(&ring);
            kinds::Ring { x: (x - left) * scale, y: (y - top) * scale, r: f32::from(ring[2] - ring[0]) / 2.0 * scale }
        });
        let rows = rows(near);
        let mut out = Vec::new();
        let answers: Vec<Option<usize>> = labels.iter().map(|l| row_of(l, &rows)).collect();
        for (i, row) in rows.iter().enumerate() {
            let used = |from: f32, to: f32| {
                let over = |l: &Label| f32::from(l.at[0]) < to && f32::from(l.at[2]) > from;
                labels.iter().zip(&answers).any(|(l, own)| *own == Some(i) && over(l))
            };
            let there = |from: f32, to: f32| {
                let place = Rect { left: from - left, top: f32::from(row.at[1]) - top, right: to - left, bottom: 0.0 };
                // The foot of the letters, without what hangs below.
                let bottom = f32::from(row.at[3]) - 0.2 * row.size - top;
                [place.left, place.top, place.right, bottom].map(|v| v * scale)
            };
            let covers = |from: f32, to: f32| from < left + p.width && to > left;
            let level_with = f32::from(row.at[1]) < top + p.height && f32::from(row.at[3]) > top;
            if !level_with {
                continue;
            }
            let mark = |kind: Shows, from: f32, to: f32, doubt: bool| {
                let at = [from as i16 + 2, row.at[1], to as i16 - 2, row.at[3]];
                Some(Label { kind, at, said: named::label(kind, self.lang)?, doubt, middle: false })
            };
            let rooms: Vec<(f32, f32)> = row.signs.iter().copied().filter(|s| covers(s.0, s.1)).collect();
            for &(from, to) in &rooms {
                if used(from, to) {
                    continue;
                }
                let [l, t, r, b] = there(from, to);
                let place = Rect { left: l, top: t, right: r, bottom: b };
                let size = row.size * scale;
                // Ink that only comes down from the row above is not in this one.
                let signed = match &ring {
                    _ if !kinds::written(&dots, &[], &place, size, scale) => kinds::Signed::No,
                    Some(ring) => kinds::signed(&dots, ring, &place, size, scale),
                    None => kinds::Signed::Yes,
                };
                if signed != kinds::Signed::No {
                    out.extend(mark(Shows::Signature, from, to, signed == kinds::Signed::Perhaps));
                }
            }
            if !rooms.is_empty() {
                continue;
            }
            for (from, to) in row.free(left, left + p.width) {
                let [l, t, r, b] = there(from, to);
                let place = Rect { left: l, top: t, right: r, bottom: b };
                if to - from < 1.2 * row.size
                    || used(from, to)
                    || !kinds::written(&dots, ring.as_slice(), &place, row.size * scale, scale)
                {
                    continue;
                }
                let kind = if row.dated { Shows::Hand } else { Shows::Unread };
                out.extend(mark(kind, from, to, true));
                break;
            }
        }
        out
    }

    fn labels(&self, p: &Picture, scene: &Scene) -> Vec<Label> {
        let (left, top) = match p.place {
            Place::OnPage { left, top, .. } => (left, top),
            Place::Inline { left, .. } => (left, 0.0),
        };
        let at = spot(&Rect { left, top, right: left + p.width, bottom: top + p.height });
        let mut what = scene.shown(p, (left, top));
        // Nobody writes a letter as high as four rows: a logo in one colour of ink.
        if what.kind == Shows::Hand && p.height > 4.0 * self.body && p.width < 1.6 * p.height {
            what.kind = Shows::Picture;
        }
        let one = |kind: Shows, at: [i16; 4]| {
            let doubt = matches!(kind, Shows::Hand | Shows::Unread | Shows::Sheet);
            Some(Label { kind, at, said: named::label(kind, self.lang)?, doubt, middle: scene.is_middle(&at) })
        };
        if what.kind == Shows::Stamp && matches!(p.place, Place::OnPage { .. }) {
            let (wide, high) = scene.sheet;
            let [l, t, r, b] = what.stamp.unwrap_or(at).map(f32::from);
            let place = [l / wide, t / high, r / wide, b / high].map(|v| v.clamp(0.0, 1.0));
            let place = (!scene.moved).then_some(place);
            self.left_out.borrow_mut().push(LeftOut { kind: Left::Stamp, page: scene.number + 1, place });
        }
        // The dots are gone with the stamp, but the words under them are missed in the text.
        let lost = what.lost.iter().filter_map(|l| one(Shows::Unread, *l));
        // A line between two columns is no picture, and an arc inside the ring is the stamp itself.
        let real = |l: &&[i16; 4]| {
            let inside = what.stamp.is_some_and(|s| {
                let common = |a: usize, b: usize| f32::from((l[b].min(s[b]) - l[a].max(s[a])).max(0));
                common(0, 2) * common(1, 3) > 0.6 * f32::from(l[2] - l[0]) * f32::from(l[3] - l[1])
            });
            l[2] - l[0] > 4 && l[3] - l[1] > 4 && !inside
        };
        let beside = what.beside.iter().filter(real).filter_map(|l| one(Shows::Picture, *l));
        let hand = what.hand.iter().filter_map(|l| one(Shows::Hand, *l));
        lost.chain(hand).chain(beside).chain(one(what.kind, at)).collect()
    }

    /// Layout that only set things side by side goes; tables stay.
    fn opened(&self, blocks: Vec<Block>, labels: &mut Vec<Label>, scene: &Scene) -> Vec<Block> {
        let mut out = Vec::new();
        let mut blocks = whole_columns(blocks);
        head_rows(&mut blocks);
        for b in blocks {
            match b {
                Block::Para(p) => out.extend(field(p).map(Block::Para)),
                Block::Picture(p) => {
                    for l in self.labels(&p, scene) {
                        let align = if let Place::Inline { align, .. } = p.place { align } else { Align::Left };
                        let mut para = l.para();
                        (para.align, para.origin.at) = (align, None);
                        out.push(Block::Para(para));
                    }
                }
                Block::Table(t) => self.table(t, labels, scene, &mut out),
                Block::Frame(f) => out.extend(self.opened(f.blocks, labels, scene)),
            }
        }
        out
    }

    fn table(&self, mut t: Table, labels: &mut Vec<Label>, scene: &Scene, out: &mut Vec<Block>) {
        guess_place(&mut t);
        if self.is_name_stamp(&t, scene) {
            return;
        }
        self.by_columns(&mut t, labels, scene);
        // Two pages on one sheet are read one after the other, on upright sheets.
        if tall_halves(&t, scene.sheet) {
            self.halved.borrow_mut().push(scene.number);
            let whole: f32 = t.widths.iter().sum();
            t.widths.resize(2, whole / 2.0);
            t.heights = vec![scene.sheet.1];
            t.at = t.at.map(|a| [a[0], 0.0]);
            labels.retain(|l| !into_cell(&mut t, l));
            out.extend(t.rows.into_iter().flatten().flat_map(|c| self.opened(c.blocks, &mut Vec::new(), scene)));
            return;
        }
        // A frame around the text is no table, however many rules it has: two rows need two cells with words.
        let words = |c: &Cell| c.blocks.iter().any(|b| twice::text(b).contains(char::is_alphanumeric));
        let full = t.rows.iter().filter(|r| r.iter().filter(|c| words(c)).count() > 1).count();
        let long = |c: &Cell| c.blocks.len() > 3;
        let data = full > 1 || full == 1 && !t.rows.iter().flatten().any(long);
        if data {
            labels.retain(|l| !into_cell(&mut t, l));
        }
        let filled = |c: &Cell| c.blocks.iter().any(has_text);
        let columns = {
            let mut used = vec![false; t.widths.len()];
            for row in &t.rows {
                let mut at = 0;
                for c in row {
                    if let Some(u) = used.get_mut(at) {
                        *u |= filled(c);
                    }
                    at += c.span.max(1);
                }
            }
            used.iter().filter(|u| **u).count()
        };
        let ruled = t.rows.iter().flatten().any(|c| c.borders.iter().any(Option::is_some));
        let real = t.widths.len() > 1 && if ruled { data && columns > 1 } else { t.rows.len() > 1 && columns > 1 };
        if real {
            self.signed_column(&mut t);
            for c in t.rows.iter_mut().flatten() {
                c.blocks = self.opened(std::mem::take(&mut c.blocks), &mut Vec::new(), scene);
                c.shade = None;
                for e in c.borders.iter_mut().flatten() {
                    *e = Edge::THIN;
                }
            }
            t.heights.clear();
            out.push(Block::Table(t));
            return;
        }
        for row in t.rows {
            let mut from = 0.0;
            let mut at = 0;
            let mut parts: Vec<(f32, Vec<Block>)> = Vec::new();
            for c in row {
                let span = c.span.max(1);
                let own = self.opened(c.blocks, &mut Vec::new(), scene);
                if !own.is_empty() {
                    parts.push((from, own));
                }
                from += t.widths.iter().skip(at).take(span).sum::<f32>();
                at += span;
            }
            match one_line(&parts, from) {
                Some(line) => out.push(Block::Para(line)),
                None => {
                    addressee(&mut parts);
                    parts.into_iter().for_each(|(_, mut blocks)| out.append(&mut blocks));
                }
            }
        }
    }

    /// «Роспись мастера»: whatever ink stands under such a head is a signature.
    fn signed_column(&self, t: &mut Table) {
        let Some(said) = named::label(Shows::Signature, self.lang) else { return };
        let mut columns: Vec<usize> = Vec::new();
        for row in &mut t.rows {
            let mut at = 0;
            for c in row {
                let here = at;
                at += c.span.max(1);
                let text: String = c.blocks.iter().map(twice::text).collect();
                if SIGNED_HEAD.is_match(&text) && text.chars().count() < 40 {
                    columns.push(here);
                    continue;
                }
                if !columns.contains(&here) {
                    continue;
                }
                for b in &mut c.blocks {
                    match b {
                        Block::Picture(p) if matches!(p.what.kind, Shows::Picture | Shows::Hand | Shows::Unread) => {
                            p.what = Content { kind: Shows::Signature, ..Content::default() };
                        }
                        Block::Para(p) => {
                            let all = text_of(p);
                            let ink = all.contains([HAND, UNREAD]) && !all.contains(char::is_alphanumeric);
                            if let (true, Some(mut r)) = (ink, p.runs.first().cloned()) {
                                r.text.clone_from(&said);
                                p.runs = vec![r];
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    /// The same stamp where its frame was seen as a drawing and its letters were read as rows of the page.
    fn name_stamp(&self, p: &mut Picture, rest: &mut Vec<Block>) {
        let Place::OnPage { left, top, .. } = p.place else { return };
        let drawn = matches!(p.what.kind, Shows::Picture | Shows::Hand | Shows::Unread);
        if !drawn || !(60.0..180.0).contains(&p.width) || !(15.0..70.0).contains(&p.height) {
            return;
        }
        let inside = |b: &Block| {
            let Block::Para(o) = b else { return false };
            let Some(at) = o.origin.at.map(|a| a.map(f32::from)) else { return false };
            let text = text_of(o);
            at[0] > left - 2.0
                && at[2] < left + p.width + 2.0
                && at[1] > top - 2.0
                && at[3] < top + p.height + 2.0
                && o.runs.iter().all(|r| r.style.size < 0.8 * self.body)
                && text.contains(char::is_uppercase)
                && !text.contains(char::is_lowercase)
        };
        if rest.iter().filter(|b| inside(b)).count() > 1 {
            rest.retain(|b| !inside(b));
            p.what = Content { kind: Shows::Stamp, ..Content::default() };
        }
    }

    /// A small box with small capitals is the stamp of a doctor or of an office: its letters stay out of the text.
    fn is_name_stamp(&self, t: &Table, scene: &Scene) -> bool {
        let [row] = &t.rows[..] else { return false };
        let ([cell], Some([left, top])) = (&row[..], t.at) else { return false };
        let (wide, high) = (t.widths.iter().sum::<f32>(), t.heights.iter().sum::<f32>());
        let ruled = cell.borders.iter().all(Option::is_some);
        let mut paras = Vec::new();
        texts(&cell.blocks, &mut paras);
        let text: String = paras.iter().map(|p| text_of(p)).collect();
        let small = paras.iter().flat_map(|p| &p.runs).all(|r| r.style.size < 0.8 * self.body);
        let capitals = !text.contains(char::is_lowercase) && text.chars().filter(|c| c.is_uppercase()).count() > 4;
        if !ruled || !(40.0..180.0).contains(&wide) || high > 70.0 || !small || !capitals {
            return false;
        }
        let (all, tall) = scene.sheet;
        let place = [left / all, top / tall, (left + wide) / all, (top + high) / tall].map(|v| v.clamp(0.0, 1.0));
        let place = (!scene.moved).then_some(place);
        self.left_out.borrow_mut().push(LeftOut { kind: Left::Stamp, page: scene.number + 1, place });
        true
    }

    /// What stands beside a row of the left column belongs to it and not to the right one.
    fn by_columns(&self, t: &mut Table, labels: &mut Vec<Label>, scene: &Scene) {
        let ruled = t.rows.iter().flatten().any(|c| c.borders.iter().any(Option::is_some));
        let [row] = &mut t.rows[..] else { return };
        let whole = |c: &Cell| c.blocks.iter().filter_map(place).reduce(together);
        let places: Vec<Option<[i16; 4]>> = row.iter().map(whole).collect();
        if ruled || row.len() < 2 || places.iter().any(Option::is_none) {
            return;
        }
        let places: Vec<[i16; 4]> = places.into_iter().flatten().collect();
        for (i, c) in row.iter_mut().enumerate() {
            let left = if i == 0 { 0 } else { places[i - 1][2].midpoint(places[i][0]) };
            let right = places.get(i + 1).map_or(i16::MAX, |n| places[i][2].midpoint(n[0]));
            let (top, bottom) = (places[i][1] - 4, places[i][3] + 4);
            let own = |l: &mut Label| {
                let (x, y) = middle(&l.at);
                x > f32::from(left) && x <= f32::from(right) && y > f32::from(top) && y < f32::from(bottom)
            };
            let mut own: Vec<Label> = labels.extract_if(.., own).collect();
            if own.is_empty() {
                continue;
            }
            c.blocks = self.opened(std::mem::take(&mut c.blocks), &mut own, scene);
            own.sort_by_key(|l| (l.at[1], l.at[0]));
            own.iter().for_each(|l| put_in(&mut c.blocks, l));
        }
    }

    /// `cell`: in a table, where rows stand closer.
    fn calm(&self, b: &mut Block, cell: bool, wide: f32) {
        match b {
            Block::Para(p) => self.calm_para(p, cell),
            Block::Table(t) => {
                for c in t.rows.iter_mut().flatten() {
                    c.blocks.iter_mut().for_each(|b| self.calm(b, true, wide));
                }
                // A table takes the width of the text: larger letters need it.
                t.left = 0.0;
                t.pad = t.pad.map(|p| p.clamp(2.0, 6.0));
                let all: f32 = t.widths.iter().sum();
                let room = wide - 2.0 * MARGIN.1;
                if all > 1.0 {
                    let k = (room / all).min(1.3).min((wide - 2.0 * MARGIN.0) / all);
                    t.widths
                        .iter_mut()
                        .for_each(|w| *w *= if all > room { ((wide - 2.0 * MARGIN.0) / all).min(1.0) } else { k });
                }
            }
            Block::Picture(_) => {}
            Block::Frame(f) => f.blocks.iter_mut().for_each(|b| self.calm(b, cell, wide)),
        }
    }

    /// One font and one size; a title is a little larger, and both a title and a heading are bold in the middle.
    fn calm_para(&self, p: &mut Para, cell: bool) {
        let mut sizes: Vec<(f32, usize)> = p.runs.iter().map(|r| (r.style.size, r.text.trim().len())).collect();
        sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let all: usize = sizes.iter().map(|s| s.1).sum();
        let mut sum = 0;
        let own = sizes.iter().find(|s| {
            sum += s.1;
            sum * 2 >= all
        });
        let middle = p.align == Align::Center && !cell;
        let title = middle && own.is_some_and(|s| s.0 > 1.25 * self.body);
        let mut runs: Vec<Run> = Vec::new();
        for r in std::mem::take(&mut p.runs) {
            let s = r.style;
            let style = Style {
                size: if title { TITLE } else { TEXT },
                bold: s.bold || title,
                italic: s.italic,
                underline: s.underline,
                strike: s.strike,
                raise: s.raise,
                font: FONT,
                ..Style::default()
            };
            match runs.last_mut() {
                Some(last) if last.style == style => last.text.push_str(&r.text),
                _ => runs.push(Run { text: r.text, style }),
            }
        }
        whole_words(&mut runs);
        // «строка1173»: what was written in a field stands close to the word before it.
        for r in &mut runs {
            if CLOSE.is_match(&r.text) {
                r.text = CLOSE.replace_all(&r.text, "$1 $2").into_owned();
            }
            if SPLIT_OR.is_match(&r.text) {
                r.text = SPLIT_OR.replace_all(&r.text, "${1}или$2").into_owned();
            }
        }
        p.runs = runs;
        p.pitch = Pitch::Font;
        (p.before, p.after, p.right) = (0.0, if cell { 1.0 } else { 6.0 }, 0.0);
        (p.shade, p.rule_above, p.rule_below) = (None, None, None);
        (p.left, p.first) = (0.0, 0.0);
    }

    /// The page around the text: left, right, top, bottom.
    pub(crate) fn margins(m: [f32; 4]) -> [f32; 4] {
        // Another program may set a line a little wider, and its last word would stand alone.
        let m = [m[0], m[1] - 6.0, m[2], m[3]];
        m.map(|v| v.clamp(MARGIN.0, MARGIN.1))
    }
}

/// What is known about the page when a picture on it gets its name.
struct Scene {
    sheet: (f32, f32),
    number: usize,
    moved: bool,
    /// Letters on the page.
    written: usize,
}

impl Scene {
    fn is_middle(&self, r: &[i16; 4]) -> bool {
        let wide = f32::from(r[2] - r[0]);
        (middle(r).0 - self.sheet.0 / 2.0).abs() < 0.04 * self.sheet.0 && wide < 0.6 * self.sheet.0
    }

    fn shown(&self, p: &Picture, (left, top): (f32, f32)) -> Content {
        let (wide, high) = self.sheet;
        // A ground under the text.
        let ground = p.width * p.height > 0.55 * wide * high && matches!(p.place, Place::OnPage { .. });
        if ground && self.written > 100 {
            return Content { kind: Shows::Decoration, ..Content::default() };
        }
        let mut what = p.what.clone();
        // The dots are looked at here only when the reading has not said it already.
        if what != Content::default() || p.bytes.is_empty() {
            return what;
        }
        let Some(dots) = kinds::opened(&p.bytes, p.width, SCALE) else { return what };
        let scale = dots.width as f32 / p.width.max(1.0);
        what.kind = kinds::of(&dots, (p.width, p.height));
        if what.kind == Shows::Picture
            && let Some((ring, beside)) = kinds::stamp(&dots, (p.width, p.height), scale)
        {
            let on_page = |r: &Rect| {
                spot(&Rect {
                    left: left + r.left / scale,
                    top: top + r.top / scale,
                    right: left + r.right / scale,
                    bottom: top + r.bottom / scale,
                })
            };
            let beside = beside.iter().map(on_page).collect();
            what = Content { kind: Shows::Stamp, stamp: Some(on_page(&ring)), beside, ..Content::default() };
        }
        what
    }
}

/// A thing said in words, not yet at its place.
struct Label {
    kind: Shows,
    at: [i16; 4],
    said: String,
    doubt: bool,
    middle: bool,
}

impl Label {
    fn para(&self) -> Para {
        let runs = vec![Run { text: self.said.clone(), style: Style::default() }];
        let mut p = Para { runs, align: if self.middle { Align::Center } else { Align::Left }, ..Para::default() };
        (p.origin.at, p.origin.doubt) = (Some(self.at), self.doubt);
        p
    }
}

fn each_run(blocks: &[Block], act: &mut impl FnMut(&Run)) {
    for b in blocks {
        match b {
            Block::Para(p) => p.runs.iter().for_each(&mut *act),
            Block::Table(t) => t.rows.iter().flatten().for_each(|c| each_run(&c.blocks, act)),
            Block::Picture(_) => {}
            Block::Frame(f) => each_run(&f.blocks, act),
        }
    }
}

fn text_of(p: &Para) -> String {
    p.runs.iter().map(|r| r.text.as_str()).collect()
}

pub(crate) fn texts<'a>(blocks: &'a [Block], out: &mut Vec<&'a Para>) {
    for b in blocks {
        match b {
            Block::Para(p) => out.push(p),
            Block::Table(t) => t.rows.iter().flatten().for_each(|c| texts(&c.blocks, out)),
            Block::Picture(_) => {}
            Block::Frame(f) => texts(&f.blocks, out),
        }
    }
}

/// A name with initials, as it stands after a signature.
static NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\p{Lu}\.\s?(?:\p{Lu}\.)?\s?\p{Lu}[\p{L}'’-]+|\p{Lu}[\p{Ll}'’-]+\s\p{Lu}\.\s?\p{Lu}\.")
        .expect("a fixed pattern")
});
static HEADLESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(^|\s)(\.\s?\p{Lu}\.?\s?\p{Lu}\p{Ll})").expect("a fixed pattern"));
static SIGNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[(подпіс|подпись|підпис|signature|firma)\]$").expect("a fixed pattern"));
static SPLIT_OR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|\s)и ли(\s|$)").expect("a fixed pattern"));
static CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{Ll}{4})(\d{2})").expect("a fixed pattern"));
static CAPTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\W*(подпис|підпис|подпіс|signature|firma|podpis)").expect("a fixed pattern"));

/// The head of a column to sign in.
static SIGNED_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\W*(роспис|розпис|подпис|підпис|подпіс|signature|firma)").expect("a fixed pattern")
});

/// «Ufficiale Dott.ssa Elena Rossi»: a row that ends with a name in full.
static FULL_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\p{Lu}\p{Ll}+\s\p{Lu}\p{Ll}+$").expect("a fixed pattern"));

/// Words near a line that is there to be signed on, without a post or initials.
static SIGNING_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bsigned\b|signature|подпис|підпис|подпіс|\bfirma|\bdirector\b").expect("a fixed pattern")
});

/// A post, as it stands before a signature.
static POST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\W*(?:[\p{L}.-]+\s){0,2}(секретар|директор|дырэктар|начальник|начальнік|судья|суддя|суддзя|инспектор|інспектар|інспектор|нотари|натары|нотар|руковод|кіраўн|керівник|заместител|намесн|заступник|бухгалтер|мастер|майстар|экзаменатор|врач|урач|лікар|ректор|рэктар|декан|дэкан|председател|старшын|голова|director|manager|secretary|judge|notary|chair|direttore|segretario|giudice|notaio|sindaco)",
    )
    .expect("a fixed pattern")
});

/// Would a signature stand between these words of a row?
pub(crate) fn may_sign(before: &str, after: &str) -> bool {
    let named = NAME.find(after).is_some_and(|m| after[..m.start()].split_whitespace().count() < 3);
    named || after.trim().is_empty() && POST.is_match(before)
}

/// A place in a paragraph where something may be written: a line, or a wide gap.
struct Field {
    bytes: Range<usize>,
    from: f32,
    to: f32,
    line: bool,
    /// Its number among the tabs.
    tab: Option<usize>,
}

/// Where every letter stands, nearly, and the fields between them.
fn across(p: &Para) -> (Vec<(usize, f32)>, Vec<Field>) {
    let Some(at) = p.origin.at else { return (Vec::new(), Vec::new()) };
    let text = text_of(p);
    let start = f32::from(at[0]);
    let zero = start - p.left;
    let written = text.chars().filter(|c| *c != '\t').count().max(1) as f32;
    let size = p.runs.iter().map(|r| r.style.size).fold(0.0, f32::max);
    // Without tabs the width of the row says how wide a letter is.
    let step = if p.tabs.is_empty() { f32::from(at[2] - at[0]) / written } else { 0.48 * size };
    let (mut x, mut tab) = (start, 0);
    let mut letters = Vec::new();
    let mut fields: Vec<Field> = Vec::new();
    let mut from = 0;
    for r in &p.runs {
        for (i, c) in r.text.char_indices() {
            let byte = from + i;
            letters.push((byte, x));
            if c == '\t' {
                let to = p.tabs.get(tab).map_or(x + step, |t| zero + t.at).max(x);
                fields.push(Field { bytes: byte..byte + 1, from: x, to, line: r.style.underline, tab: Some(tab) });
                (x, tab) = (to, tab + 1);
                continue;
            }
            if c == '_' {
                match fields.last_mut().filter(|f| f.bytes.end == byte && f.tab.is_none()) {
                    Some(f) => (f.bytes.end, f.to) = (byte + 1, x + step),
                    None => fields.push(Field { bytes: byte..byte + 1, from: x, to: x + step, line: true, tab: None }),
                }
            }
            x += step;
        }
        from += r.text.len();
    }
    (letters, fields)
}

/// The strokes of one signature, which a stamp or the line has cut into pieces.
fn one_signature(labels: &mut Vec<Label>) {
    labels.sort_by_key(|l| l.at[0]);
    let mut out: Vec<Label> = Vec::new();
    for l in std::mem::take(labels) {
        let same = |o: &&mut Label| {
            let common = o.at[3].min(l.at[3]) - o.at[1].max(l.at[1]);
            o.kind == l.kind && common > 2 && l.at[0] - o.at[2] < 30
        };
        match out.iter_mut().find(same) {
            Some(o) if l.kind == Shows::Signature => o.at = together(o.at, l.at),
            _ => out.push(l),
        }
    }
    *labels = out;
}

/// Do these two stand in one row?
fn level(p: &[i16; 4], l: &[i16; 4]) -> bool {
    let common = f32::from(p[3].min(l[3] + 3) - p[1].max(l[1]));
    let high = f32::from(p[3] - p[1]);
    high < 24.0 && common > 0.4 * high.min(f32::from(l[3] - l[1]))
}

/// Ink is a signature when it crosses a line to write on, stands before a name, or has a caption that says so. A row
/// of handwriting may be anything in a form, so there the line alone is not enough.
fn is_signature(l: &Label, near: &[&Para]) -> bool {
    let at = l.at;
    let (wide, high) = (at[2] - at[0], at[3] - at[1]);
    if !matches!(l.kind, Shows::Picture | Shows::Hand | Shows::Unread) || !(9..260).contains(&wide) || high > 90 {
        return false;
    }
    let x = middle(&at).0;
    // A number of a pen on its own line, with the address of somebody in the next column.
    let in_row = |p: &&&Para| p.origin.at.is_some_and(|own| level(&own, &at));
    let lone = near.iter().filter(in_row).any(|p| {
        let line = p.rule_below.is_some() || p.rule_above.is_some() || across(p).1.iter().any(|f| f.line);
        let over = p.origin.at.is_some_and(|own| own[0] < at[2] && own[2] > at[0]);
        text_of(p).trim().is_empty() && line && over
    });
    let post = near.iter().filter(in_row).any(|p| POST.is_match(&text_of(p)));
    near.iter().any(|p| {
        let Some(own) = p.origin.at else { return false };
        let text = text_of(p);
        let beside = own[0] < at[2] && own[2] > at[0];
        if l.kind != Shows::Unread && CAPTION.is_match(&text) && beside && (-6..22).contains(&(own[1] - at[3])) {
            return true;
        }
        if !level(&own, &at) {
            return false;
        }
        // A line alone with ink across it is a value of a form (a date, a number of a pen), unless the rows around it speak
        // of signing or are a name.
        let (letters, fields) = across(p);
        let line = p.rule_below.is_some() || p.rule_above.is_some() || fields.iter().any(|f| f.line);
        if text.trim().is_empty() && line && beside {
            let about = |o: &&Para| {
                let said = text_of(o);
                let close = o
                    .origin
                    .at
                    .is_some_and(|a| a[0] < own[2] && a[2] > own[0] && (own[1] - a[3]).max(a[1] - own[3]) < 45);
                close && (POST.is_match(&said) || SIGNING_WORDS.is_match(&said) || FULL_NAME.is_match(said.trim()))
            };
            return near.iter().any(about);
        }
        let apart = lone && !post && own[0] - at[2] > 40;
        let named = !apart
            && NAME.find_iter(&text).any(|m| {
                let Some(first) = letters.iter().find(|c| c.0 == m.start()) else { return false };
                let between = letters.iter().filter(|c| c.1 > x && c.0 < m.start());
                let words = between.filter(|c| text[c.0..].starts_with(char::is_alphanumeric)).count();
                first.1 > x && first.1 - x < 230.0 && words < 3
            });
        let crossed = fields
            .iter()
            .any(|f| f.line && f.to - f.from > 25.0 && f.from < f32::from(at[2]) && f.to > f32::from(at[0]));
        match l.kind {
            Shows::Picture => named || crossed,
            Shows::Hand => named || crossed && POST.is_match(&text),
            // Strokes that the reader took for a row, or a printed word that a stamp made unreadable.
            _ => crossed && (named || POST.is_match(&text)) || named && POST.is_match(&text),
        }
    })
}

/// Is ink at this place of the sheet a signature?
pub(crate) fn signs(kind: Shows, at: [i16; 4], near: &[&Para]) -> bool {
    let l = Label { kind, at, said: String::new(), doubt: false, middle: false };
    after_post(&l, near).is_some() || is_signature(&l, near)
}

/// Ink higher than print, right behind a row that is a post and nothing else. When it is long it has taken the name
/// with it, and that place is the answer.
fn after_post(l: &Label, near: &[&Para]) -> Option<Option<[i16; 4]>> {
    let [left, top, right, bottom] = l.at;
    let own = near.iter().find_map(|p| {
        let own = p.origin.at.filter(|own| level(own, &l.at))?;
        let text = text_of(p);
        let post = POST.is_match(&text) && text.split_whitespace().count() < 4 && !text.contains(['[', HAND, UNREAD]);
        (post && (-2..60).contains(&(left - own[2]))).then_some(own)
    })?;
    let size = own[3] - own[1];
    let alone = !near.iter().any(|p| p.origin.at.is_some_and(|a| level(&a, &l.at) && a[0] > own[2]));
    let ink = l.kind == Shows::Unread && alone && bottom - top > size + size / 2 && right - left > 2 * size;
    ink.then(|| (right - left > 5 * size).then_some([right - 2 * size, own[1], right, own[3]]))
}

/// A pen that runs from the line into the name after it hides the name.
fn name_behind(l: &Label, near: &[&Para]) -> Option<[i16; 4]> {
    near.iter().find_map(|p| {
        let own = p.origin.at.filter(|own| level(own, &l.at))?;
        let fields = across(p).1;
        let last = fields.iter().rfind(|f| f.line && f.from < f32::from(l.at[2]) && f.to > f32::from(l.at[0]))?;
        let to = last.to as i16;
        (l.at[2] > to + 25 && own[2] < to + 8).then_some([to + 3, own[1], l.at[2], own[3]])
    })
}

/// Is the letter at this byte a part of a value on a line?
fn written_on(p: &Para, byte: usize) -> bool {
    let mut from = 0;
    p.runs.iter().any(|r| {
        let own = byte.checked_sub(from).and_then(|i| r.text.as_bytes().get(i));
        from += r.text.len();
        r.style.underline && own.is_some_and(|c| !c.is_ascii_whitespace())
    })
}

/// A row «post, room, name» without a mark: its place, the room and the size of its letters.
fn to_sign(p: &Para) -> Option<([i16; 4], f32, f32, f32)> {
    let own = p.origin.at.filter(|a| a[3] - a[1] < 24)?;
    let text = text_of(p);
    if text.contains(['[', HAND, UNREAD]) {
        return None;
    }
    let (letters, fields) = across(p);
    // The name ends the row, and the room is the last before it.
    let name = NAME.find_iter(&text).last().filter(|m| text[m.end()..].trim().is_empty())?;
    let room =
        fields.iter().rfind(|f| f.bytes.end <= name.start() && text[f.bytes.end..name.start()].trim().is_empty())?;
    let post = text[..room.bytes.start].trim();
    if !post.contains(char::is_alphabetic) || post.contains(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let to = letters.iter().find(|l| l.0 == name.start())?.1;
    // Several tabs in a row are one room.
    let first = fields.iter().find(|f| f.bytes.start >= text[..room.bytes.start].trim_end().len())?;
    let from = first.from;
    let size = p.runs.iter().map(|r| r.style.size).fold(0.0, f32::max);
    (to - from > 25.0).then_some((own, from, to, size))
}

/// One row of writing, of one piece or of several.
struct Row {
    at: [i16; 4],
    size: f32,
    /// The rooms to sign in, each up to its name: two people may stand side by side.
    signs: Vec<(f32, f32)>,
    /// A date or a number is written here.
    dated: bool,
    /// Where its words stand, from the left.
    words: Vec<(f32, f32)>,
}

impl Row {
    /// The places without words between these two.
    fn free(&self, from: f32, to: f32) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        let mut at = from;
        for (l, r) in &self.words {
            if l.min(to) > at {
                out.push((at, l.min(to)));
            }
            at = at.max(*r);
        }
        if at < to {
            out.push((at, to));
        }
        out
    }
}

fn rows(near: &[&Para]) -> Vec<Row> {
    static DATED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)№|\b(дата|date|data|от|від|ад|dated)\b|\b(19|20)\d\d\b|\b20\b.*(г|р)\.")
            .expect("a fixed pattern")
    });
    let mut out: Vec<Row> = Vec::new();
    let mut taken: Vec<[i16; 4]> = Vec::new();
    for p in near {
        let text = text_of(p);
        let Some(at) = p.origin.at.filter(|a| a[3] - a[1] < 24) else { continue };
        // A caption under a line is no row to write in.
        if text.trim().is_empty() || text.trim_start().starts_with('(') || taken.contains(&at) {
            continue;
        }
        let same: Vec<&&Para> = near
            .iter()
            .filter(|o| !text_of(o).trim().is_empty() && o.origin.at.is_some_and(|a| level(&a, &at) && level(&at, &a)))
            .collect();
        taken.extend(same.iter().filter_map(|o| o.origin.at));
        let mut words = Vec::new();
        for o in near.iter().filter(|o| !text_of(o).trim().is_empty()) {
            let Some(a) = o.origin.at.filter(|a| a[1].max(at[1]) < a[3].min(at[3]) - 3) else { continue };
            let mut from = f32::from(a[0]);
            for f in across(o).1 {
                if f.from > from {
                    words.push((from, f.from));
                }
                from = from.max(f.to);
            }
            if f32::from(a[2]) > from {
                words.push((from, f32::from(a[2])));
            }
        }
        words.sort_by(|a, b| a.0.total_cmp(&b.0));
        let size = p.runs.iter().map(|r| r.style.size).fold(0.0, f32::max);
        let mut signs: Vec<(f32, f32)> = same.iter().filter_map(|o| to_sign(o)).map(|s| (s.1, s.2)).collect();
        signs.extend(before_names(&same));
        let dated = same.iter().any(|o| DATED.is_match(&text_of(o)));
        out.push(Row { at, size, signs, dated, words });
    }
    out
}

/// The one row that a mark answers for, also when it is as high as two: a signature belongs where somebody signs.
fn row_of(l: &Label, rows: &[Row]) -> Option<usize> {
    let (from, to) = (f32::from(l.at[0]), f32::from(l.at[2]));
    let sign = |r: &Row| l.kind == Shows::Signature && r.signs.iter().any(|s| s.0 < to && s.1 > from);
    let off = |r: &Row| (middle(&r.at).1 - middle(&l.at).1).abs();
    let level = rows.iter().enumerate().filter(|(_, r)| level(&r.at, &l.at));
    level
        .min_by(|a, b| (!sign(a.1), off(a.1)).partial_cmp(&(!sign(b.1), off(b.1))).unwrap_or(Ordering::Equal))
        .map(|r| r.0)
}

/// The rooms before the pieces of a row that are a name and nothing else, from the post or from the person before.
fn before_names(row: &[&&Para]) -> Vec<(f32, f32)> {
    let is_name = |t: &str| NAME.find(t.trim()).is_some_and(|m| m.len() == t.trim().len());
    let mut out = Vec::new();
    for name in row {
        let (Some(own), text) = (name.origin.at, text_of(name)) else { continue };
        if !is_name(&text) {
            continue;
        }
        let start = text.len() - text.trim_start().len();
        let to = across(name).0.iter().find(|l| l.0 == start).map_or(f32::from(own[0]), |l| l.1);
        let left = row.iter().filter_map(|p| Some((p.origin.at.filter(|a| a[2] <= own[0])?, text_of(p))));
        let from = match left.max_by_key(|p| p.0[2]) {
            None => to - 150.0,
            Some((at, before)) if NAME.is_match(&before) => f32::from(at[2]).max(to - 150.0),
            Some((at, post)) => {
                let other = |c: char| c.is_ascii_digit() || "[:".contains(c) || c == HAND || c == UNREAD;
                if !post.contains(char::is_alphabetic) || post.contains(other) {
                    continue;
                }
                f32::from(at[2])
            }
        };
        if to - from > 25.0 {
            out.push((from, to));
        }
    }
    out
}

/// Lines to write on that lie under a stamp: nobody can say whether something is written there.
fn covered(ring: &[i16; 4], near: &[&Para], labels: &[Label]) -> Vec<[i16; 4]> {
    let ((x, y), r) = (middle(ring), f32::from(ring[2] - ring[0]) / 2.0);
    let mut out = Vec::new();
    for p in near {
        let Some(own) = p.origin.at.filter(|a| a[3] - a[1] < 24) else { continue };
        let up = middle(&own).1 - y;
        if up.abs() > 0.95 * r {
            continue;
        }
        let half = (r * r - up * up).sqrt();
        for f in across(p).1.iter().filter(|f| f.line) {
            let (from, to) = (f.from.max(x - half), f.to.min(x + half));
            let at = [from as i16, own[1], to as i16, own[3]];
            let used = |l: &Label| level(&own, &l.at) && l.at[0] < f.to as i16 && l.at[2] > f.from as i16;
            // A value that was read stands between two parts of its line.
            let read = written_on(p, f.bytes.start.wrapping_sub(1)) || written_on(p, f.bytes.end);
            if to - from > 0.45 * (f.to - f.from) && to - from > 20.0 && !read && !labels.iter().any(used) {
                out.push(at);
            }
        }
    }
    out
}

fn has_text(b: &Block) -> bool {
    match b {
        Block::Para(p) => p.runs.iter().any(|r| !r.text.trim().is_empty() || r.style.underline && !r.text.is_empty()),
        Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.blocks).any(has_text),
        Block::Picture(_) => true,
        Block::Frame(f) => f.blocks.iter().any(has_text),
    }
}

/// An empty paragraph was only room. With a short rule it was a line to write on, with a long one a decoration.
fn field(mut p: Para) -> Option<Para> {
    let empty = p.runs.iter().all(|r| r.text.trim().is_empty() && !(r.style.underline && r.text.contains('\t')));
    if !empty {
        return Some(p);
    }
    let long = p.origin.at.map_or(f32::MAX, |a| f32::from(a[2]) - f32::from(a[0]));
    if p.rule_below.is_none() || !(20.0..260.0).contains(&long) {
        return None;
    }
    p.runs = vec![Run { text: "_".repeat((long / 5.5) as usize), style: Style::default() }];
    Some(p)
}

/// Puts words in the place of a part that may go over several runs.
fn write_over(p: &mut Para, bytes: Range<usize>, new: &str) {
    let mut from = 0;
    for r in &mut p.runs {
        let long = r.text.len();
        let (a, b) = (bytes.start.saturating_sub(from).min(long), bytes.end.saturating_sub(from).min(long));
        r.text.replace_range(a..b, "");
        from += long;
    }
    p.runs.retain(|r| !r.text.is_empty());
    write_in(p, bytes.start..bytes.start, new);
}

/// A line between centred ones that has the same middle is centred too.
fn centred(blocks: &mut [Block]) {
    for b in blocks.iter_mut() {
        if let Block::Table(t) = b {
            t.rows.iter_mut().flatten().for_each(|c| centred(&mut c.blocks));
        }
    }
    let of = |b: Option<&Block>| match b {
        Some(Block::Para(p)) => p.origin.at.map(|a| (middle(&a).0, p.align == Align::Center)),
        _ => None,
    };
    // Neighbours with one middle and different widths were centred, wherever that middle is: single rows that leave room
    // at both sides. A paragraph of full rows has the same middle as its neighbours too.
    let widest = blocks.iter().filter_map(place).map(|p| p[2] - p[0]).max().unwrap_or(0);
    let short = |b: &Block| match b {
        Block::Para(p) if p.tabs.is_empty() && p.align != Align::Both => p.origin.at.filter(|a| {
            let size = p.runs.first().map_or(11.0, |r| r.style.size);
            f32::from(a[3] - a[1]) < 1.9 * size && f32::from(a[2] - a[0]) < 0.8 * f32::from(widest)
        }),
        _ => None,
    };
    let pair = |a: &Block, b: &Block| {
        let (Some(a), Some(b)) = (short(a), short(b)) else { return false };
        (middle(&a).0 - middle(&b).0).abs() < 4.0 && (a[0] - b[0]).abs() > 10
    };
    let both: Vec<bool> = blocks.windows(2).map(|w| pair(&w[0], &w[1])).collect();
    for (i, b) in blocks.iter_mut().enumerate() {
        let near = i > 0 && both[i - 1] || both.get(i).copied().unwrap_or(false);
        if let (true, Block::Para(p)) = (near, b) {
            p.align = Align::Center;
        }
    }
    let whole = blocks.iter().filter_map(place).reduce(together).unwrap_or_default();
    let all = middle(&whole).0;
    // Text in full rows has the middle of the sheet too, and its last row may be the only one.
    let text = |b: &Block| match b {
        Block::Para(p) => {
            let size = p.runs.first().map_or(11.0, |r| r.style.size);
            let full = |a: [i16; 4]| f32::from(a[2] - a[0]) > 0.8 * f32::from(widest);
            p.align == Align::Both || place(b).is_some_and(|a| f32::from(a[3] - a[1]) > 1.9 * size && full(a))
        }
        _ => false,
    };
    for i in 0..blocks.len() {
        let Some((x, false)) = of(blocks.get(i)) else { continue };
        if text(&blocks[i]) {
            continue;
        }
        let near = [i.checked_sub(1).and_then(|n| blocks.get(n)), blocks.get(i + 1)];
        let same = near.into_iter().filter(|b| of(*b).is_some_and(|(y, c)| c && (x - y).abs() < 5.0)).count();
        if let Block::Para(p) = &mut blocks[i]
            && (same == 2 || same == 1 && (x - all).abs() < 6.0)
            && p.tabs.is_empty()
        {
            p.align = Align::Center;
        }
    }
}

/// «подвесн ым»: one word of a pen, read in two pieces with two weights, is one word in one weight.
fn whole_words(runs: &mut [Run]) {
    for i in 1..runs.len() {
        let (before, after) = runs.split_at_mut(i);
        let (a, b) = (&mut before[i - 1], &mut after[0]);
        let word = |t: &str, last: bool| {
            let w = if last { t.split_whitespace().next_back() } else { t.split_whitespace().next() };
            w.is_some_and(|w| w.chars().all(char::is_alphabetic) && w.chars().count() > 1)
        };
        let tail = b.text.trim_start().split(|c: char| !c.is_alphabetic()).next().unwrap_or_default();
        // An ending that is no word: two or three letters, and the piece before it ends without a vowel.
        let ending =
            ["ый", "ий", "ой", "ым", "им", "ых", "их", "ая", "ое", "ые", "ую", "ого", "ому", "ыми"].contains(&tail);
        let open = a.text.chars().next_back().is_some_and(|c| c.is_lowercase() && !"аеёиоуыэюяіїє".contains(c));
        let only = Style { bold: b.style.bold, ..a.style.clone() } == b.style;
        if ending && open && only && a.style.bold != b.style.bold && b.text.starts_with(' ') && word(&a.text, true) {
            b.text.remove(0);
            (a.style.bold, b.style.bold) = (false, false);
        }
    }
}

/// Things side by side that were one row: «Director   [signature]   A. Name».
fn one_line(parts: &[(f32, Vec<Block>)], wide: f32) -> Option<Para> {
    if parts.len() < 2 {
        return None;
    }
    let mut out: Option<Para> = None;
    let mut rows: Vec<[i16; 4]> = Vec::new();
    for (from, blocks) in parts {
        let [Block::Para(p)] = &blocks[..] else { return None };
        if let Some(at) = p.origin.at {
            let size = p.runs.first().map_or(11.0, |r| r.style.size);
            if f32::from(at[3] - at[1]) > 1.9 * size {
                return None;
            }
            rows.push(at);
        }
        match &mut out {
            None => out = Some(Para { align: Align::Left, ..p.clone() }),
            Some(line) => {
                let style =
                    line.runs.last().map_or_else(Style::default, |r| Style { underline: false, ..r.style.clone() });
                line.runs.push(Run { text: "\t".into(), style });
                line.runs.extend(p.runs.iter().cloned());
                // What stood at the right edge stays there, however wide its letters become.
                let last = std::ptr::eq(blocks, &raw const parts[parts.len() - 1].1);
                let right = p.align == Align::Right || last && ends_right(p, *from, wide);
                let tab = Tab { at: *from + p.left, ..Tab::default() };
                line.tabs.push(if right { Tab { at: wide, kind: TabKind::Right, ..tab } } else { tab });
                line.origin.join(p.origin);
            }
        }
    }
    let level = |a: &[i16; 4], b: &[i16; 4]| a[1] < b[3] && b[1] < a[3];
    rows.windows(2).all(|w| level(&w[0], &w[1])).then_some(out).flatten()
}

/// «date, №, subject | to whom»: the person comes before the subject, as on the sheet.
fn addressee(parts: &mut [(f32, Vec<Block>)]) {
    let [(_, left), (from, right)] = parts else { return };
    let whole = |l: &[Block]| l.iter().filter_map(place).reduce(together);
    let (Some(a), Some(b)) = (whole(left), whole(right)) else { return };
    let long = right.iter().map(|b| twice::text(b).chars().count()).sum::<usize>();
    if long > 160 || a[3] - b[3] < 12 {
        return;
    }
    let below = |l: &Block| place(l).is_some_and(|p| p[1] > b[1].midpoint(b[3]));
    let Some(n) = left.iter().position(below).filter(|n| *n > 0) else { return };
    if !left[..n].iter().any(|b| twice::text(b).contains('№')) {
        return;
    }
    let from = *from;
    for b in right.iter_mut() {
        if let Block::Para(p) = b {
            p.left += from;
        }
    }
    let rest = left.split_off(n);
    left.append(right);
    left.extend(rest);
}

/// Does this piece end where its cell does?
fn ends_right(p: &Para, from: f32, wide: f32) -> bool {
    p.origin.at.is_some_and(|a| from + p.left + f32::from(a[2] - a[0]) > 0.93 * wide)
}

/// A table without borders does not say where it stood, but the text in it does.
fn guess_place(t: &mut Table) {
    let ruled = t.rows.iter().flatten().any(|c| c.borders.iter().any(Option::is_some));
    if t.at.is_some() || ruled || t.rows.len() < 2 {
        return;
    }
    let mut lefts = Vec::new();
    let mut tops: Vec<Option<(i16, i16)>> = Vec::new();
    for row in &t.rows {
        let mut from = 0;
        for c in row {
            let start: f32 = t.widths.iter().take(from).sum();
            for b in &c.blocks {
                if let Block::Para(p) = b
                    && p.align == Align::Left
                    && let Some(at) = p.origin.at
                {
                    lefts.push(f32::from(at[0]) - p.left - p.first.min(0.0) - start);
                }
            }
            from += c.span.max(1);
        }
        let own = row.iter().flat_map(|c| &c.blocks).filter_map(place);
        tops.push(own.map(|p| (p[1], p[3])).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))));
    }
    lefts.sort_by(f32::total_cmp);
    let (Some(left), Some(tops)) = (lefts.get(lefts.len() / 2), tops.into_iter().collect::<Option<Vec<_>>>()) else {
        return;
    };
    // A row reaches to the next one, the last a little below its text.
    let first = f32::from(tops[0].0) - 8.0;
    let ends = (0..tops.len()).map(|i| match tops.get(i + 1) {
        Some(next) => f32::from(tops[i].1.max(next.0 - 8)),
        None => f32::from(tops[i].1) + 6.0,
    });
    let mut from = first;
    t.heights = ends
        .map(|e| {
            (e - {
                let old = from;
                from = e.max(old);
                old
            })
            .max(0.0)
        })
        .collect();
    t.at = Some([*left, first]);
}

/// Two pages on one sheet.
fn tall_halves(t: &Table, sheet: (f32, f32)) -> bool {
    let [row] = &t.rows[..] else { return false };
    let [a, b] = &row[..] else { return false };
    let tall = |c: &Cell| {
        let places = c.blocks.iter().filter_map(place);
        places.map(|p| (p[1], p[3])).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))).map_or(0.0, |p| f32::from(p.1 - p.0))
    };
    sheet.0 > sheet.1 && tall(a).min(tall(b)) > 0.4 * sheet.1
}

/// The head of a table without a rule above it: rows with tabs right over the columns go into its first row.
fn head_rows(blocks: &mut Vec<Block>) {
    let mut i = 0;
    while i < blocks.len() {
        let Block::Table(t) = &blocks[i] else {
            i += 1;
            continue;
        };
        let Some([left, top]) = t.at else {
            i += 1;
            continue;
        };
        let edges: Vec<f32> = (0..t.widths.len()).map(|n| left + t.widths[..n].iter().sum::<f32>()).collect();
        let column = |x: f32| edges.iter().rposition(|e| *e <= x + 8.0);
        let mut below = top;
        let mut heads: Vec<Vec<(usize, Para)>> = Vec::new();
        for b in blocks[..i].iter().rev() {
            let Block::Para(p) = b else { break };
            let Some(at) = p.origin.at.filter(|at| (-4.0..14.0).contains(&(below - f32::from(at[3])))) else { break };
            let mut parts = vec![Para { runs: Vec::new(), tabs: Vec::new(), ..p.clone() }];
            for r in &p.runs {
                for (n, text) in r.text.split('\t').enumerate() {
                    if n > 0 {
                        parts.push(Para { runs: Vec::new(), tabs: Vec::new(), ..p.clone() });
                    }
                    if let Some(last) = parts.last_mut().filter(|_| !text.is_empty()) {
                        last.runs.push(Run { text: text.to_string(), style: r.style.clone() });
                    }
                }
            }
            if parts.len() < 2 || parts.len() != p.tabs.len() + 1 {
                break;
            }
            // A tab is counted from the left edge of the cell, as the table is.
            let first = column(f32::from(at[0]));
            let places: Option<Vec<usize>> =
                std::iter::once(first).chain(p.tabs.iter().map(|t| column(left + t.at))).collect();
            let Some(places) = places.filter(|l| l.windows(2).all(|w| w[0] < w[1])) else { break };
            heads.push(places.into_iter().zip(parts).collect());
            below = f32::from(at[1]);
        }
        let count = heads.len();
        let Block::Table(t) = &mut blocks[i] else { return };
        let plain = t.rows.first().is_some_and(|r| r.len() == t.widths.len());
        if count == 0 || !plain {
            i += 1;
            continue;
        }
        if t.rows[0].iter().all(|c| c.blocks.iter().any(has_text)) {
            let cell = |c: &Cell| Cell { span: 1, borders: c.borders, ..Cell::default() };
            t.rows.insert(0, t.rows[0].iter().map(cell).collect());
            t.heights.insert(0, 0.0);
        }
        for (n, p) in heads.into_iter().flatten() {
            t.rows[0][n].blocks.insert(0, Block::Para(p));
        }
        blocks.drain(i - count..i);
        i = i - count + 1;
    }
}

/// The two columns of a table, each from the top to the bottom.
fn sides(t: &Table) -> Option<(Vec<&Block>, Vec<&Block>)> {
    let mut out = (Vec::new(), Vec::new());
    for row in &t.rows {
        let mut filled = row.iter().filter(|c| c.blocks.iter().any(has_text));
        let (a, b) = (filled.next(), filled.next());
        if filled.next().is_some() {
            return None;
        }
        match (a, b) {
            (Some(a), Some(b)) => {
                out.0.extend(a.blocks.iter().filter(|b| has_text(b)));
                out.1.extend(b.blocks.iter().filter(|b| has_text(b)));
            }
            // A heading over both columns has no other half.
            (Some(_), None) => return None,
            _ => {}
        }
    }
    (!out.0.is_empty()).then_some(out)
}

/// One of two texts: half `n` with what only the other one has, and with numbers that only the other one shows. `gone`
/// gets the places of what is left out.
fn one_of(twin: &twice::Twin, halves: [&[&Block]; 2], n: usize, gone: &mut Vec<[i16; 4]>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut last: Option<[i16; 4]> = None;
    for (a, b) in &twin.pairs {
        let (own, other) = if n == 0 { (a, b) } else { (b, a) };
        let list = |of: &[usize], half: usize| of.iter().map(|i| halves[half][*i].clone()).collect::<Vec<Block>>();
        let (mut own, other) = (list(own, n), list(other, 1 - n));
        let mut kept = Vec::new();
        let all = |l: &[Block]| l.iter().map(twice::text).collect::<Vec<_>>().join(" ");
        if own.is_empty() {
            gone.extend(last.take());
            // Marks alone tell nothing.
            let says = |b: &Block| twice::text(b).chars().filter(|c| c.is_alphanumeric()).count() > 1;
            out.extend(other.into_iter().filter(says));
            continue;
        }
        if !other.is_empty() {
            let (here, there) = (all(&own), all(&other));
            // One to one the numbers may differ, and the person is told. What is only near stays.
            let one = own.len() == 1 && other.len() == 1;
            let goes = |b: &Block| {
                let part = twice::text(b);
                twice::repeats(&part, &here, twin.langs, n, one)
                    || one && twice::tongue(&part) != Some(twin.langs[n]) && twice::differ(&part, &here)
            };
            let (other, stay): (Vec<Block>, Vec<Block>) = other.into_iter().partition(goes);
            kept = stay;
            let doubt = twice::differ(&here, &there) && kept.is_empty();
            crate::blocks::each_paragraph(&mut own, &mut |p| {
                p.origin.doubt |= doubt;
                while let Some((bytes, found)) = twice::second_reading(&text_of(p), &there, twin.langs[n]) {
                    write_in(p, bytes, &found);
                    p.origin.doubt = true;
                }
                for r in p.runs.iter_mut().filter(|r| r.text.contains(GUESS)) {
                    let mut parts = r.text.split(GUESS);
                    let mut text = parts.next().unwrap_or_default().to_string();
                    for part in parts {
                        let word = part.split_whitespace().next().unwrap_or_default();
                        if !twice::confirmed(word, &there) {
                            text.push(GUESS);
                        }
                        text.push_str(part);
                    }
                    r.text = text;
                }
            });
            last = other.iter().filter_map(place).chain(last).reduce(together);
        }
        out.append(&mut own);
        if !kept.is_empty() {
            gone.extend(last.take());
            out.append(&mut kept);
        }
    }
    gone.extend(last);
    out
}

/// The words that labels of passports and certificates begin with. Whole words: «Кодов» is a surname.
static LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\W*(фамилия|прозвішча|прізвище|имя|імя|ім.я|отчество|по батькові|гражданство|грамадзянства|громадянство|национальность|нацыянальнасць|національність|дата|дзень|место|месца|місце|пол|стать|срок|тэрмін|строк|орган|кем|кім|ким|выдан|выдадзены|виданий|подпись|подпіс|підпис|номер|нумар|тип|тып|код|личный|асабісты|особистий|идентификационный|ідэнтыфікацыйны|фото|фота|адрес|адрас|адреса|паспорт|пашпарт|образец|узор|зразок)(\P{L}|$)",
    )
    .expect("a fixed pattern")
});

/// The same in English, with the letters that Cyrillic shares written in Latin.
static FOREIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\W*(photo|type|passport|surname|family|last|name|names|given|first|patronymic|nationality|citizenship|date|place|sex|gender|personal|identification|identity|authority|issuing|issued|holder|holder.s|signature|code|country|no|number|expiry|valid|address|specimen)(\P{L}|$)",
    )
    .expect("a fixed pattern")
});

/// «Туре», read in Cyrillic, is "type".
fn in_latin(text: &str) -> String {
    let twin = |c: char| match c {
        'а' => 'a',
        'в' => 'b',
        'е' => 'e',
        'к' => 'k',
        'м' => 'm',
        'н' => 'h',
        'о' => 'o',
        'р' => 'p',
        'с' => 'c',
        'т' => 't',
        'у' => 'y',
        'х' => 'x',
        _ => c,
    };
    text.to_lowercase().chars().map(twin).collect()
}

/// Both languages of a label. A pair of values is no label, «МАРИНА / MARYNA»: both spellings are data. So each side has
/// to begin with a known word.
fn label_pair(text: &str) -> Option<(&str, &str)> {
    let (a, b) = text.trim_matches(|c: char| c.is_whitespace() || c == GUESS).split_once('/')?;
    let (a, b) = (a.trim().trim_end_matches(':'), b.trim_matches(|c: char| c.is_whitespace() || c == GUESS));
    let short = |s: &str| (1..7).contains(&s.split_whitespace().count()) && !s.contains(|c: char| c.is_ascii_digit());
    let known = LABEL.is_match(a) && (FOREIGN.is_match(&in_latin(b)) || LABEL.is_match(b));
    (known && short(a) && short(b) && !b.contains('/')).then_some((a, b))
}

/// «Кіраўнік органа / Руководитель органа»: a post or a label that both halves share, said once. Values stay whole.
fn one_of_pair(p: &mut Para, lang: Lang) {
    let slavic = |l: Lang| matches!(l, Lang::Be | Lang::Uk);
    for r in &mut p.runs {
        let ends = r.text.find('\t').unwrap_or(r.text.len());
        let Some((a, b)) = r.text[..ends].split_once(" / ") else { continue };
        let known = |w: &Regex| w.is_match(a) && w.is_match(b);
        if !known(&POST) && !known(&LABEL) {
            continue;
        }
        let (Some(first), Some(second)) = (twice::tongue(a), twice::tongue(b)) else { continue };
        if first == second || slavic(first) && slavic(second) {
            continue;
        }
        let same = |l: Lang| l == lang || slavic(l) && slavic(lang);
        let own = if same(first) {
            a.trim_end()
        } else if same(second) {
            b.trim_start()
        } else {
            continue;
        };
        r.text = format!("{own}{}", &r.text[ends..]);
    }
}

/// Two labels in one row, «Фото    Тип», have their values below them: each becomes a row of its own.
fn labels_apart(blocks: &mut Vec<Block>) {
    let mut i = 0;
    while i < blocks.len() {
        let parts = match &blocks[i] {
            Block::Para(p) if p.runs.iter().any(|r| r.text.contains('\t')) => {
                let text = text_of(p);
                let (letters, _) = across(p);
                let mut from = 0;
                let mut parts = Vec::new();
                for part in text.split('\t') {
                    let x = |byte: usize| letters.iter().find(|l| l.0 >= byte).map(|l| l.1 as i16);
                    if let (Some(at), Some(_)) = (p.origin.at, label_pair(part)) {
                        let end = from + part.len();
                        let place = [x(from).unwrap_or(at[0]), at[1], x(end).unwrap_or(at[2]).min(at[2]), at[3]];
                        let style = p.runs.first().map(|r| r.style.clone()).unwrap_or_default();
                        let mut own =
                            Para { runs: vec![Run { text: part.into(), style }], origin: p.origin, ..Para::default() };
                        own.origin.at = Some(place);
                        parts.push(Block::Para(own));
                    }
                    from += part.len() + 1;
                }
                if parts.len() == text.split('\t').filter(|t| !t.trim().is_empty()).count() {
                    parts
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        let n = parts.len();
        if n > 1 {
            blocks.splice(i..=i, parts);
        }
        i += n.max(1);
    }
}

/// «Страница 2 из 3»
static PAGE_OF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(страница|старонка|сторінка|стр\.?|с\.?|page|pagina|pag\.?)?\s*\d+\s*(из|з|of|di|/)\s*\d+$")
        .expect("a fixed pattern")
});

/// The number of the page, alone at its edge, is made anew by every program.
fn without_number(blocks: &mut Vec<Block>, high: f32, number: usize, gone: &mut Vec<[i16; 4]>) {
    blocks.retain(|b| {
        let Block::Para(p) = b else { return true };
        let text = text_of(p);
        let bare = text.trim_matches(|c: char| c.is_whitespace() || "-–—".contains(c));
        let own = bare == (number + 1).to_string() || PAGE_OF.is_match(bare);
        let edge = |a: &[i16; 4]| f32::from(a[3]) < 0.1 * high || f32::from(a[1]) > 0.9 * high;
        match p.origin.at.filter(|a| own && edge(a)) {
            Some(at) => {
                gone.push(at);
                false
            }
            None => true,
        }
    });
}

/// A place as shares of the sheet.
fn share(at: [i16; 4], (wide, high): (f32, f32)) -> [f32; 4] {
    let [l, t, r, b] = at.map(f32::from);
    [l / wide, t / high, r / wide, b / high].map(|v| v.clamp(0.0, 1.0))
}

/// One row that ends with a name.
fn names_after(b: &Block) -> bool {
    let Block::Table(t) = b else { return false };
    let last = t.rows.last().and_then(|r| r.last()).map(|c| &c.blocks[..]);
    matches!(last, Some([Block::Para(p)]) if NAME.find(text_of(p).trim()).is_some_and(|m| m.start() == 0))
}

/// The head of a letter in two languages falls apart into several rows of two columns: each column is read to its end
/// first. A rule across the page ends the columns.
fn whole_columns(blocks: Vec<Block>) -> Vec<Block> {
    /// The free strip between two columns.
    fn strip(b: &Block) -> Option<(i16, i16)> {
        let Block::Table(t) = b else { return None };
        let [row] = &t.rows[..] else { return None };
        let [a, b] = &row[..] else { return None };
        if row.iter().any(|c| c.borders.iter().any(Option::is_some)) {
            return None;
        }
        let places = |c: &Cell| c.blocks.iter().filter_map(place).collect::<Vec<_>>();
        let (from, to) = (places(a).iter().map(|p| p[2]).max()?, places(b).iter().map(|p| p[0]).min()?);
        (from < to).then_some((from, to))
    }
    let mut out: Vec<Block> = Vec::new();
    let mut gap: Option<(i16, i16)> = None;
    // Since the last row of columns: pieces that stood alone in one of them.
    let mut alone = 0;
    for b in blocks {
        let empty = matches!(&b, Block::Para(p) if p.rule_below.is_none() && p.rule_above.is_none()) && !has_text(&b);
        if empty && gap.is_some() {
            continue;
        }
        // A post and a name after the signature are a row of their own, and so is what stands far below.
        let far = |b: &Block| {
            let end = out.iter().filter_map(place).map(|p| p[3]).max();
            place(b).zip(end).is_some_and(|(p, end)| p[1] - end > 40)
        };
        if let (Some(old), Some(new)) = (gap, strip(&b))
            && !far(&b)
            && !names_after(&b)
        {
            let both = (old.0.max(new.0), old.1.min(new.1));
            if both.0 < both.1 {
                let more = out.split_off(out.len() - alone);
                if let (Some(Block::Table(t)), Block::Table(next)) = (out.last_mut(), b) {
                    for m in more {
                        let right = place(&m).is_some_and(|p| p[0] >= both.0);
                        t.rows[0][usize::from(right)].blocks.push(m);
                    }
                    for (cell, own) in t.rows[0].iter_mut().zip(next.rows.into_iter().flatten()) {
                        cell.blocks.extend(own.blocks);
                    }
                }
                (gap, alone) = (Some(both), 0);
                continue;
            }
        }
        let one_side = gap.is_some_and(|g| place(&b).is_some_and(|p| p[2] <= g.1 || p[0] >= g.0));
        if one_side && matches!(&b, Block::Para(p) if p.rule_below.is_none()) {
            alone += 1;
        } else {
            (gap, alone) = (strip(&b), 0);
        }
        out.push(b);
    }
    out
}

fn middle(a: &[i16; 4]) -> (f32, f32) {
    (f32::from(a[0]).midpoint(f32::from(a[2])), f32::from(a[1]).midpoint(f32::from(a[3])))
}

/// Puts the label into the cell of the table where the thing stood. `false`: it did not stand in one cell.
fn into_cell(t: &mut Table, l: &Label) -> bool {
    let Some([left, top]) = t.at else { return false };
    let (x, y) = middle(&l.at);
    let place = |from: f32, steps: &[f32], v: f32| {
        let mut at = from;
        steps.iter().position(|s| {
            let here = v >= at && v < at + s;
            at += s;
            here
        })
    };
    let (Some(mut row), Some(col)) = (place(top, &t.heights, y), place(left, &t.widths, x)) else { return false };
    let find = |row: &[Cell]| {
        let mut at = 0;
        row.iter().position(|c| {
            at += c.span.max(1);
            col < at
        })
    };
    let Some(mut n) = t.rows.get(row).and_then(|r| find(r)) else { return false };
    while t.rows[row][n].merge == Some(false) && row > 0 {
        row -= 1;
        let Some(above) = find(&t.rows[row]) else { return false };
        n = above;
    }
    let from: usize = t.rows[row][..n].iter().map(|c| c.span.max(1)).sum();
    let wide: f32 = t.widths.iter().skip(from).take(t.rows[row][n].span.max(1)).sum();
    if f32::from(l.at[2] - l.at[0]) > 1.5 * wide {
        return false;
    }
    put_in(&mut t.rows[row][n].blocks, l);
    true
}

fn together(a: [i16; 4], b: [i16; 4]) -> [i16; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The place of a block on the sheet, as far as it is known.
fn place(b: &Block) -> Option<[i16; 4]> {
    match b {
        Block::Para(p) => p.origin.at,
        Block::Table(t) => t.rows.iter().flatten().flat_map(|c| &c.blocks).filter_map(place).reduce(together),
        Block::Picture(_) => None,
        Block::Frame(f) => f.blocks.iter().filter_map(place).reduce(together),
    }
}

fn put(out: &mut Vec<Block>, l: Label) {
    put_in(out, &l);
}

/// After the thing that stood closest above it in the same column; a small one goes into its row.
fn put_in(out: &mut Vec<Block>, l: &Label) {
    let (_, y) = middle(&l.at);
    if l.kind != Shows::Picture && l.kind != Shows::Sheet {
        // How far from its row, along the row.
        let away = |b: &Block| {
            let Block::Para(p) = b else { return None };
            let at = p.origin.at.filter(|at| level(at, &l.at))?;
            // Of two rows as near, the one with a line there, then the one closer in height.
            let (left, right) = (f32::from(l.at[0]), f32::from(l.at[2]));
            let line = across(p).1.iter().any(|f| f.line && f.from < right && f.to > left);
            let off = (middle(&at).1 - y).abs() as i16;
            Some(((at[0] - l.at[2]).max(l.at[0] - at[2]).max(0), !line, off))
        };
        let row = out.iter_mut().filter_map(|b| Some((away(b)?, b))).min_by_key(|r| r.0);
        if let Some((_, Block::Para(p))) = row.filter(|r| r.0.0 < 150) {
            into_row(p, l);
            return;
        }
    }
    let mut best: Option<(bool, i16, usize)> = None;
    for (i, b) in out.iter().enumerate() {
        let Some(p) = place(b).filter(|p| f32::from(p[1]) <= y) else { continue };
        let common = p[0] < l.at[2] && p[2] > l.at[0];
        if best.is_none_or(|(c, top, _)| (common, p[1]) >= (c, top)) {
            best = Some((common, p[1], i));
        }
    }
    out.insert(best.map_or(0, |b| b.2 + 1), Block::Para(l.para()));
}

/// Replaces a part of the text of a paragraph; what is new is not underlined.
fn write_in(p: &mut Para, bytes: Range<usize>, new: &str) {
    let mut from = 0;
    for i in 0..p.runs.len() {
        let long = p.runs[i].text.len();
        let last = i + 1 == p.runs.len();
        if bytes.start < from + long || last {
            let start = (bytes.start - from).min(long);
            let end = (bytes.end - from).min(long);
            let run = p.runs.remove(i);
            let style = Style { underline: false, strike: false, ..run.style.clone() };
            let parts = [
                (run.text[..start].to_string(), run.style.clone()),
                (new.to_string(), style),
                (run.text[end..].to_string(), run.style),
            ];
            let parts = parts.into_iter().filter(|p| !p.0.is_empty()).map(|(text, style)| Run { text, style });
            p.runs.splice(i..i, parts);
            return;
        }
        from += long;
    }
    p.runs.push(Run { text: new.into(), style: Style::default() });
}

static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\[\]]+\]").expect("a fixed pattern"));

/// Puts a word that was not read or a signature into its row: instead of the line it was written on, or between the
/// words where it stood.
fn into_row(p: &mut Para, l: &Label) {
    p.origin.doubt |= l.doubt;
    let text = text_of(p);
    let (letters, fields) = across(p);
    let (left, right) = (f32::from(l.at[0]), f32::from(l.at[2]));
    let common = |f: &Field| f.to.min(right) - f.from.max(left);
    let field = fields.iter().filter(|f| common(f) > 0.0).max_by(|a, b| common(a).total_cmp(&common(b)));
    if let Some(f) = field.filter(|_| !matches!(l.kind, Shows::Tick(_))) {
        // The gap between two columns stays, a line to write on has been used.
        let pad = |c: Option<char>| if c.is_none_or(char::is_whitespace) { "" } else { " " };
        let (before, after) = (text[..f.bytes.start].chars().next_back(), text[f.bytes.end..].chars().next());
        if f.line {
            write_in(p, f.bytes.clone(), &format!("{}{}{}", pad(before), l.said, pad(after)));
            if let Some(tab) = f.tab.filter(|t| *t < p.tabs.len()) {
                p.tabs.remove(tab);
            }
        } else {
            write_in(p, f.bytes.start..f.bytes.start, &format!("{}{} ", pad(before), l.said));
        }
        return;
    }
    // Its parts were named already.
    let x = left.midpoint(right);
    let next = letters.iter().position(|c| c.1 > x && (c.0 == 0 || text[..c.0].ends_with(char::is_whitespace)));
    let mut place = next.map_or(text.len(), |n| letters[n].0);
    // Never inside of another mark. Handwriting with a signature in it is that signature.
    let mark = MARK.find_iter(&text).find(|m| m.start() < place && place < m.end());
    if let Some(m) = mark {
        if l.kind == Shows::Signature {
            write_in(p, m.range(), &l.said);
            return;
        }
        place = m.end() + text[m.end()..].len() - text[m.end()..].trim_start().len();
    }
    if l.kind == Shows::Signature && text[..place].trim_end().ends_with(',') {
        place = text.len();
    }
    if text[..place].trim_end().ends_with(&l.said) || text[place..].starts_with(&l.said) {
        return;
    }
    let new = if place == text.len() { format!(" {}", l.said) } else { format!("{} ", l.said) };
    write_in(p, place..place, &new);
}

/// Pictures that touch each other or nearly do are parts of one.
fn one_picture(labels: &mut Vec<Label>) {
    const NEAR: i16 = 12;
    let mut i = 0;
    while i < labels.len() {
        let a = labels[i].at;
        let next = (i + 1..labels.len()).find(|&j| {
            let (b, both) = (labels[j].at, labels[i].kind == Shows::Picture && labels[j].kind == Shows::Picture);
            both && a[0] - NEAR < b[2] && b[0] - NEAR < a[2] && a[1] - NEAR < b[3] && b[1] - NEAR < a[3]
        });
        match next {
            Some(j) => {
                let b = labels.remove(j).at;
                labels[i].at = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
                // It has grown and may reach others now.
                i = 0;
            }
            None => i += 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Format, Origin};
    use crate::docx::Package;
    use crate::lang::Take;
    use crate::layout::traced_as;
    use crate::pdf::Quality;
    use crate::vault::Form;

    fn para(text: &str, at: [i16; 4], size: f32) -> Block {
        let runs = vec![Run { text: text.into(), style: Style { size, ..Style::default() } }];
        Block::Para(Para { runs, origin: Origin { at: Some(at), ..Origin::default() }, ..Para::default() })
    }

    fn thing(kind: Shows, at: [f32; 4]) -> Picture {
        let place = Place::OnPage { left: at[0], top: at[1], behind: true };
        let what = Content { kind, ..Content::default() };
        let sort = crate::blocks::Sort::Plain;
        Picture { sort, bytes: vec![], format: Format::Png, width: at[2] - at[0], height: at[3] - at[1], place, what }
    }

    /// A drawing with this ink, in points of the sheet.
    fn drawing(kind: Shows, at: [f32; 4], ink: impl Fn(f32, f32) -> bool) -> Picture {
        const DOTS: f32 = 4.0;
        let (wide, high) = (((at[2] - at[0]) * DOTS) as u32, ((at[3] - at[1]) * DOTS) as u32);
        let image = image::RgbaImage::from_fn(wide, high, |x, y| {
            let dark = ink(at[0] + (x as f32 + 0.5) / DOTS, at[1] + (y as f32 + 0.5) / DOTS);
            image::Rgba([20, 30, 120, if dark { 255 } else { 0 }])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        Picture { bytes: bytes.into_inner(), ..thing(kind, at) }
    }

    /// A pen that goes up and down along a line.
    fn stroke(x: f32, y: f32, from: f32, to: f32, base: f32) -> bool {
        (from..to).contains(&x) && (y - base + 5.0 * (x / 3.0).sin()).abs() < 1.0
    }

    fn written(blocks: Vec<Block>) -> (Package, Vec<String>, Vec<LeftOut>) {
        written_as(blocks, Quality::Seen)
    }

    fn written_as(blocks: Vec<Block>, quality: Quality) -> (Package, Vec<String>, Vec<LeftOut>) {
        let blocks = Some((blocks, [40.0, 40.0, 40.0, 8.0]));
        let page = Page { width: 595.0, height: 842.0, quality, blocks, ..Page::default() };
        let (pkg, origins, stamps, _) = traced_as(&[page], Form::Text, Take::Auto);
        crate::word_rules::check(&pkg);
        let texts: Vec<String> = pkg.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
        assert_eq!(origins.len(), texts.len());
        (pkg, texts.into_iter().filter(|t| !t.is_empty()).collect(), stamps)
    }

    fn xml(pkg: &Package) -> String {
        pkg.part_str("word/document.xml").unwrap().to_string()
    }

    const FIRST: &str = "Настоящий договор вступает в силу со дня подписания";
    const SECOND: &str = "и действует до полного исполнения обязательств";

    /// Sheets of random rows, squares, tables, marks and stamps, also over each other and over the edge of the sheet.
    /// `SHIRMA_GENERATED=<seconds>` makes them for so long.
    #[test]
    fn sheets_of_random_things_are_always_written() {
        const SAID: [&str; 24] = [
            FIRST,
            SECOND,
            "ДОГОВОР",
            "Продавец:",
            "Подпись",
            "М.П.",
            "________________ В.И.Ланская",
            "Врач Ромашкина",
            "7",
            "И",
            "",
            " ",
            "\t",
            "–",
            "Имя / Given name",
            "12.03.2024",
            "1 250,00",
            "Р е ш е н и е",
            "е\u{301}",
            "п\u{ad}ро",
            "\u{2011}",
            "😀",
            "А\u{a0}Б",
            "- 3 -",
        ];
        struct Dice(u64);
        impl Dice {
            fn to(&mut self, n: u64) -> usize {
                self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                ((self.0 >> 33) % n) as usize
            }
        }
        fn words(d: &mut Dice) -> Block {
            let (x, y) = (d.to(640) as i16 - 20, d.to(900) as i16 - 20);
            let (text, size) = (SAID[d.to(24)], 5.0 + d.to(16) as f32);
            para(text, [x, y, x + d.to(300) as i16, y + d.to(30) as i16], size)
        }
        fn grid(d: &mut Dice, deep: bool) -> Block {
            let (rows, columns, squares) = (1 + d.to(4), 1 + d.to(if deep { 3 } else { 14 }), d.to(2) == 0);
            let one = |d: &mut Dice| match d.to(6) {
                0 => vec![],
                1 if deep => vec![grid(d, false)],
                2 => vec![words(d), words(d)],
                _ if squares => vec![para(["А", "б", "7", " "][d.to(4)], [60, 100, 68, 112], 10.0)],
                _ => vec![words(d)],
            };
            let cells = (0..rows).map(|_| (0..columns).map(|_| one(d)).collect()).collect();
            let mut out = table(cells, d.to(3) > 0);
            if let Block::Table(t) = &mut out {
                t.widths.fill(if squares { 11.0 } else { 90.0 });
                t.at = (d.to(4) > 0).then(|| [d.to(500) as f32, d.to(800) as f32]);
            }
            out
        }
        fn mark(d: &mut Dice) -> Block {
            use Shows::{Decoration, Frame, Hand, Line, Melted, Picture, Sheet, Signature, Stamp, Tick, Unread};
            let kinds = [
                Picture,
                Decoration,
                Stamp,
                Signature,
                Hand,
                Unread,
                Tick(true),
                Tick(false),
                Sheet,
                Line,
                Frame,
                Melted,
            ];
            let (x, y) = (d.to(620) as f32 - 20.0, d.to(880) as f32 - 20.0);
            let at = [x, y, x + d.to(200) as f32, y + d.to(120) as f32];
            let mut p = thing(kinds[d.to(12)], at);
            if d.to(3) == 0 {
                let round = at.map(|v| v as i16);
                (p.what.stamp, p.what.lost) = (Some(round), vec![round]);
                p.what.beside = vec![[round[0], round[1] + 3, round[0] + 30, round[1] + 9]];
            }
            Block::Picture(p)
        }
        let time =
            std::env::var("SHIRMA_GENERATED").ok().and_then(|t| t.parse().ok()).map(std::time::Duration::from_secs);
        let start = std::time::Instant::now();
        for seed in (0..).take_while(|n| time.map_or(*n < 1500, |t| start.elapsed() < t)) {
            let mut d = Dice(seed * 7919 + 1);
            for _ in 0..3 {
                d.to(2);
            }
            let one = |d: &mut Dice| match d.to(8) {
                0 | 1 => grid(d, true),
                2 | 3 => mark(d),
                _ => words(d),
            };
            let blocks: Vec<Block> = (0..d.to(12)).map(|_| one(&mut d)).collect();
            let quality = if seed % 2 == 0 { Quality::Seen } else { Quality::Text };
            let made = std::panic::catch_unwind(|| written_as(blocks, quality));
            assert!(made.is_ok(), "seed {seed}");
        }
    }

    #[test]
    fn pictures_become_marks_at_their_places_and_nothing_is_drawn() {
        let logo =
            [thing(Shows::Picture, [60.0, 30.0, 100.0, 60.0]), thing(Shows::Picture, [104.0, 32.0, 160.0, 58.0])];
        let sign = thing(Shows::Picture, [200.0, 300.0, 280.0, 330.0]);
        let hand = thing(Shows::Hand, [300.0, 121.0, 380.0, 133.0]);
        let rule = thing(Shows::Decoration, [40.0, 200.0, 500.0, 201.0]);
        let mut blocks: Vec<Block> = [sign, hand, rule].into_iter().chain(logo).map(Block::Picture).collect();
        blocks.push(para(FIRST, [40, 120, 290, 134], 11.0));
        blocks.push(para(SECOND, [40, 400, 290, 414], 11.0));
        let (pkg, texts, stamps) = written(blocks);
        let first = format!("{FIRST} [рукописный текст]");
        assert_eq!(texts, ["[логотип/картинка]", &first, "[логотип/картинка]", SECOND]);
        let xml = xml(&pkg);
        assert!(!["<w:drawing", "<w:pict", "txbx", "tblpPr", "framePr"].iter().any(|t| xml.contains(t)));
        assert!(stamps.is_empty());
    }

    #[test]
    fn a_stamp_leaves_the_text_whole_and_is_only_counted() {
        let mut stamp = thing(Shows::Stamp, [200.0, 110.0, 300.0, 210.0]);
        stamp.what.lost = vec![[295, 120, 330, 134]];
        let blocks = vec![
            Block::Picture(stamp),
            para(FIRST, [40, 120, 290, 134], 11.0),
            para(SECOND, [40, 150, 290, 164], 11.0),
        ];
        let (_, texts, stamps) = written(blocks);
        assert_eq!(texts, [format!("{FIRST} [неразборчиво] {SECOND}")]);
        assert_eq!((stamps.len(), stamps[0].page), (1, 1));
    }

    #[test]
    fn a_name_read_in_a_stamp_is_nowhere_in_the_file() {
        let with = vec![para(FIRST, [40, 120, 290, 134], 11.0), para("Врач Ромашкина", [200, 300, 280, 310], 8.0)];
        let without = vec![Block::Picture(thing(Shows::Stamp, [190.0, 280.0, 290.0, 330.0])), with[0].clone()];
        let margins = [40.0; 4];
        let page = Page {
            width: 595.0,
            height: 842.0,
            quality: Quality::Seen,
            blocks: Some((with, margins)),
            unstamped: Some((without, margins)),
            ..Page::default()
        };
        let everything = |form: Form| {
            let (pkg, _, stamps, _) = traced_as(std::slice::from_ref(&page), form, Take::Auto);
            let data = pkg.write().unwrap();
            let pkg = Package::read(&data).unwrap();
            let all = pkg.entries.iter().map(|e| format!("{}{}", e.name, String::from_utf8_lossy(&e.data)));
            (all.collect::<String>(), stamps.len())
        };
        let (text, stamps) = everything(Form::Text);
        assert!(text.contains(FIRST) && !text.contains("Ромашкина") && !text.contains("Врач"));
        assert_eq!(stamps, 1);
        assert!(everything(Form::Copy).0.contains("Ромашкина"));
    }

    #[test]
    fn a_signature_stands_before_its_name_and_none_is_invented() {
        let row = |y: i16| para("________________ В.И.Ланская", [60, y, 230, y + 12], 11.0);
        let sign = |y: f32| Block::Picture(thing(Shows::Picture, [70.0, y - 8.0, 140.0, y + 14.0]));
        let mut stamp = thing(Shows::Stamp, [120.0, 280.0, 220.0, 380.0]);
        // A line between two columns and an arc of the rim are no pictures.
        stamp.what.stamp = Some([120, 280, 220, 380]);
        stamp.what.beside = vec![[64, 292, 118, 314], [240, 60, 241, 400], [122, 330, 160, 378]];
        let blocks = vec![sign(100.0), Block::Picture(stamp), row(100), row(200), row(300)];
        let (pkg, texts, stamps) = written(blocks);
        assert_eq!(texts, ["[подпись] В.И.Ланская", "В.И.Ланская", "[подпись] В.И.Ланская"]);
        assert!(!["<w:bottom", "<w:u ", "<w:tab/>", "<w:tbl>"].iter().any(|t| xml(&pkg).contains(t)));
        assert_eq!(stamps.len(), 1);
    }

    #[test]
    fn a_frame_is_no_table_and_full_rows_are_no_heading() {
        let long = "Позивачка звернулася до суду з позовом у якому просить розірвати шлюб зареєстрований раніше";
        let mut second = para(SECOND, [52, 150, 544, 176], 11.0);
        if let Block::Para(p) = &mut second {
            p.runs[0].text = format!("{long}, {long}.");
        }
        let inside = vec![para(long, [40, 120, 550, 133], 11.0), second];
        let frame = table(vec![vec![vec![], vec![]], vec![inside, vec![]]], true);
        let (pkg, texts, _) = written(vec![frame]);
        assert_eq!(texts.len(), 2);
        assert!(!xml(&pkg).contains("<w:tbl>") && !xml(&pkg).contains("w:val=\"center\""));
        // Short rows around one middle are.
        let title = vec![para("СВИДЕТЕЛЬСТВО", [220, 60, 360, 73], 14.0), para("О РОЖДЕНИИ", [240, 78, 340, 91], 14.0)];
        let (pkg, ..) = written(title.into_iter().chain([para(FIRST, [40, 120, 550, 133], 11.0)]).collect());
        assert_eq!(xml(&pkg).matches("w:val=\"center\"").count(), 2);
    }

    #[test]
    fn a_pair_of_values_is_never_shortened() {
        for pair in ["Кодова / Kodova", "МАРИНА / MARYNA", "ЗАРЕЧЬЕ / ZARECHYE", "Мінск / Минск", "Іван / Иван"]
        {
            assert_eq!(label_pair(pair), None);
            let Block::Para(mut p) = para(pair, [0; 4], 11.0) else { unreachable!() };
            one_of_pair(&mut p, Lang::Ru);
            assert_eq!(text_of(&p), pair);
        }
        assert_eq!(label_pair("\u{E0F3}Имя / Given name"), Some(("Имя", "Given name")));
        assert_eq!(label_pair("Тип / Туре"), Some(("Тип", "Туре")));
        let Block::Para(mut p) = para("Кіраўнік органа / Руководитель органа", [0; 4], 11.0)
        else {
            unreachable!()
        };
        one_of_pair(&mut p, Lang::Ru);
        assert_eq!(text_of(&p), "Руководитель органа");
    }

    fn table(cells: Vec<Vec<Vec<Block>>>, ruled: bool) -> Block {
        let borders = [ruled.then_some(Edge::THIN); 4];
        let cell = |blocks| Cell { span: 1, blocks, borders, ..Cell::default() };
        let rows: Vec<Vec<Cell>> = cells.into_iter().map(|r| r.into_iter().map(cell).collect()).collect();
        let heights = vec![20.0; rows.len()];
        Block::Table(Table {
            widths: vec![250.0; rows[0].len()],
            rows,
            heights,
            at: Some([40.0, 100.0]),
            ..Table::default()
        })
    }

    #[test]
    fn columns_are_read_one_after_another_and_a_row_stays_a_row() {
        let left =
            vec![para("левый первый", [40, 100, 200, 112], 11.0), para("левый второй", [40, 130, 200, 142], 11.0)];
        let right =
            vec![para("правый первый", [300, 100, 460, 112], 11.0), para("правый второй", [300, 130, 460, 142], 11.0)];
        let row = vec![
            vec![para("Директор", [40, 300, 90, 312], 11.0)],
            vec![para("А. Б. Ветров", [300, 300, 380, 312], 11.0)],
        ];
        let (pkg, texts, _) = written(vec![table(vec![vec![left, right]], false), table(vec![row], false)]);
        assert_eq!(texts, ["левый первый левый второй", "правый первый правый второй", "Директор А. Б. Ветров"]);
        assert!(!xml(&pkg).contains("<w:tbl>"));
    }

    #[test]
    fn two_pages_on_a_lying_sheet_follow_each_other() {
        let page = |x: i16, name: &str| -> Vec<Block> {
            let line = |i: i16| para(&format!("{name} {i}."), [x, 60 + 40 * i, x + 250, 72 + 40 * i], 11.0);
            (1..10).map(line).collect()
        };
        let blocks = vec![table(vec![vec![page(40, "Строка слева"), page(460, "Строка справа")]], false)];
        let lying = Page {
            width: 842.0,
            height: 595.0,
            quality: Quality::Seen,
            blocks: Some((blocks, [40.0; 4])),
            ..Page::default()
        };
        let (pkg, _, _, _) = traced_as(&[lying], Form::Text, Take::Auto);
        let texts: Vec<String> = pkg.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
        assert_eq!((texts[0].as_str(), texts[9].as_str()), ("Строка слева 1.", "Строка справа 1."));
        assert!(!xml(&pkg).contains("<w:tbl>") && !xml(&pkg).contains("landscape"));
    }

    #[test]
    fn a_line_alone_and_a_column_to_sign_in_hold_signatures() {
        let line = |y: i16| {
            let mut b = para("", [50, y, 208, y + 11], 11.0);
            if let Block::Para(p) = &mut b {
                p.rule_below = Some(Edge::THIN);
            }
            b
        };
        let ink = |kind: Shows, y: f32| Block::Picture(thing(kind, [100.0, y - 4.0, 170.0, y + 12.0]));
        let blocks = vec![
            ink(Shows::Unread, 200.0),
            ink(Shows::Unread, 400.0),
            para("Signed by Eleanor Grey", [50, 170, 200, 182], 11.0),
            line(200),
            para("Address", [50, 360, 100, 372], 11.0),
            line(400),
        ];
        let texts = written(blocks).1;
        assert_eq!(texts.iter().filter(|t| t.contains("подпись") || t.contains("signature")).count(), 1, "{texts:?}");
        let cell = |text: &str, x: i16, y: i16| vec![para(text, [x, y, x + 60, y + 10], 11.0)];
        let mut sign = thing(Shows::Picture, [300.0, 120.0, 350.0, 134.0]);
        sign.place = Place::Inline { align: Align::Left, left: 0.0, before: 0.0 };
        let marks = table(
            vec![
                vec![cell("Что сделано", 44, 100), cell("Роспись мастера", 300, 100)],
                vec![cell("Осмотр", 44, 120), vec![Block::Picture(sign)]],
                vec![cell("Замер", 44, 140), vec![]],
            ],
            true,
        );
        let texts = written(vec![marks]).1;
        assert_eq!(texts, ["Что сделано", "Роспись мастера", "Осмотр", "[подпись]", "Замер"]);
    }

    #[test]
    fn the_label_of_a_field_under_a_stamp_is_unread_writing_and_no_picture() {
        let made = |ink: [f32; 4]| {
            let blocks =
                vec![para(FIRST, [40, 120, 290, 134], 11.0), para("1 246,30 рублей", [188, 234, 297, 245], 11.0)];
            written([vec![Block::Picture(thing(Shows::Picture, ink))], blocks].concat()).1.join("|")
        };
        assert!(made([54.0, 236.0, 108.0, 243.0]).contains("[неразборчиво] 1 246,30"));
        // As high as two rows and far from any writing it is a picture.
        assert!(made([54.0, 400.0, 108.0, 430.0]).contains("[логотип/картинка]"));
    }

    #[test]
    fn a_date_of_a_pen_on_its_line_is_no_signature() {
        let mut line = para("", [92, 201, 260, 213], 11.0);
        if let Block::Para(p) = &mut line {
            p.rule_below = Some(Edge::THIN);
        }
        let ink = || Block::Picture(thing(Shows::Picture, [100.0, 200.0, 158.0, 212.0]));
        let form = written(vec![ink(), para("УНП 490238156", [92, 180, 190, 192], 11.0), line.clone()]).1;
        assert!(!form.iter().any(|t| t.contains("подпис") || t.contains("signature")), "{form:?}");
        let address = para("Ветров А.Б.", [336, 201, 405, 213], 11.0);
        let letter = written(vec![ink(), line.clone(), address.clone()]).1;
        assert!(!letter.iter().any(|t| t.contains("подпис")), "{letter:?}");
        let head = para("Директор", [30, 201, 80, 213], 11.0);
        let signed = written(vec![ink(), head, line.clone(), address]).1;
        assert!(signed.iter().any(|t| t.contains("[подпись]")), "{signed:?}");
        let name = written(vec![ink(), para("Elena Rossi", [92, 180, 190, 192], 11.0), line]).1;
        assert!(name.iter().any(|t| t.contains("[signature]")), "{name:?}");
    }

    #[test]
    fn a_drawing_over_two_rows_gives_each_its_mark() {
        let said = |lower: &str, ink: &dyn Fn(f32, f32) -> bool| {
            let sign = |x: f32, y: f32| stroke(x, y, 60.0, 122.0, 82.0) || ink(x, y);
            let blocks = vec![
                Block::Picture(drawing(Shows::Picture, [57.0, 75.0, 124.0, 104.0], sign)),
                para("П.С.Ветров", [128, 77, 198, 87], 10.0),
                para(lower, [114, 92, 170, 102], 10.0),
                // The next column has its own name and date.
                para("О.Л.Зимин", [400, 77, 470, 87], 10.0),
                para("заверено 12", [400, 92, 470, 102], 10.0),
            ];
            written(blocks).1.join("|")
        };
        let letters = |x: f32, y: f32| (62.0..108.0).contains(&x) && (94.0..100.0).contains(&y) && x % 5.0 < 3.0;
        let dated = said("2024 г.", &letters);
        assert!(dated.contains("[рукописный текст] 2024 г.") && dated.matches("[подпись]").count() == 1, "{dated}");
        let word = said("заверено здесь", &letters);
        assert!(word.contains("[неразборчиво] заверено") && word.matches("[подпись]").count() == 1, "{word}");
        // The tail of the signature hangs into the row below, and that is all.
        let tail = said("2024 г.", &|x, y| (y - 82.0) * 0.3 + 70.0 > x && x > 69.0 + (y - 82.0) * 0.3 && y > 82.0);
        assert_eq!(tail.matches('[').count(), 1, "{tail}");
    }

    #[test]
    fn two_who_sign_over_one_stamp_have_a_mark_each() {
        let said = |second: bool| {
            let ink = |x: f32, y: f32| {
                let far = (x - 255.0).hypot(y - 115.0);
                (52.0..54.0).contains(&far)
                    || stroke(x, y, 290.0, 355.0, 105.0)
                    || second && stroke(x, y, 292.0, 350.0, 121.0)
            };
            let mut stamp = drawing(Shows::Stamp, [200.0, 60.0, 360.0, 170.0], ink);
            stamp.what.stamp = Some([201, 61, 309, 169]);
            let blocks = vec![
                Block::Picture(stamp),
                para("Мастер участка", [60, 98, 140, 110], 11.0),
                para("Н.В.Ветров", [400, 98, 470, 110], 11.0),
                para("Стажёр-моторист", [60, 114, 150, 126], 11.0),
                para("О.Л.Зимин", [400, 114, 470, 126], 11.0),
            ];
            written_as(blocks, Quality::default()).1.join("|").matches("[подпись]").count()
        };
        assert_eq!((said(true), said(false)), (2, 1));
        // A mark right between two rows answers for one of them.
        let list = [para("Н.В.Ветров", [400, 98, 470, 110], 11.0), para("О.Л.Зимин", [400, 112, 470, 124], 11.0)];
        let mut near = Vec::new();
        texts(&list, &mut near);
        let l =
            Label { kind: Shows::Signature, at: [316, 98, 375, 124], said: String::new(), doubt: false, middle: false };
        assert_eq!(row_of(&l, &rows(&near)), Some(0));
    }

    #[test]
    fn a_row_knows_the_rooms_to_sign_in() {
        let list = [
            para("Мастер участка", [60, 100, 140, 112], 11.0),
            para("Н.В.Ветров", [400, 100, 470, 112], 11.0),
            // A number is no post, and a name is none either.
            para("Тел: 12", [60, 130, 140, 142], 11.0),
            para("О.Л.Зимин", [400, 130, 470, 142], 11.0),
            para("П.С.Ветров", [128, 160, 198, 172], 11.0),
            para("В.И.Лапин", [400, 160, 470, 172], 11.0),
        ];
        let mut near = Vec::new();
        texts(&list, &mut near);
        let rooms: Vec<_> = rows(&near).into_iter().map(|r| r.signs).collect();
        assert_eq!(rooms, [vec![(140.0, 400.0)], vec![], vec![(-22.0, 128.0), (250.0, 400.0)]]);
    }

    #[test]
    fn no_mark_stands_inside_of_another() {
        let label = |kind, said: &str, at| Label { kind, at, said: said.into(), doubt: false, middle: false };
        let put = |l: &Label| {
            let Block::Para(mut p) = para("Врач [рукописный текст] здоров", [40, 100, 240, 112], 11.0)
            else {
                panic!()
            };
            into_row(&mut p, l);
            text_of(&p)
        };
        // Whatever the place, the brackets stay whole.
        for x in (40..240).step_by(10) {
            let sign = put(&label(Shows::Signature, "[подпись]", [x, 100, x + 4, 112]));
            let unread = put(&label(Shows::Unread, "[неразборчиво]", [x, 100, x + 4, 112]));
            for t in [sign, unread] {
                assert!(!MARK.replace_all(&t, "").contains(['[', ']']), "{t}");
            }
        }
    }

    #[test]
    fn a_doctors_stamp_drawn_around_its_letters_is_counted() {
        let made = |size: f32| {
            let blocks = vec![
                Block::Picture(thing(Shows::Hand, [372.0, 565.0, 490.0, 601.0])),
                para(FIRST, [40, 120, 290, 134], 11.0),
                para("ТЕРАПЕВТ", [414, 575, 450, 580], size),
                para("ВЕТРОВ А.Б.", [406, 584, 456, 589], size),
            ];
            let (_, texts, stamps) = written(blocks);
            (texts.iter().any(|t| t.contains("ВЕТРОВ")), stamps.len())
        };
        assert_eq!(made(6.0), (false, 1));
        assert_eq!(made(11.0), (true, 0));
    }

    #[test]
    fn a_doctors_stamp_is_counted_and_not_read() {
        let made = |size: f32| {
            let words =
                vec![para("ТЕРАПЕВТ", [410, 560, 450, 566], size), para("ВЕТРОВ А.Б.", [404, 570, 456, 576], size)];
            let mut stamp = table(vec![vec![words]], true);
            if let Block::Table(t) = &mut stamp {
                (t.widths, t.heights) = (vec![110.0], vec![30.0]);
            }
            let (_, texts, stamps) = written(vec![para(FIRST, [40, 120, 290, 134], 11.0), stamp]);
            (texts.len(), stamps.len())
        };
        assert_eq!(made(6.0), (1, 1));
        // As large as the text it is a part of the paper.
        assert_eq!(made(11.0).1, 0);
    }

    #[test]
    fn numbers_and_heads_of_following_pages_are_left_out() {
        let page = |n: i16| {
            let blocks = vec![
                para("ООО «Вереск» - Отчёт", [60, 40, 200, 50], 9.0),
                para(&format!("Глава {n}. Склад."), [60, 200, 300, 212], 11.0),
                para(&format!("Страница {n} из 2"), [260, 800, 330, 810], 9.0),
            ];
            Page {
                width: 595.0,
                height: 842.0,
                quality: Quality::Seen,
                blocks: Some((blocks, [40.0; 4])),
                ..Page::default()
            }
        };
        let (pkg, _, gone, _) = traced_as(&[page(1), page(2)], Form::Text, Take::Auto);
        let texts: Vec<String> =
            pkg.paragraphs().unwrap().into_iter().map(|p| p.text).filter(|t| !t.is_empty()).collect();
        assert_eq!(texts, ["ООО «Вереск» - Отчёт", "Глава 1. Склад.", "Глава 2. Склад."]);
        assert!(gone.len() == 3 && gone.iter().all(|l| l.kind == Left::Caption));
    }

    #[test]
    fn justified_text_under_a_heading_is_not_centred() {
        let mut blocks = vec![
            para("1. ПРЕДМЕТ", [240, 80, 350, 92], 11.0),
            para("1.1. Подрядчик обязуется выполнить работы.", [60, 100, 530, 140], 11.0),
            para("1.2. Заказчик обязуется их принять.", [60, 142, 530, 154], 11.0),
        ];
        for (b, align) in blocks.iter_mut().zip([Align::Center, Align::Left, Align::Both]) {
            if let Block::Para(p) = b {
                p.align = align;
            }
        }
        centred(&mut blocks);
        let middle = |b: &Block| matches!(b, Block::Para(p) if p.align == Align::Center);
        assert_eq!(blocks.iter().map(middle).collect::<Vec<_>>(), [true, false, false]);
    }

    #[test]
    fn the_head_of_a_table_goes_into_its_columns() {
        let cell = |text: &str, x: i16, y: i16| vec![para(text, [x, y, x + 60, y + 10], 9.0)];
        let mut marks = table(
            vec![
                vec![vec![], cell("/ за курс", 300, 102), vec![]],
                vec![cell("Навигация", 44, 120), cell("136/4", 300, 120), cell("8 (восемь)", 550, 120)],
                vec![cell("Такелаж", 44, 140), cell("52/2", 300, 140), cell("зачтено", 550, 140)],
            ],
            true,
        );
        if let Block::Table(t) = &mut marks {
            t.widths = vec![250.0, 250.0, 100.0];
        }
        let mut head = para("Предметы\tЧасы\tОтметки", [44, 88, 590, 98], 9.0);
        if let Block::Para(p) = &mut head {
            p.tabs =
                [260.0, 510.0].map(|at| Tab { at, kind: TabKind::Left, leader: crate::blocks::Leader::None }).to_vec();
        }
        let mut blocks = vec![head, marks];
        head_rows(&mut blocks);
        let [Block::Table(t)] = &blocks[..] else { panic!("the row did not go into the table") };
        let said: Vec<String> = t.rows[0].iter().map(|c| c.blocks.iter().map(twice::text).collect()).collect();
        assert_eq!(said, ["Предметы", "Часы/ за курс", "Отметки"]);
    }

    #[test]
    fn of_two_languages_one_stays_with_all_that_only_the_other_has() {
        let half = |x: i16, lines: &[&str]| -> Vec<Block> {
            let line = |(i, t): (usize, &&str)| {
                let y = 100 + 20 * i as i16;
                para(t, [x, y, x + 220, y + 12], 11.0)
            };
            lines.iter().enumerate().map(line).collect()
        };
        let be = [
            "ПАСВЕДЧАННЕ АБ НАРАДЖЭННІ",
            "Верасава Паліна Дзянісаўна нарадзілася 9 красавіка 2016 г.",
            "Месца рэгістрацыі: аддзел загса адміністрацыі г. Сасновец",
            "аб чым зроблены запіс № 137",
            "Копия выдана 5 мая 2020 г.",
        ];
        let ru = [
            "СВИДЕТЕЛЬСТВО О РОЖДЕНИИ",
            "Вересова Полина Денисовна родилась 9 апреля 2016 г.",
            "Место регистрации: отдел загса администрации г. Сосновец",
            "о чём произведена запись № \u{E0F2}\u{E0F2}",
        ];
        let page = |left: &[&str], right: &[&str]| {
            let blocks = vec![table(vec![vec![half(40, left), half(300, right)]], false)];
            let blocks = Some((blocks, [40.0; 4]));
            Page { width: 595.0, height: 842.0, quality: Quality::Seen, blocks, ..Page::default() }
        };
        let made = |page: Page, take: Take| {
            let (pkg, origins, left_out, langs) = traced_as(&[page], Form::Text, take);
            let paras = pkg.paragraphs().unwrap().into_iter().zip(origins);
            let texts: Vec<(String, bool)> =
                paras.map(|(p, o)| (p.text, o.doubt)).filter(|p| !p.0.is_empty()).collect();
            (texts, left_out, langs)
        };
        let (texts, left_out, langs) = made(page(&be, &ru), Take::Auto);
        let said: Vec<&str> = texts.iter().map(|t| t.0.as_str()).collect();
        // The number comes from the other half and is marked, and so is what only the other half has.
        let place = format!("{} о чём произведена запись № 137", ru[2]);
        assert_eq!(said, [ru[0], ru[1], place.as_str(), be[4]]);
        assert!(texts[2].1 && !texts[1].1);
        let langs = langs.unwrap();
        assert_eq!((langs.found, langs.taken), (vec![Lang::Be, Lang::Ru], Some(Lang::Ru)));
        assert!(!left_out.is_empty() && left_out.iter().all(|l| l.kind == Left::Language));
        assert!(left_out[0].place.is_some_and(|p| p[0] < 0.1 && p[2] < 0.5));

        let (texts, _, langs) = made(page(&be, &ru), Take::Only(Lang::Be));
        assert_eq!((texts.len(), langs.unwrap().taken), (4, Some(Lang::Be)));
        let (texts, left_out, langs) = made(page(&be, &ru), Take::Both);
        assert_eq!((texts.len(), left_out.len(), langs.unwrap().taken), (8, 0, None));

        let other = ["ДОГОВОР АРЕНДЫ ГАРАЖА", "Плата 240 рублей вносится до пятого числа", "Споры решаются в суде"];
        let (texts, _, langs) = made(page(&be, &other), Take::Auto);
        assert_eq!((texts.len(), langs), (8, None));
    }

    #[test]
    fn labels_of_a_passport_are_said_once_and_values_stay() {
        let rows = [
            "Фамилия / Surname",
            "ЛУГОВЕЦ / LUHAVETS",
            "Дата рождения / Date of birth",
            "07.11.1989",
            "Место рождения / Place of birth",
            "Г. СОСНОВЕЦ / SOSNOVETS",
        ];
        let made = |rows: &[&str], take: Take| {
            let line = |(i, t): (usize, &&str)| para(t, [40, 100 + 20 * i as i16, 260, 112 + 20 * i as i16], 11.0);
            let blocks = Some((rows.iter().enumerate().map(line).collect(), [40.0; 4]));
            let page = Page { width: 595.0, height: 842.0, quality: Quality::Seen, blocks, ..Page::default() };
            let (pkg, _, left_out, langs) = traced_as(&[page], Form::Text, take);
            let texts: Vec<String> = pkg.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
            (texts.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>(), left_out.len(), langs)
        };
        let (texts, left_out, langs) = made(&rows, Take::Auto);
        let value = |label: &str, n: usize| format!("{label}: {}", rows[n]);
        assert_eq!(texts, [value("Фамилия", 1), value("Дата рождения", 3), value("Место рождения", 5)]);
        assert_eq!((left_out, langs.unwrap().taken), (1, Some(Lang::Ru)));
        let (texts, _, langs) = made(&rows, Take::Only(Lang::En));
        assert_eq!(texts[0], value("Surname", 1));
        assert_eq!(langs.unwrap().taken, Some(Lang::En));
        assert_eq!(made(&rows, Take::Both).0[0], value(rows[0], 1));
        // Two such rows prove nothing.
        assert_eq!(made(&rows[..4], Take::Auto).0, rows[..4]);
    }

    #[test]
    fn a_table_stays_and_a_picture_goes_into_its_cell() {
        let one = |t: &str, y: i16| vec![para(t, [45, y, 100, y + 12], 9.0)];
        let cells = vec![vec![one("Сумма", 103), one("Подпись", 103)], vec![one("Итого", 123), vec![]]];
        let blocks = vec![Block::Picture(thing(Shows::Picture, [300.0, 122.0, 360.0, 138.0])), table(cells, true)];
        let (pkg, texts, _) = written(blocks);
        assert_eq!(texts, ["Сумма", "Подпись", "Итого", "[логотип/картинка]"]);
        assert_eq!(xml(&pkg).matches("<w:tc>").count(), 4);
    }

    #[test]
    fn one_font_and_two_sizes_are_left() {
        let long = "Обычный текст документа, которого больше всего";
        let blocks = [(long, 11.2), ("Мелкая строка", 7.9), ("Обычная строка", 10.4), ("Название", 19.3)];
        let middle = |(b, n): (&(&str, f32), i16)| {
            let mut p = para(b.0, [40, n * 30, 300, n * 30 + 12], b.1);
            if let (Block::Para(p), true) = (&mut p, b.1 > 15.0) {
                p.align = Align::Center;
            }
            p
        };
        let (pkg, ..) = written(blocks.iter().zip(1..).map(middle).collect());
        let xml = xml(&pkg);
        let all = |start: &str| {
            let mut own: Vec<&str> = xml.split(start).skip(1).filter_map(|t| t.split('"').next()).collect();
            own.sort_unstable();
            own.dedup();
            own.into_iter().map(String::from).collect::<Vec<_>>()
        };
        assert_eq!((all("<w:sz w:val=\""), all("w:ascii=\"")), (vec!["24".into(), "28".into()], vec![FONT.into()]));
    }
}
