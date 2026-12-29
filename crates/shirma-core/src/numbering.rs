//! Words in automatic numbering: «Статья %1.». They are stored apart from the document text.

use crate::lang::{Lang, like_case};

/// be, ru, uk, en, it.
const LABELS: [[&str; 5]; 6] = [
    ["артыкул", "статья", "стаття", "article", "articolo"],
    ["раздзел", "раздел", "розділ", "section", "sezione"],
    ["глава", "глава", "глава", "chapter", "capo"],
    ["пункт", "пункт", "пункт", "clause", "punto"],
    ["дадатак", "приложение", "додаток", "annex", "allegato"],
    ["табліца", "таблица", "таблиця", "table", "tabella"],
];

fn map(value: &str, word: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            out.push(c);
            out.extend(chars.next_if(char::is_ascii_digit));
        } else if c.is_alphanumeric() {
            let mut w = String::from(c);
            while let Some(c) = chars.next_if(|c| c.is_alphanumeric()) {
                w.push(c);
            }
            out.push_str(&word(&w).unwrap_or_default());
        } else {
            out.push(c);
        }
    }
    out
}

/// For outside eyes: only known words, level numbers and punctuation remain.
pub fn clean(value: &str) -> String {
    map(value, |w| {
        let low = w.to_lowercase();
        // A list marker can be a letter: "o" is a circle in the Courier font.
        (w.chars().count() == 1 || LABELS.iter().flatten().any(|l| *l == low)).then(|| w.to_string())
    })
}

/// For the finished translation: known words in the target language, the rest as it was.
pub fn translate(value: &str, from: Lang, to: Lang) -> String {
    map(value, |w| {
        let low = w.to_lowercase();
        let row = LABELS.iter().find(|r| r[from.column()] == low);
        Some(row.map_or_else(|| w.to_string(), |r| like_case(w, r[to.column()])))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_translated_and_names_removed() {
        assert_eq!(clean("Статья %1."), "Статья %1.");
        assert_eq!(clean("Зуев 77-%1.%2)"), " -%1.%2)");
        assert_eq!(translate("Статья %1.", Lang::Ru, Lang::It), "Articolo %1.");
        assert_eq!(translate("СТАТЬЯ %1", Lang::Ru, Lang::En), "ARTICLE %1");
        assert_eq!(translate("%1.%2.", Lang::Ru, Lang::It), "%1.%2.");
    }
}
