//! Forms with a square for every letter: «Зав. № | 3 | 0 | 0 | 0 |» is one line of text. And the bars of printed codes,
//! which look like short lines to write on.

use super::{has_text, text_of, together};
use crate::blocks::{Block, Cell, Para, Run, Table};

/// A square is about as wide as it is high.
const WIDEST: f32 = 26.0;

/// What stands on the page, and whether it was a row of squares.
struct Piece {
    block: Block,
    /// The squares as text. The block stays as it was until it is known that they say something.
    text: Option<Para>,
}

/// Rows of squares with single letters become text, together with the words beside them.
pub(super) fn lines(blocks: Vec<Block>) -> Vec<Block> {
    joined(blocks).0
}

/// The second is true if the blocks have such a line.
fn joined(blocks: Vec<Block>) -> (Vec<Block>, bool) {
    let mut found = false;
    let mut pieces: Vec<Piece> = Vec::new();
    for b in blocks {
        let Block::Table(mut t) = b else {
            pieces.push(Piece { block: b, text: None });
            continue;
        };
        if let Some(text) = squares(&t) {
            pieces.push(Piece { block: Block::Table(t), text: Some(text) });
            continue;
        }
        let mut with: Vec<bool> = Vec::new();
        for row in &mut t.rows {
            let mut any = false;
            for c in row {
                let (own, squares) = joined(std::mem::take(&mut c.blocks));
                c.blocks = own;
                any |= squares;
            }
            with.push(any);
        }
        found |= with.contains(&true);
        pieces.extend(apart(t, &with).into_iter().map(|block| Piece { block, text: None }));
    }
    let mut out: Vec<Block> = Vec::new();
    let mut rest = pieces.into_iter().peekable();
    while let Some(first) = rest.next() {
        // An empty paragraph between two groups of squares was only room.
        let mut group = vec![first];
        while let Some(next) = rest.peek() {
            let last = group.iter().rev().find_map(line_of);
            let empty = matches!(&next.block, Block::Para(_)) && !has_text(&next.block);
            let near = match (last, line_of(next)) {
                (Some(a), Some(b)) => level(a, b),
                (Some(_), None) => empty,
                _ => false,
            };
            if !near {
                break;
            }
            group.extend(rest.next());
        }
        let letters: String = group.iter().filter_map(|p| p.text.as_ref()).map(text_of).collect();
        if !says_something(&letters) {
            out.extend(group.into_iter().map(|p| p.block));
            continue;
        }
        found = true;
        out.extend(one(group.iter().filter_map(line_of).cloned().collect()).map(Block::Para));
    }
    (out, found)
}

/// The piece as a line of text, if it is one.
fn line_of(p: &Piece) -> Option<&Para> {
    match (&p.text, &p.block) {
        (Some(text), _) => Some(text),
        (None, Block::Para(own)) if has_text(&p.block) && own.origin.at.is_some() => Some(own),
        _ => None,
    }
}

/// Do two lines stand beside each other? Words in squares are a little higher than those before them.
fn level(a: &Para, b: &Para) -> bool {
    let (Some(a), Some(b)) = (a.origin.at, b.origin.at) else { return false };
    let common = a[3].min(b[3]) - a[1].max(b[1]);
    let low = (a[3] - a[1]).min(b[3] - b[1]);
    let high = (a[3] - a[1]).max(b[3] - b[1]);
    common * 5 >= low * 3 && high <= low * 5 / 2 && (a[2] <= b[0] + 2 || b[2] <= a[0] + 2)
}

/// Lines beside each other as one, from left to right.
fn one(mut list: Vec<Para>) -> Option<Para> {
    list.sort_by_key(|p| p.origin.at.map_or(0, |a| a[0]));
    let mut list = list.into_iter();
    let mut out = list.next()?;
    for p in list {
        out.origin.at = out.origin.at.zip(p.origin.at).map(|(a, b)| together(a, b));
        out.origin.doubt |= p.origin.doubt;
        if let Some(r) = out.runs.last_mut() {
            r.text.truncate(r.text.trim_end().len());
            r.text.push(' ');
        }
        out.runs.extend(p.runs);
    }
    Some(out)
}

