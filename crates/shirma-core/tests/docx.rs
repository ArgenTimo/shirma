use shirma_core::docx::{DocxError, Entry, Package, ParagraphEdit};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package(body: &str) -> Package {
    let e = |n: &str, d: String| Entry { name: n.into(), data: d.into_bytes() };
    Package {
        entries: vec![
            e("[Content_Types].xml", "<Types/>".into()),
            e(
                "word/document.xml",
                format!("<?xml version=\"1.0\"?><w:document xmlns:w=\"{W}\"><w:body>{body}</w:body></w:document>"),
            ),
        ],
    }
}

fn doc(p: &Package) -> &str {
    p.part_str("word/document.xml").unwrap()
}

fn edit(p: &mut Package, paragraph: usize, find: &str, with: &str) {
    let ps = p.paragraphs().unwrap();
    let at = ps[paragraph].text.find(find).unwrap();
    let replacements = vec![(at..at + find.len(), with.to_string())];
    let edits = [ParagraphEdit { paragraph, replacements }];
    p.replace(&ps, &edits).unwrap();
}

#[test]
fn unchanged_document_keeps_every_byte_of_every_part() {
    let p = package("<w:p><w:r><w:t>Текст &amp; ещё</w:t></w:r></w:p><!-- c --><w:p/>");
    let back = Package::read(&p.write().unwrap()).unwrap();
    assert_eq!(p.entries.len(), back.entries.len());
    for (a, b) in p.entries.iter().zip(&back.entries) {
        assert_eq!((&a.name, &a.data), (&b.name, &b.data));
    }
}

#[test]
fn word_split_between_runs_is_replaced_once_and_keeps_formatting() {
    let mut p = package(
        "<w:p><w:r><w:t>Гр. Ков</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>але</w:t></w:r><w:r><w:t>вич пришёл</w:t></w:r></w:p>",
    );
    edit(&mut p, 0, "Ковалевич", "Дубровский");
    assert_eq!(p.paragraphs().unwrap()[0].text, "Гр. Дубровский пришёл");
    assert!(doc(&p).contains("<w:b/>"));
    // The remainder starts with a space; otherwise Word would swallow it.
    assert!(doc(&p).contains("<w:t xml:space=\"preserve\"> пришёл</w:t>"));
}

#[test]
fn text_box_inside_paragraph_and_table_cells_are_separate() {
    let p = package(
        "<w:p><w:r><w:t>до </w:t><w:pict><w:txbxContent><w:p><w:r><w:t>надпись</w:t></w:r></w:p></w:txbxContent></w:pict><w:t>после</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>ячейка</w:t></w:r></w:p></w:tc></w:tr></w:tbl>",
    );
    let ps = p.paragraphs().unwrap();
    let t: Vec<_> = ps.iter().map(|p| (p.text.as_str(), p.in_table)).collect();
    assert_eq!(t, [("до после", false), ("надпись", false), ("ячейка", true)]);
}

#[test]
fn special_characters_survive_and_deleted_text_is_visible_to_us() {
    let mut p = package(
        "<w:p><w:del><w:r><w:delText>A&amp;B</w:delText></w:r></w:del><w:r><w:t>x</w:t><w:tab/><w:t>y</w:t></w:r></w:p>",
    );
    assert_eq!(p.paragraphs().unwrap()[0].text, "A&Bx\ty");
    edit(&mut p, 0, "A&B", "<C> & \"D\"");
    assert_eq!(p.paragraphs().unwrap()[0].text, "<C> & \"D\"x\ty");
}

#[test]
fn replacement_across_a_tab_keeps_the_tab() {
    let mut p = package("<w:p><w:r><w:t>Анна</w:t><w:tab/><w:t>Орлова</w:t></w:r></w:p>");
    edit(&mut p, 0, "Анна\tОрлова", "Нина Белова");
    assert_eq!(p.paragraphs().unwrap()[0].text, "Нина Белова\t");
}

#[test]
fn other_namespace_prefix_works() {
    let mut p = package("");
    let xml = format!("<n:document xmlns:n=\"{W}\"><n:body><n:p><n:r><n:t>да</n:t></n:r></n:p></n:body></n:document>");
    p.set("word/document.xml", xml.into_bytes());
    assert_eq!(p.paragraphs().unwrap()[0].text, "да");
}

#[test]
fn damaged_and_foreign_files_are_refused_without_quoting_content() {
    assert!(matches!(Package::read(b"%PDF-1.7"), Err(DocxError::NotDocx)));
    assert!(matches!(Package::read(&[0xD0, 0xCF, 0x11, 0xE0, 0, 0]), Err(DocxError::Encrypted)));
    let e = package("<w:p><w:r><w:t>СЕКРЕТ</w:t></w:r>").paragraphs().unwrap_err();
    assert!(!format!("{e} {e:?}").contains("СЕКРЕТ"));
}

#[test]
fn single_quoted_namespaces_formulas_and_unknown_text_are_all_seen() {
    let mut p = package("");
    let xml = format!(
        "<w:document xmlns:w='{W}' xmlns:m='http://schemas.openxmlformats.org/officeDocument/2006/math' xmlns:q='urn:q'><w:body><w:p><m:oMath><m:r><m:t>формула</m:t></m:r></m:oMath><w:r><q:strange>чужое</q:strange></w:r></w:p></w:body></w:document>"
    );
    p.set("word/document.xml", xml.into_bytes());
    let mut texts: Vec<String> = p.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
    texts.sort();
    assert_eq!(texts, ["формула", "чужое"]);
}

#[test]
fn unknown_markup_is_an_error_not_an_empty_document() {
    let mut p = package("");
    p.set("word/document.xml", b"<w:document xmlns:w=\"urn:other\"/>".to_vec());
    assert!(p.paragraphs().is_err());
}
