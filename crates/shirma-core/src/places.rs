//! Documents made from a PDF: signatures and stamps stand in fixed places of the page, and the text around them moves
//! when the translation takes fewer or more lines. The wide gaps between the parts of a page take the difference, so
//! that what follows stands where it stood in the original.
use crate::docx::{DocxError, Package, attribute};
use crate::fonts;
use crate::xml::{Scanner, TokenKind, splice};
use std::ops::Range;

const PART: &str = "word/document.xml";
/// A gap that may change, in twentieths of a point, and how small it may become.
const WIDE: f32 = 180.0;
const LEAST: f32 = 100.0;

#[derive(Default)]
struct Line {
    /// The space above: its place in the XML and its value.
    before: Option<(Range<usize>, f32)>,
    indents: [f32; 3],
    /// Height of a line if it is exact, or a share of the height of the font.
    height: Option<f32>,
    share: f32,
    new_page: bool,
    /// Tabs, line breaks and text boxes: the number of lines is not known.
    unsure: bool,
    letters: Vec<(char, f32)>,
    /// The tallest line of its fonts.
    tallest: f32,
    /// Width of the text on its page.
    room: f32,
}

impl Line {
    fn count(&self) -> f32 {
        let (left, right, first) = (self.indents[0], self.indents[1], self.indents[2]);
        let room = self.room - left - right;
        let mut lines = 1.0;
        let mut x = first;
        for word in self.letters.split_inclusive(|(c, _)| matches!(c, ' ' | '-' | '–' | '—')) {
            let whole: f32 = word.iter().map(|(_, w)| w).sum();
            // A space at the end of a line hangs over the margin.
            let solid: f32 = word.iter().filter(|(c, _)| *c != ' ').map(|(_, w)| w).sum();
            if x + solid > room && x > 0.0 {
                lines += 1.0;
                x = 0.0;
            }
            x += whole;
        }
        lines
    }

    fn tall(&self) -> f32 {
        self.height.unwrap_or(self.tallest * self.share)
    }
}