/// The letters of a table that is one row of squares. Empty ones between them are a space.
fn squares(t: &Table) -> Option<Para> {
    let [row] = &t.rows[..] else { return None };
    let high = t.heights.first().copied().unwrap_or(0.0);
    let ruled = |c: &Cell| c.span <= 1 && c.borders.iter().all(Option::is_some);
    if t.widths.iter().any(|w| *w > WIDEST || high > 0.0 && *w > 2.0 * high) || !row.iter().all(ruled) {
        return None;
    }
    let mut out: Option<Para> = None;
    let mut blank = false;
    for c in row {
        let mut full = c.blocks.iter().filter(|b| has_text(b));
        let letter = match (full.next(), full.next()) {
            (None, _) => {
                blank = true;
                continue;
            }
            (Some(Block::Para(p)), None) => p,
            _ => return None,
        };
        let text = text_of(letter);
        let mut chars = text.trim().chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else { return None };
        // A box to tick is no letter.
        if !ch.is_alphanumeric() && !matches!(ch, '.' | ',' | '-' | '–' | '/' | ':' | '№' | '\'' | '’') {
            return None;
        }
        match &mut out {
            None => {
                let style = letter.runs.iter().find(|r| !r.text.trim().is_empty())?.style.clone();
                out = Some(Para { runs: vec![Run { text: ch.into(), style }], ..letter.clone() });
            }
            Some(p) => {
                p.origin.at = p.origin.at.zip(letter.origin.at).map(|(a, b)| together(a, b));
                p.origin.doubt |= letter.origin.doubt;
                if let Some(r) = p.runs.last_mut() {
                    r.text.extend(blank.then_some(' '));
                    r.text.push(ch);
                }
            }
        }
        blank = false;
    }
    out
}

/// Not one letter alone, not the numbers of columns «1 2 3 4» and not the marks «X X X».
fn says_something(text: &str) -> bool {
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphanumeric()).collect();
    let marks = !letters.iter().any(char::is_ascii_digit) && letters.windows(2).all(|w| w[0] == w[1]);
    let count = letters.len() > 2 && letters.windows(2).all(|w| w[1] as u32 == w[0] as u32 + 1);
    letters.len() > 1 && !marks && !count
}

/// A table without rules only set things side by side: a row of it with squares is a line of its own.
fn apart(mut t: Table, with: &[bool]) -> Vec<Block> {
    let free = |c: &Cell| c.borders.iter().all(Option::is_none) && c.merge.is_none();
    if !with.contains(&true) || !t.rows.iter().flatten().all(free) {
        return vec![Block::Table(t)];
    }
    let all = std::mem::take(&mut t.rows);
    let part = |rows: &mut Vec<Vec<Cell>>, heights: &mut Vec<f32>| {
        let (rows, heights) = (std::mem::take(rows), std::mem::take(heights));
        (!rows.is_empty())
            .then(|| Block::Table(Table { rows, heights, widths: t.widths.clone(), at: None, ..t.clone() }))
    };
    let mut out: Vec<Block> = Vec::new();
    let (mut rows, mut heights) = (Vec::new(), Vec::new());
    for (n, row) in all.into_iter().enumerate() {
        let full: Vec<&Block> = row.iter().flat_map(|c| &c.blocks).filter(|b| has_text(b)).collect();
        let list: Option<Vec<&Para>> =
            full.iter().map(|b| if let Block::Para(p) = b { Some(p) } else { None }).collect();
        let line = list.filter(|l| with[n] && l.windows(2).all(|w| level(w[0], w[1])));
        match line.and_then(|l| one(l.into_iter().cloned().collect())) {
            Some(p) => {
                out.extend(part(&mut rows, &mut heights));
                out.push(Block::Para(p));
            }
            None => {
                heights.push(t.heights.get(n).copied().unwrap_or(0.0));
                rows.push(row);
            }
        }
    }
    out.extend(part(&mut rows, &mut heights));
    out
}

