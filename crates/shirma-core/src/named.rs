//! The words that stand in a document in place of what is not text, in the language of the document: whoever
//! translates the document translates them too.

use crate::blocks::Shows;
use crate::lang::Lang;

/// In the order of `Lang::column`: be, ru, uk, en, it.
type Said = [&'static str; 5];

const PICTURE: Said = ["лагатып/малюнак", "логотип/картинка", "логотип/малюнок", "logo/picture", "logo/immagine"];
const SIGNATURE: Said = ["подпіс", "подпись", "підпис", "signature", "firma"];
const HAND: Said = ["рукапісны тэкст", "рукописный текст", "рукописний текст", "handwritten text", "testo manoscritto"];
const UNREAD: Said = ["неразборліва", "неразборчиво", "нерозбірливо", "illegible", "illeggibile"];
const SHEET: Said =
    ["старонка не прачытана", "страница не прочитана", "сторінку не прочитано", "page not read", "pagina non letta"];

/// A round stamp and one with corners.
const STAMPS: [Said; 2] =
    [["пячатка", "печать", "печатка", "stamp", "timbro"], ["штамп", "штамп", "штамп", "stamp", "timbro"]];

/// «[печать]»: a line that a person asks for.
pub(crate) fn stamp(corners: bool, lang: Lang) -> String {
    format!("[{}]", STAMPS[usize::from(corners)][lang.column()])
}

/// «[логотип/картинка]». Nothing for what is left out.
pub(crate) fn label(what: Shows, lang: Lang) -> Option<String> {
    let said = match what {
        Shows::Decoration | Shows::Stamp | Shows::Line | Shows::Frame | Shows::Melted => return None,
        Shows::Tick(on) => return Some(if on { "☒" } else { "☐" }.into()),
        Shows::Picture => PICTURE,
        Shows::Signature => SIGNATURE,
        Shows::Hand => HAND,
        Shows::Unread => UNREAD,
        Shows::Sheet => SHEET,
    };
    Some(format!("[{}]", said[lang.column()]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_decoration_and_a_stamp_have_no_name() {
        for lang in crate::lang::LANGS {
            for what in [Shows::Picture, Shows::Signature, Shows::Hand, Shows::Unread, Shows::Tick(true), Shows::Sheet]
            {
                assert!(label(what, lang).is_some_and(|l| !l.is_empty()));
            }
            assert!(label(Shows::Decoration, lang).is_none() && label(Shows::Stamp, lang).is_none());
        }
        assert_eq!(label(Shows::Picture, Lang::Ru).unwrap(), "[логотип/картинка]");
    }
}