/// Paragraphs outside tables.
fn read(src: &str) -> Option<Vec<Line>> {
    let mut out: Vec<Line> = Vec::new();
    let (mut tables, mut depth, mut waiting) = (0usize, 0usize, 0usize);
    let (mut font, mut size, mut bold) = (String::new(), 0.0f32, false);
    let (mut run, mut text) = (false, false);
    let (mut page, mut margins) = (0.0f32, 0.0f32);
    for t in Scanner::new(src) {
        let t = t.ok()?;
        let open = matches!(t.kind, TokenKind::Open | TokenKind::Empty);
        let number = |key: &str| attribute(src, &t.range, key).and_then(|v| v.parse::<f32>().ok());
        let name = t.name.strip_prefix("w:").unwrap_or("");
        match (name, t.kind) {
            ("tbl", TokenKind::Open) => tables += 1,
            ("tbl", TokenKind::Close) => tables = tables.saturating_sub(1),
            ("pgSz", _) if open => page = number("w")?,
            ("pgMar", _) if open => margins = number("left")? + number("right")?,
            ("cols", _) if open && number("num").is_some_and(|n| n > 1.0) => return None,
            // The properties of a section stand after its text.
            ("sectPr", TokenKind::Close) => {
                out[waiting..].iter_mut().for_each(|l| l.room = page - margins);
                waiting = out.len();
            }
            _ => {}
        }
        if tables > 0 {
            continue;
        }
        if name == "p" {
            match t.kind {
                TokenKind::Open => {
                    depth += 1;
                    if depth == 1 {
                        // Every section begins a new page here.
                        out.push(Line { share: 1.0, new_page: out.len() == waiting, ..Line::default() });
                    }
                }
                TokenKind::Close => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        let Some(line) = out.last_mut().filter(|_| depth > 0) else { continue };
        match (name, t.kind) {
            _ if depth > 1 => line.unsure = true,
            ("r", TokenKind::Open) => {
                (run, bold, size) = (true, false, 20.0);
                font.clear();
            }
            ("r", TokenKind::Close) => run = false,
            ("spacing", _) if open && !run => {
                line.before = crate::xml::attributes(src, t.range.clone())
                    .into_iter()
                    .find(|(k, _)| *k == "w:before")
                    .and_then(|(_, r)| src[r.clone()].parse().ok().map(|v| (r, v)));
                let value = number("line").unwrap_or(240.0);
                if attribute(src, &t.range, "lineRule") == Some("exact") {
                    line.height = Some(value);
                } else {
                    line.share = value / 240.0;
                }
            }
            ("ind", _) if open => {
                line.indents = ["left", "right", "firstLine"].map(|k| number(k).unwrap_or(0.0));
                line.indents[2] -= number("hanging").unwrap_or(0.0);
            }
            ("pageBreakBefore", _) => line.new_page = true,
            ("tab" | "br", _) if run => line.unsure = true,
            ("rFonts", _) if open && run => font = attribute(src, &t.range, "ascii").unwrap_or("").to_string(),
            ("b", _) if open && run => bold = !matches!(attribute(src, &t.range, "val"), Some("0" | "false")),
            ("sz", _) if open && run => size = number("val").unwrap_or(20.0),
            ("t", TokenKind::Open) => text = true,
            ("t", TokenKind::Close) => text = false,
            (_, TokenKind::Text) if text && run => {
                // Half-points are ten twentieths.
                let size = size * 10.0;
                line.tallest = line.tallest.max(fonts::line(&font).0 * size);
                let width = |c: char| fonts::width(&font, bold, c).unwrap_or(if c == ' ' { 0.25 } else { 0.5 }) * size;
                line.letters.extend(crate::xml::unescape(&src[t.range]).chars().map(|c| (c, width(c))));
            }
            _ => {}
        }
    }
    Some(out)
}

pub(crate) fn keep(new: &mut Package, original: &Package) -> Result<(), DocxError> {
    let (Ok(old), Ok(src)) = (original.part_str(PART), new.part_str(PART)) else { return Ok(()) };
    // Only the program itself writes this in front of every paragraph and puts pictures at places of the page.
    let made = |s: &str| {
        s.contains("<wp:positionV relativeFrom=\"page\">")
            && s.matches("<w:widowControl w:val=\"0\"/>").count() * 10 >= s.matches("</w:p>").count() * 9
    };
    if !made(old) {
        return Ok(());
    }
    let (Some(before), Some(after)) = (read(old), read(src)) else { return Ok(()) };
    if before.len() != after.len() {
        return Ok(());
    }
    let mut edits = Vec::new();
    let mut owed = 0.0f32;
    for (b, a) in before.iter().zip(&after) {
        if a.new_page {
            owed = 0.0;
        } else if let Some((range, gap)) = a.before.as_ref().filter(|(_, gap)| *gap >= WIDE && owed.abs() > 40.0) {
            let wanted = (gap + owed).max(LEAST);
            owed -= wanted - gap;
            edits.push((range.clone(), format!("{wanted:.0}")));
        }
        if !b.unsure && !a.unsure && b.room > 0.0 {
            owed += (b.count() - a.count()) * b.tall();
        }
    }
    if !edits.is_empty() {
        let text = splice(src, edits);
        new.set(PART, text.into_bytes());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(first: &str, gap: u32) -> String {
        let p = |before: u32, text: &str, extra: &str| {
            format!(
                "<w:p><w:pPr><w:widowControl w:val=\"0\"/><w:spacing w:before=\"{before}\" w:after=\"0\" w:line=\"240\" w:lineRule=\"exact\"/></w:pPr>{extra}<w:r><w:rPr><w:rFonts w:ascii=\"Arial\"/><w:sz w:val=\"20\"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"
            )
        };
        let picture = "<w:r><wp:positionV relativeFrom=\"page\"></wp:positionV></w:r>";
        format!(
            "<w:document>{}{}{}<w:sectPr><w:pgSz w:w=\"5000\"/><w:pgMar w:left=\"500\" w:right=\"500\"/></w:sectPr></w:document>",
            p(0, "a", picture),
            p(80, first, ""),
            p(gap, "Signature", "")
        )
    }

    fn package(text: &str) -> Package {
        let mut p = Package { entries: vec![], apart: false };
        p.add(PART, text.as_bytes().to_vec());
        p
    }

    #[test]
    fn a_wide_gap_takes_the_lines_the_translation_saved_or_added() {
        let (long, short) = ("words and words ".repeat(8), "words and words ".repeat(5));
        for (old, new, gap) in [(&long, &short, 540), (&short, &long, 100), (&long, &long, 300)] {
            let original = package(&body(old, 300));
            let mut out = package(&body(new, 300));
            keep(&mut out, &original).unwrap();
            assert_eq!(out.part_str(PART).unwrap(), body(new, gap));
        }
        // A narrow gap is a part of the text and stays.
        let mut out = package(&body(&short, 90));
        keep(&mut out, &package(&body(&long, 90))).unwrap();
        assert_eq!(out.part_str(PART).unwrap(), body(&short, 90));
    }
}