/// The bars of a printed code are short lines one upon the other, which no lines to write on are. They go, and with
/// them the rows and columns that stood only for them.
pub(super) fn without_codes(blocks: Vec<Block>) -> Vec<Block> {
    const LONGEST: i16 = 24;
    const NEAR: i16 = 60;
    const LEAST: usize = 5;
    fn bars(blocks: &[Block], out: &mut Vec<[i16; 4]>) {
        for b in blocks {
            match b {
                Block::Para(p) if is_line(p) => out.extend(p.origin.at.filter(|a| a[2] - a[0] <= LONGEST)),
                Block::Table(t) => t.rows.iter().flatten().for_each(|c| bars(&c.blocks, out)),
                _ => {}
            }
        }
    }
    let mut all = Vec::new();
    bars(&blocks, &mut all);
    let near = |a: &[i16; 4], b: &[i16; 4]| (a[0] - b[0]).abs() < NEAR && (a[1] - b[1]).abs() < NEAR;
    let over = |a: &[i16; 4], b: &[i16; 4]| a != b && a[0] < b[2] && b[0] < a[2] && a[1] < b[3] - 1 && b[1] < a[3] - 1;
    let code = |a: &[i16; 4]| {
        let around: Vec<&[i16; 4]> = all.iter().filter(|b| near(a, b)).collect();
        around.len() >= LEAST && around.iter().any(|b| around.iter().any(|c| over(b, c)))
    };
    let codes: Vec<[i16; 4]> = all.iter().filter(|a| code(a)).copied().collect();
    if codes.is_empty() { blocks } else { cleared(blocks, &codes) }
}

/// Only a line to write on.
fn is_line(p: &Para) -> bool {
    let text = text_of(p);
    text.contains('\t') && text.trim().is_empty()
}

fn cleared(blocks: Vec<Block>, codes: &[[i16; 4]]) -> Vec<Block> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Para(p) if is_line(&p) && p.origin.at.is_some_and(|a| codes.contains(&a)) => {}
            Block::Table(mut t) => {
                let had = t.rows.iter().flatten().any(|c| c.blocks.iter().any(has_text));
                t.rows.iter_mut().flatten().for_each(|c| c.blocks = cleared(std::mem::take(&mut c.blocks), codes));
                if t.rows.iter().flatten().all(|c| c.borders.iter().all(Option::is_none) && c.merge.is_none()) {
                    without_empty(&mut t);
                }
                if !had || !t.rows.is_empty() {
                    out.push(Block::Table(t));
                }
            }
            other => out.push(other),
        }
    }
    out
}

