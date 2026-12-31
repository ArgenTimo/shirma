//! Text boxes on the way to the translator and back: on the page in the file that is sent, in the drawing again in
//! the finished document.

use shirma_core::docx::{Entry, Package};
use shirma_core::hide::{self, Hidden};
use shirma_core::lang::Lang;
use shirma_core::restore::{self, Mode, NoPhrases, Restored, Source};
use shirma_core::rules::{Finding, Kind};
use shirma_core::sanitize::sanitize;

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
    xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
    xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
    xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
    xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\" \
    xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\"";
const A: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\"";

fn package(body: &str) -> Package {
    let e = |n: &str, d: String| Entry { name: n.into(), data: d.into_bytes() };
    Package {
        apart: false,
        entries: vec![
            e("[Content_Types].xml", "<Types><Default Extension=\"png\" ContentType=\"image/png\"/></Types>".into()),
            e("word/document.xml", format!("<w:document {NS}><w:body>{body}<w:sectPr/></w:body></w:document>")),
            e("word/_rels/document.xml.rels", "<Relationships/>".into()),
            e("word/settings.xml", "<w:settings/>".into()),
        ],
    }
}

fn p(text: &str) -> String {
    format!("<w:p><w:pPr><w:jc w:val=\"left\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>")
}

fn drawing(content: &str) -> String {
    format!(
        "<w:drawing><wp:anchor><wp:positionH><wp:posOffset>628650</wp:posOffset></wp:positionH><a:graphic {A}><a:graphicData><wps:wsp><wps:txbx><w:txbxContent>{content}</w:txbxContent></wps:txbx><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing>"
    )
}

/// A box as our own code writes it: no copy for old versions of Word.
fn single(content: &str) -> String {
    format!(
        "<w:r><mc:AlternateContent><mc:Choice Requires=\"wps\">{}</mc:Choice></mc:AlternateContent></w:r>",
        drawing(content)
    )
}

/// A box as Word writes it.
fn double(content: &str) -> String {
    format!(
        "<w:r><mc:AlternateContent>\n<mc:Choice Requires=\"wps\">{}</mc:Choice>\n<mc:Fallback><w:pict><v:shape o:gfxdata=\"UEsDBA\"><v:textbox><w:txbxContent>{content}</w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r>",
        drawing(content)
    )
}

fn doc(p: &Package) -> &str {
    p.part_str("word/document.xml").unwrap()
}

fn texts(p: &Package) -> Vec<String> {
    p.paragraphs().unwrap().into_iter().map(|p| p.text).collect()
}

/// Hides these names everywhere.
fn hidden(pkg: &Package, names: &[&str]) -> (Hidden, Package) {
    let ps = pkg.paragraphs().unwrap();
    let find = |t: &str| {
        let hits =
            names.iter().flat_map(|n| t.match_indices(n).map(|(i, w)| Finding::new(i..i + w.len(), Kind::Person)));
        hits.collect::<Vec<_>>()
    };
    let found: Vec<Vec<Finding>> = ps.iter().map(|p| find(&p.text)).collect();
    let h = hide::hide(pkg, &ps, &found, 7).unwrap();
    assert!(h.leaks.is_empty(), "{:?}", h.leaks);
    let sent = Package::read(&h.file).unwrap();
    assert_eq!(sent.paragraphs().unwrap().len(), ps.len(), "a paragraph keeps its number");
    (h, sent)
}

