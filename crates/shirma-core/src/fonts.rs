//! Fonts of a PDF under the names Word knows, and how tall their lines are.
//!
//! Only fonts that come with Windows or Office are named: with any other name Word would pick a substitute itself.

use crate::widths::{TIMES_ITALIC, WIDTHS};

pub(crate) struct Face {
    pub name: &'static str,
    /// Pieces of a name in the file, in small letters without spaces.
    known: &'static [&'static str],
    /// Height of a line and its part under the letters' base, against the size of the font.
    pub line: f32,
    pub below: f32,
}

const fn face(name: &'static str, line: f32, below: f32, known: &'static [&'static str]) -> Face {
    Face { name, known, line, below }
}

/// The more exact name goes first: «arialnarrow» before «arial».
const FACES: &[Face] = &[
    face("Arial Narrow", 1.149, 0.212, &["arialnarrow", "liberationsansnarrow", "helveticanarrow"]),
    face("Arial Black", 1.41, 0.31, &["arialblack"]),
    face(
        "Courier New",
        1.133,
        0.3,
        &["courier", "liberationmono", "cousine", "nimbusmono", "freemono", "cmtt", "sftt"],
    ),
    face("Consolas", 1.171, 0.257, &["consolas", "inconsolata"]),
    face("Lucida Console", 1.0, 0.211, &["lucidaconsole", "dejavusansmono", "menlo", "monaco"]),
    face("Calibri Light", 1.22, 0.25, &["calibrilight", "calibri-light"]),
    face("Calibri", 1.22, 0.25, &["calibri", "carlito", "lato", "ptsans"]),
    face("Cambria Math", 1.17, 0.222, &["cambriamath"]),
    face(
        "Cambria",
        1.172,
        0.222,
        &["cambria", "caladea", "notoserif", "ptserif", "merriweather", "charter", "sourceserif"],
    ),
    face("Verdana", 1.215, 0.21, &["verdana", "dejavusans", "bitstreamvera"]),
    face("Tahoma", 1.207, 0.207, &["tahoma"]),
    face("Trebuchet MS", 1.16, 0.222, &["trebuchet"]),
    face(
        "Segoe UI Symbol",
        1.33,
        0.251,
        &["segoeuisymbol", "opensymbol", "zapfdingbats", "msgothic", "notosanssymbols"],
    ),
    face("Segoe UI", 1.33, 0.251, &["segoeui"]),
    face("Century Gothic", 1.226, 0.22, &["centurygothic"]),
    face("Franklin Gothic Medium", 1.132, 0.216, &["framd", "franklingothicmedium"]),
    face("Impact", 1.22, 0.21, &["impact"]),
    face("Comic Sans MS", 1.393, 0.291, &["comicsans"]),
    face("Candara", 1.22, 0.25, &["candara"]),
    face("Corbel", 1.22, 0.25, &["corbel"]),
    face("Constantia", 1.22, 0.25, &["constantia"]),
    face("Palatino Linotype", 1.35, 0.283, &["palatino", "pagella", "palladio", "bookantiqua"]),
    face("Garamond", 1.125, 0.263, &["garamond"]),
    face("Book Antiqua", 1.24, 0.27, &["bookantiqua"]),
    face("Bookman Old Style", 1.17, 0.24, &["bookman"]),
    face("Century Schoolbook", 1.2, 0.22, &["centuryschoolbook"]),
    face("Georgia", 1.136, 0.219, &["georgia"]),
    face("Times New Roman", 1.149, 0.216, &["times", "liberationserif", "tinos", "nimbusrom", "termes", "freeserif"]),
    face("Arial", 1.149, 0.212, &["arial", "helvetica", "liberationsans", "arimo", "nimbussan", "freesans"]),
];

const SERIF: &[&str] = &[
    "serif",
    "roman",
    "cmr",
    "cmb",
    "cmti",
    "cmmi",
    "cmsy",
    "lmroman",
    "sfrm",
    "minion",
    "antiqua",
    "caslon",
    "didot",
    "albertina",
];

/// `flags` are those of a PDF: 1 is a font of equal widths, 2 has serifs.
pub(crate) fn from_file(name: &str, flags: i32) -> &'static str {
    let name: String = name.to_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '_').collect();
    let own = |f: &&Face| f.known.iter().any(|k| name.contains(k));
    if let Some(f) = FACES.iter().find(own) {
        return f.name;
    }
    let sans = name.contains("sans") || name.contains("gothic");
    if flags & 1 != 0 || name.contains("mono") {
        "Courier New"
    } else if !sans && (flags & 2 != 0 || SERIF.iter().any(|s| name.contains(s))) {
        "Times New Roman"
    } else {
        "Arial"
    }
}