fn without_empty(t: &mut Table) {
    let full = |c: &Cell| c.blocks.iter().any(has_text);
    let keep: Vec<bool> = t.rows.iter().map(|r| r.iter().any(full)).collect();
    let mut n = 0..;
    t.heights.retain(|_| n.next().and_then(|n| keep.get(n)).copied().unwrap_or(false));
    let mut n = 0..;
    t.rows.retain(|_| n.next().and_then(|n: usize| keep.get(n)).copied().unwrap_or(false));
    if t.rows.iter().any(|r| r.len() != t.widths.len()) {
        return;
    }
    for n in (0..t.widths.len()).rev() {
        if t.widths.len() > 1 && !t.rows.iter().any(|r| full(&r[n])) {
            let width = t.widths.remove(n);
            // The room goes to the neighbour: what stands to the right keeps its place.
            if n > 0 {
                t.widths[n - 1] += width;
            } else {
                t.left += width;
            }
            t.rows.iter_mut().for_each(|r| drop(r.remove(n)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blocks::{Edge, Origin, Style};

    fn para(text: &str, at: [i16; 4]) -> Block {
        let runs =
            vec![Run { text: text.into(), style: Style { size: 10.0, underline: text == "\t", ..Style::default() } }];
        Block::Para(Para { runs, origin: Origin { at: Some(at), ..Origin::default() }, ..Para::default() })
    }

    /// Squares of 11 points from `left` on; a blank is an empty one.
    fn row(text: &str, left: i16, top: i16) -> Block {
        let cell = |(n, c): (usize, char)| {
            let x = left + 11 * n as i16;
            let blocks = if c == ' ' { vec![] } else { vec![para(&c.to_string(), [x + 2, top, x + 9, top + 15])] };
            Cell { span: 1, blocks, borders: [Some(Edge::THIN); 4], ..Cell::default() }
        };
        let cells: Vec<Cell> = text.chars().enumerate().map(cell).collect();
        let at = Some([f32::from(left), f32::from(top)]);
        Block::Table(Table {
            widths: vec![11.0; cells.len()],
            rows: vec![cells],
            heights: vec![14.0],
            at,
            ..Table::default()
        })
    }

    fn loose(widths: Vec<f32>, rows: Vec<Vec<Vec<Block>>>) -> Block {
        let cell = |blocks| Cell { span: 1, blocks, ..Cell::default() };
        let heights = vec![14.0; rows.len()];
        let rows = rows.into_iter().map(|r| r.into_iter().map(cell).collect()).collect();
        Block::Table(Table { widths, rows, heights, ..Table::default() })
    }

    /// Paragraphs as they are, a table as the texts of its cells.
    fn shown(blocks: &[Block]) -> Vec<String> {
        let own = |b: &Block| match b {
            Block::Para(p) => text_of(p),
            Block::Table(t) => {
                let cell = |c: &Cell| shown(&c.blocks).join("/");
                let row = |r: &Vec<Cell>| r.iter().map(cell).collect::<Vec<_>>().join("|");
                format!("[{}]", t.rows.iter().map(row).collect::<Vec<_>>().join(";"))
            }
            _ => String::new(),
        };
        blocks.iter().map(own).collect()
    }

    #[test]
    fn squares_and_the_words_beside_them_are_one_line() {
        // As a certificate has it: a caption above, then groups of squares in a table without rules.
        let number = vec![row("ШУ", 84, 254), para("", [0; 4]), row("3000", 110, 254)];
        let made = lines(vec![loose(
            vec![82.0, 191.0],
            vec![
                vec![vec![para("дата", [60, 233, 90, 239])], vec![para("основание", [100, 233, 140, 239])]],
                vec![vec![para("Зав. №", [52, 259, 73, 268])], number],
            ],
        )]);
        assert_eq!(shown(&made), ["[дата|основание]", "Зав. № ШУ 3000"]);
        // The words may come after the squares in the file, and empty squares end the line.
        let made = lines(vec![
            row("САРД ОЛЕГ   ", 153, 62),
            para("1. Сдал", [40, 65, 90, 74]),
            para("ниже", [40, 90, 60, 99]),
        ]);
        assert_eq!(shown(&made), ["1. Сдал САРД ОЛЕГ", "ниже"]);
    }

    #[test]
    fn other_tables_stay() {
        for text in ["12345", "XXXX", "7", "    ", "☐☐"] {
            let made = lines(vec![para("Оценка", [40, 65, 90, 74]), row(text, 153, 62)]);
            assert!(matches!(&made[..], [Block::Para(_), Block::Table(_)]), "{text}");
        }
        let Block::Table(mut t) = row("3000", 10, 10) else { panic!() };
        t.widths = vec![40.0; 4];
        assert!(matches!(&lines(vec![Block::Table(t)])[..], [Block::Table(_)]), "wide cells are a table");
    }

    #[test]
    fn the_bars_of_a_code_go_and_lines_to_write_on_stay() {
        let bar = |y: i16| para("\t", [524, y, 546, y + 11]);
        let text = || vec![para("Читать", [390, 445, 507, 453])];
        let table = loose(
            vec![390.0, 132.0, 73.0],
            vec![
                vec![vec![], text(), (0..4).map(|n| bar(440 + 4 * n)).collect()],
                vec![vec![], vec![], vec![bar(456), bar(460)]],
            ],
        );
        assert_eq!(shown(&without_codes(vec![table])), ["[Читать]"]);
        let form = || (0..6).map(|n| para("\t", [524, 100 + 14 * n, 546, 111 + 14 * n])).collect::<Vec<_>>();
        assert_eq!(without_codes(form()).len(), 6);
    }
}