fn back(pkg: &Package, h: &Hidden, sent: &Package, to: Lang) -> (Package, Restored) {
    let ps = pkg.paragraphs().unwrap();
    let source = Source { package: pkg, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
    let list = restore::spellings(&h.replacements, h.lang, to, &mut NoPhrases);
    let r = restore::restore(&source, sent, to, &list).unwrap();
    (Package::read(&r.file).unwrap(), r)
}

fn change(pkg: &Package, edit: impl Fn(String) -> String) -> Package {
    let mut out = pkg.clone();
    out.set("word/document.xml", edit(doc(pkg).to_string()).into_bytes());
    out
}

fn swap(text: &str, a: &str, b: &str) -> String {
    text.replace(a, "\u{1}").replace(b, a).replace('\u{1}', b)
}

/// The mocks in the order of the text.
fn mocks(h: &Hidden) -> Vec<&str> {
    h.replacements.iter().map(|r| r.mock.as_str()).collect()
}

const NAME: &str = "Мельников Олег Ильич";

/// A page with a drawing: captions with a name, numbers and plain words.
fn scheme() -> Package {
    let boxes = ["Вход", "Выход на улицу", "Насос 12", "Насос 14", "Ответственный: Мельников Олег Ильич", "Склад"];
    let boxes: String = boxes.iter().map(|t| single(&p(t))).collect();
    package(&format!(
        "{}<w:p>{boxes}</w:p>{}",
        p("Схема помещения составлена по заказу владельца здания."),
        p("Настоящая схема действует до конца года и хранится у коменданта.")
    ))
}

const TRANSLATED: [(&str, &str); 7] = [
    (
        "Схема помещения составлена по заказу владельца здания.",
        "The plan of the premises was made for the owner of the building.",
    ),
    ("Вход", "Entrance"),
    ("Выход на улицу", "Exit to the street"),
    ("Насос", "Pump"),
    ("Ответственный", "Responsible"),
    ("Склад", "Store"),
    (
        "Настоящая схема действует до конца года и хранится у коменданта.",
        "This plan is valid until the end of the year and is kept by the warden.",
    ),
];

fn english(text: String) -> String {
    TRANSLATED.iter().fold(text, |t, (a, b)| t.replace(a, b))
}

const DONE: [&str; 9] = [
    "The plan of the premises was made for the owner of the building.",
    "",
    "Entrance",
    "Exit to the street",
    "Pump 12",
    "Pump 14",
    "Responsible: Melnikov Oleg Ilich",
    "Store",
    "This plan is valid until the end of the year and is kept by the warden.",
];

#[test]
fn text_of_boxes_stands_on_the_page_in_the_same_order() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    assert!(!doc(&sent).contains("txbx") && !doc(&sent).contains("<w:drawing") && !doc(&sent).contains("Alternate"));
    let expected: Vec<String> = texts(&pkg).iter().map(|t| t.replace(NAME, mocks(&h)[0])).collect();
    assert_eq!(texts(&sent), expected);
}

#[test]
fn a_translation_goes_back_into_the_boxes_with_real_data() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    let (out, r) = back(&pkg, &h, &change(&sent, english), Lang::En);
    assert_eq!(r.mode, Mode::Frame);
    assert_eq!(texts(&out), DONE);
    assert_eq!(doc(&out).matches("<w:txbxContent>").count(), 6);
    assert!(!doc(&out).contains("_Box"));
    assert!(r.missing.is_empty() && r.added.is_empty() && r.untranslated.is_empty() && r.leftovers.is_empty(), "{r:?}");
}

#[test]
fn an_unchanged_file_gives_the_original_back() {
    for boxed in [single, double] {
        let pkg = package(&format!("{}<w:p>{}{}</w:p>", p("Текст"), boxed(&p(NAME)), boxed(&p("Склад"))));
        let (h, sent) = hidden(&pkg, &[NAME]);
        let (out, r) = back(&pkg, &h, &sent, Lang::Ru);
        assert_eq!((doc(&out), r.missing.len()), (doc(&pkg), 0));
    }
}

#[test]
fn moved_captions_are_known_by_their_marks_and_swapped_texts_by_their_numbers() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    // The paragraphs themselves have changed places, and nothing but the mark tells which is which.
    let moved = change(&sent, |t| {
        let whole = |word: &str| {
            let at = t.find(word).unwrap();
            let from = t[..at].rfind("<w:p>").unwrap();
            t[from..at + t[at..].find("</w:p>").unwrap() + 6].to_string()
        };
        english(swap(&t, &whole("Вход"), &whole("Склад")))
    });
    let (out, r) = back(&pkg, &h, &moved, Lang::En);
    assert_eq!(texts(&out), DONE);
    assert!(r.added.is_empty() && r.untranslated.is_empty());
    // The marks stay, the texts were written back in another order.
    let (out, r) = back(&pkg, &h, &change(&sent, |t| english(swap(&t, "Насос 12", "Насос 14"))), Lang::En);
    assert_eq!(texts(&out), DONE);
    assert!(r.added.is_empty() && r.untranslated.is_empty());
}

