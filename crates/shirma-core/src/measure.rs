//! How wide the letters of a hard page are against those that Word will use. Every text there has a box of its own, and
//! what is a little too wide goes to another line and over its neighbour.

use crate::pdf::Page;
use crate::{curve, fonts};
use std::collections::{BTreeMap, HashSet};

/// Font, bold, italic, size and the width measured for the whole document.
type Look = (&'static str, bool, bool, u32, u32);

/// Narrow fonts have a narrow font in Word. What is narrow against the plain one is a handwriting, and its letters are
/// as low as they are narrow: they become smaller, down to this.
const HAND: &str = "Arial";
const NARROW: f32 = 0.95;
const SMALLEST: f32 = 0.78;

/// The size that Word writes: halves of a point.
fn written(size: f32) -> f32 {
    ((size * 2.0).round() / 2.0).max(0.5)
}

pub(crate) fn measured(page: &Page) -> Page {
    let mut out = page.clone();
    // The width in the file and in Word, and how many letters.
    let mut sums: BTreeMap<Look, [f32; 3]> = BTreeMap::new();
    let mut add = |look: Look, own: Option<f32>, real: f32| {
        if let Some(own) = own {
            let s = sums.entry(look).or_default();
            *s = [s[0] + real, s[1] + own, s[2] + 1.0];
        }
    };
    let look = |font, bold, italic, size: f32, stretch: f32| {
        (font, bold, italic, (size * 20.0).round() as u32, (stretch * 100.0).round() as u32)
    };
    for (n, g) in page.glyphs.iter().enumerate() {
        let mut real = g.right - g.left;
        if g.italic {
            // Slanted letters reach over their own width: it goes from one letter to the next.
            let next = page.glyphs.get(n + 1).filter(|o| !o.gap && (o.base - g.base).abs() < 0.1 && g.track == 0.0);
            let Some(step) = next.map(|o| o.left - g.left).filter(|s| *s > 0.0 && *s < 1.3 * g.size) else { continue };
            real = real.min(step);
        }
        let own = fonts::width_of(g.font, [g.bold, g.italic], g.ch).map(|w| w * written(g.size));
        add(look(g.font, g.bold, g.italic, g.size, g.stretch), own, real);
    }
    // Letters on a circle keep the rooms that they have between them.
    let bent: HashSet<usize> = curve::chains(&page.loose).into_iter().flat_map(|c| c.letters).collect();
    for l in page.loose.iter().enumerate().filter(|(i, _)| !bent.contains(i)).map(|l| l.1) {
        let s = &l.style;
        let own = fonts::width_of(s.font, [s.bold, s.italic], l.ch).map(|w| w * written(s.size));
        add(look(s.font, s.bold, s.italic, s.size, s.stretch), own, l.width);
    }
    // Stretch, and by how much the letters become smaller.
    let of = |l: &Look| {
        let [real, own, count] = sums.get(l).copied()?;
        if count < 3.0 || own <= 0.0 {
            return None;
        }
        let k = real / own;
        let smaller = if l.0 == HAND && k < NARROW { k.max(SMALLEST) } else { 1.0 };
        let k = (k / smaller).clamp(0.4, 2.5);
        Some((if (k - 1.0).abs() < 0.012 { 1.0 } else { (k * 100.0).floor() / 100.0 }, smaller))
    };
    for g in &mut out.glyphs {
        if let Some((k, smaller)) = of(&look(g.font, g.bold, g.italic, g.size, g.stretch)) {
            (g.stretch, g.size) = (k, g.size * smaller);
        }
    }
    for l in out.loose.iter_mut().enumerate().filter(|(i, _)| !bent.contains(i)).map(|l| l.1) {
        let s = &mut l.style;
        if let Some((k, smaller)) = of(&look(s.font, s.bold, s.italic, s.size, s.stretch)) {
            (s.stretch, s.size) = (k, s.size * smaller);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::tests::{put, sheet};

    fn stretched(font: &'static str, italic: bool, by: f32) -> Page {
        let mut p = sheet();
        put(&mut p, 50.0, 50.0, "Schedule");
        let mut at = 50.0;
        for g in &mut p.glyphs {
            (g.font, g.italic, g.size, g.stretch) = (font, italic, 10.0, 1.07);
            let wide = by * 10.0 * fonts::width_of(font, [false, italic], g.ch).unwrap();
            // A slanted letter hangs over the next one.
            (g.left, g.right) = (at, at + wide + if italic { 0.4 } else { 0.0 });
            at += wide;
        }
        p
    }

    #[test]
    fn slanted_letters_have_their_own_widths() {
        let page = measured(&stretched("Times New Roman", true, 1.0));
        assert!(page.glyphs.iter().all(|g| g.stretch == 1.0 && g.size == 10.0));
    }

    #[test]
    fn a_word_is_as_wide_as_it_was() {
        let page = measured(&stretched("Verdana", false, 0.86));
        assert!(page.glyphs.iter().all(|g| (g.stretch - 0.855).abs() < 0.01 && g.size == 10.0));
    }

    #[test]
    fn letters_of_a_handwriting_become_smaller() {
        let page = measured(&stretched("Arial", false, 0.85));
        assert!(page.glyphs.iter().all(|g| (g.size - 8.5).abs() < 0.01 && g.stretch >= 0.99));
    }
}