/// Height of a line of this font and its part below the base, both for size 1.
pub(crate) fn line(name: &str) -> (f32, f32) {
    FACES.iter().find(|f| f.name == name).map_or((1.15, 0.215), |f| (f.line, f.below))
}

/// The width of a letter in this font for size 1, if it is known.
pub(crate) fn width(name: &str, bold: bool, ch: char) -> Option<f32> {
    match name {
        "Courier New" | "Lucida Console" => return Some(0.6),
        "Consolas" => return Some(0.55),
        _ => {}
    }
    let code = ch as usize;
    let place = match code {
        0x21..=0x7E => code - 0x21,
        0x410..=0x44F => code - 0x410 + 94,
        _ => return None,
    };
    let own = WIDTHS.iter().find(|w| w.0 == name)?;
    Some(f32::from(own.1[usize::from(bold)][place]) / 1000.0).filter(|w| *w > 0.0)
}

/// The same for slanted letters too.
pub(crate) fn width_of(name: &str, [bold, italic]: [bool; 2], ch: char) -> Option<f32> {
    let upright = width(name, bold, ch)?;
    if !italic || name != "Times New Roman" {
        return Some(upright);
    }
    let code = ch as usize;
    let place = if code < 0x7F { code - 0x21 } else { code - 0x410 + 94 };
    Some(f32::from(TIMES_ITALIC[usize::from(bold)][place]) / 1000.0).filter(|w| *w > 0.0)
}

/// Signs of the picture fonts: files keep them under codes that mean nothing outside the font.
pub(crate) fn sign(code: u32, name: &str) -> Option<char> {
    if !(0xF000..=0xF0FF).contains(&code) {
        return None;
    }
    let name = name.to_lowercase();
    let own = code - 0xF000;
    if name.contains("wingdings") {
        return Some(match own {
            0x6C => '●',
            0x6E => '■',
            0x6F | 0x70 | 0x71 | 0x72 | 0xA8 => '☐',
            0x76 => '❖',
            0xA7 => '▪',
            0xD8 => '➢',
            0xE0 => '→',
            0xFC => '✓',
            0xFB => '✗',
            0xFD | 0x78 => '☒',
            0xFE => '☑',
            _ => '•',
        });
    }
    // Symbol: Latin places hold Greek letters, digits and signs stay.
    const GREEK: &str = "ΑΒΧΔΕΦΓΗΙϑΚΛΜΝΟΠΘΡΣΤΥςΩΞΨΖ";
    const SMALL: &str = "αβχδεφγηιϕκλμνοπθρστυϖωξψζ";
    Some(match own {
        0x41..=0x5A => GREEK.chars().nth((own - 0x41) as usize)?,
        0x61..=0x7A => SMALL.chars().nth((own - 0x61) as usize)?,
        0x2D => '−',
        0x20..=0x40 | 0x5B..=0x5F | 0x7B..=0x7E => char::from_u32(own)?,
        0xA3 => '≤',
        0xA5 => '∞',
        0xA7 => '♣',
        0xAE => '→',
        0xB0 => '°',
        0xB1 => '±',
        0xB3 => '≥',
        0xB4 => '×',
        0xB8 => '÷',
        0xB9 => '≠',
        0xBB => '≈',
        0xD6 => '√',
        0xE5 => '∑',
        _ => '•',
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_files() {
        for (name, flags, wanted) in [
            ("BCDEEE+TimesNewRomanPS-BoldMT", 2, "Times New Roman"),
            ("BAAAAA+LiberationSans", 4, "Arial"),
            ("CAAAAA+Carlito-Bold", 4, "Calibri"),
            ("ArialNarrow,Bold", 4, "Arial Narrow"),
            ("DejaVuSansMono", 5, "Lucida Console"),
            ("XYZABC+Unheard", 2, "Times New Roman"),
            ("XYZABC+Unheard", 4, "Arial"),
            ("CMR10", 6, "Times New Roman"),
        ] {
            assert_eq!(from_file(name, flags), wanted, "{name}");
        }
    }

    #[test]
    fn signs_of_picture_fonts() {
        assert_eq!(sign(0xF0B7, "ABCDEF+SymbolMT"), Some('•'));
        assert_eq!(sign(0xF061, "Symbol"), Some('α'));
        assert_eq!(sign(0xF0FC, "Wingdings-Regular"), Some('✓'));
        assert_eq!(sign(0xE001, "Symbol"), None);
    }
}