#[test]
fn a_file_made_anew_without_marks_finds_its_boxes() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    let lines: Vec<String> = texts(&sent).into_iter().filter(|t| !t.is_empty()).map(english).collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let (out, r) = back(&pkg, &h, &Package::plain(&lines), Lang::En);
    assert_eq!((r.mode, texts(&out)), (Mode::Frame, DONE.map(str::to_string).to_vec()));
    // Numbers tell the captions apart in another order too.
    let mut lines = lines;
    lines.swap(3, 4);
    let (out, _) = back(&pkg, &h, &Package::plain(&lines), Lang::En);
    assert_eq!(texts(&out), DONE);
}

#[test]
fn a_missing_caption_keeps_its_text_and_is_reported() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    let (out, r) = back(&pkg, &h, &change(&sent, |t| english(t.replace("Выход на улицу", ""))), Lang::En);
    assert_eq!(r.untranslated, ["Выход на улицу"]);
    let mut expected = DONE;
    expected[3] = "Выход на улицу";
    assert_eq!(texts(&out), expected);
}

#[test]
fn joined_captions_are_cut_between_their_boxes() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    let joined = change(&sent, |t| english(t.replace("Насос 14", "").replace("Насос 12", "Насос 12 Насос 14")));
    let (out, r) = back(&pkg, &h, &joined, Lang::En);
    assert_eq!(texts(&out), DONE, "{:?}", r.untranslated);
    let (out, _) = back(&pkg, &h, &change(&joined, |t| t.replace("Pump 12 Pump 14", "Pump 12; Pump 14")), Lang::En);
    assert_eq!(texts(&out)[5], "Pump 14");
}

#[test]
fn a_caption_without_a_home_stands_on_the_page_and_is_reported() {
    let pkg = scheme();
    let (h, sent) = hidden(&pkg, &[NAME]);
    let note = "Translator's note: the words on the seal cannot be read at all.";
    let more = change(&sent, |t| {
        let t = english(t);
        let at = t.find("Pump 12").unwrap();
        let end = at + t[at..].find("</w:p>").unwrap() + 6;
        format!("{}{}{}", &t[..end], p(note), &t[end..])
    });
    let (out, r) = back(&pkg, &h, &more, Lang::En);
    assert_eq!(r.added, [note]);
    let mut expected = DONE.to_vec();
    expected.insert(8, note);
    assert_eq!(texts(&out), expected);
    let after = doc(&out).rfind("</w:txbxContent>").unwrap();
    assert!(doc(&out).find(note).unwrap() > after, "a box would cut it off");
}

#[test]
fn a_new_caption_does_not_go_to_the_next_page_after_the_last_paragraph_of_a_section() {
    let section = "<w:p><w:pPr><w:sectPr/></w:pPr>";
    let pkg = package(&format!(
        "{section}{}</w:p>{}",
        single(&p("Склад 12")),
        p("Вторая страница 77 начинается с описания всех помещений и заканчивается подписью")
    ));
    let (h, _) = hidden(&pkg, &[]);
    let (out, r) = back(
        &pkg,
        &h,
        &Package::plain(&[
            "Store 12",
            "A note nobody asked for",
            "The second page 77 begins with a description of all the premises and ends with a signature",
        ]),
        Lang::En,
    );
    assert_eq!((r.mode, r.added.len()), (Mode::Frame, 1));
    assert!(doc(&out).find("A note").unwrap() < doc(&out).find("sectPr").unwrap(), "{}", doc(&out));
}

#[test]
fn a_drawing_written_twice_is_sent_once_and_both_copies_are_translated() {
    let text = format!("{}{}", p("Ответственный: Мельников Олег Ильич"), p("Склад"));
    let pkg = package(&format!("{}<w:p>{}</w:p>{}", p("Вход"), double(&text), p("Выход на улицу")));
    let (h, sent) = hidden(&pkg, &[NAME]);
    assert_eq!(doc(&sent).matches("Склад").count(), 1);
    assert!(!doc(&sent).contains("v:shape"));
    let (out, r) = back(&pkg, &h, &change(&sent, english), Lang::En);
    let pair = ["Responsible: Melnikov Oleg Ilich", "Store"];
    assert_eq!(texts(&out), [&["Entrance", ""][..], &pair, &pair, &["Exit to the street"]].concat());
    assert!(r.missing.is_empty() && r.untranslated.is_empty() && r.added.is_empty(), "{r:?}");
}

#[test]
fn a_file_made_by_an_older_version_still_comes_back() {
    let pkg = package(&format!("{}<w:p>{}</w:p>{}", p("Вход"), double(&p("Склад 12")), p("Выход на улицу")));
    let (h, _) = hidden(&pkg, &[]);
    // Such a file has the boxes themselves; a service may translate only one of the copies, or both differently.
    for (new, old) in [("Store 12", "Warehouse 12"), ("Склад 12", "Store 12"), ("Store 12", "Склад 12")] {
        let sent = change(&pkg, |t| {
            let (a, b) = t.split_once("<mc:Fallback>").unwrap();
            english(format!("{}<mc:Fallback>{}", a.replace("Склад 12", new), b.replace("Склад 12", old)))
        });
        let (out, r) = back(&pkg, &h, &sent, Lang::En);
        assert_eq!(texts(&out), ["Entrance", "", "Store 12", "Store 12", "Exit to the street"], "{new} {old}");
        assert!(r.added.is_empty(), "{:?}", r.added);
    }
}

#[test]
fn a_box_in_a_cell_stays_in_its_cell() {
    let cell = |t: &str| format!("<w:tc>{t}</w:tc>");
    let table = format!("<w:p><w:r><w:t>Печать</w:t></w:r>{}</w:p>", single(&p("Насос 12")));
    let body = format!("<w:tbl><w:tr>{}{}</w:tr></w:tbl>{}", cell(&table), cell(&p("Склад")), p("Вход"));
    let pkg = package(&body);
    let (h, sent) = hidden(&pkg, &[]);
    let ps = sent.paragraphs().unwrap();
    let seen: Vec<_> = ps.iter().map(|p| (p.text.as_str(), p.in_table)).collect();
    assert_eq!(seen, [("Печать", true), ("Насос 12", true), ("Склад", true), ("Вход", false)]);
    let (out, _) = back(&pkg, &h, &change(&sent, |t| english(t).replace("Печать", "Seal")), Lang::En);
    assert_eq!(texts(&out), ["Seal", "Pump 12", "Store", "Entrance"]);
    assert_eq!(doc(&out).matches("<w:txbxContent>").count(), 1);
}

#[test]
fn a_table_in_a_box_does_not_grow_together_with_the_next_one() {
    let table = format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", p("Насос 12"));
    let pkg = package(&format!("<w:p>{}</w:p>{table}", single(&table)));
    let (_, sent) = hidden(&pkg, &[]);
    assert!(doc(&sent).contains("</w:tbl><w:p/><w:tbl>"));
}

#[test]
fn pictures_beside_a_box_stay_and_shapes_around_it_go() {
    let picture = "<pic:blipFill><a:blip r:embed=\"r1\"/></pic:blipFill>";
    let group = drawing(&p("Склад")).replace("<wps:wsp>", &format!("{picture}<wps:wsp>"));
    let mut pkg = package(&format!("<w:p><w:r>{group}</w:r></w:p>"));
    pkg.add("word/media/a.png", b"PRIVATE".to_vec());
    pkg.set(
        "word/_rels/document.xml.rels",
        b"<Relationships><Relationship Id=\"r1\" Target=\"media/a.png\"/></Relationships>".to_vec(),
    );
    let (_, sent) = hidden(&pkg, &[]);
    assert!(
        doc(&sent).contains("r:embed=\"r1\"") && doc(&sent).contains("<wps:bodyPr/>") && !doc(&sent).contains("txbx")
    );
    assert_eq!(texts(&sent), ["", "Склад"]);
}

#[test]
fn a_deleted_box_does_not_become_text() {
    let body = format!("<w:p><w:del w:id=\"1\">{}</w:del></w:p>{}", single(&p("Склад")), p("Вход"));
    let (_, sent) = hidden(&package(&body), &[]);
    assert!(doc(&sent).contains("<w:txbxContent>"));
}

#[test]
fn namespaces_declared_in_the_drawing_go_with_the_text() {
    let content = p("Склад").replace("<w:p>", "<w:p x:id=\"1\">");
    let body = format!("<w:p>{}</w:p>", single(&content)).replace("<wps:wsp>", "<wps:wsp xmlns:x=\"urn:x\">");
    let (_, sent) = hidden(&package(&body), &[]);
    assert!(!doc(&sent).contains("txbx") && doc(&sent).split_once('>').unwrap().0.contains("xmlns:x=\"urn:x\""));
}

#[test]
fn vector_copies_of_pictures_and_packed_shapes_are_removed() {
    let blip = "<a:blip r:embed=\"r1\"><a:extLst><a:ext uri=\"{28A0092B}\"><a14:x/></a:ext><a:ext uri=\"{96DAC541}\"><asvg:svgBlip r:embed=\"r2\"/></a:ext></a:extLst></a:blip>";
    let shape = "<w:pict><v:shape id=\"_x0000_s1\" o:gfxdata=\"UEsDBPRIVATE\" style=\"x\"/></w:pict>";
    let mut pkg =
        package(&format!("<w:p><w:r><w:drawing>{blip}</w:drawing></w:r><w:r>{shape}</w:r></w:p>{}", p("Вход 7")));
    let original = b"PNG PRIVATE".to_vec();
    pkg.add("word/media/a.svg", b"<svg><text>PRIVATE</text></svg>".to_vec());
    pkg.add("word/media/b.png", original.clone());
    let rels = "<Relationships><Relationship Id=\"r2\" Target=\"media/a.svg\"/><Relationship Id=\"r1\" Target=\"media/b.png\"/></Relationships>";
    pkg.set("word/_rels/document.xml.rels", rels.into());
    let mut sent = pkg.clone();
    assert_eq!(sanitize(&mut sent).unwrap().images, 1);
    assert!(
        !doc(&sent).contains("svgBlip") && doc(&sent).contains("{28A0092B}") && doc(&sent).contains("r:embed=\"r1\"")
    );
    assert!(doc(&sent).contains("<v:shape id=\"_x0000_s1\"  style=\"x\"/>"));
    assert!(!sent.part_str("word/_rels/document.xml.rels").unwrap().contains("r2"));
    for e in &sent.entries {
        assert!(!e.name.contains("svg") && !String::from_utf8_lossy(&e.data).contains("PRIVATE"), "{}", e.name);
    }
    // The finished document has both pictures; a file that cannot be matched gets its ordinary picture back.
    let (h, _) = hidden(&pkg, &[]);
    let (out, _) = back(&pkg, &h, &change(&sent, |t| t.replace("Вход", "Entrance")), Lang::En);
    assert!(doc(&out).contains("svgBlip") && out.get("word/media/a.svg").is_some());
    let strange = "Many other words that have nothing in common with the page and are much longer than it. ".repeat(4);
    let (out, r) =
        back(&pkg, &h, &change(&sent, |t| t.replace("</w:body>", &format!("{}</w:body>", p(&strange)))), Lang::En);
    assert_eq!(r.mode, Mode::AsSent);
    assert_eq!(out.get("word/media/image1.png"), Some(&original[..]));
}
