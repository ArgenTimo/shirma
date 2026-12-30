use shirma_core::docx::{DocxError, Entry, Package, ParagraphEdit};
use shirma_core::hide;
use shirma_core::lang::Lang;
use shirma_core::restore::{self, Source};
use shirma_core::rules::{Finding, Kind};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package(body: &str) -> Package {
    let e = |n: &str, d: String| Entry { name: n.into(), data: d.into_bytes() };
    Package {
        apart: false,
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

const PAGE_OF: &str = "<w:p><w:r><w:t xml:space=\"preserve\">Страница </w:t></w:r><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r><w:r><w:t xml:space=\"preserve\"> договора</w:t></w:r></w:p>";

/// The way back with a translation made by changing the text of the runs of the original.
fn back(body: &str, translate: impl Fn(String) -> String) -> Package {
    let p = package(body);
    let ps = p.paragraphs().unwrap();
    let mut sent = p.clone();
    let text = translate(doc(&p).to_string());
    sent.set("word/document.xml", text.into_bytes());
    let source = Source { package: &p, paragraphs: &ps, replacements: &[], lang: Lang::Ru };
    let r = restore::restore(&source, &sent, Lang::En, &[]).unwrap();
    assert_eq!(r.mode, restore::Mode::Frame);
    Package::read(&r.file).unwrap()
}

#[test]
fn a_page_number_stays_a_field_in_the_translation() {
    let p = back(PAGE_OF, |t| t.replace("Страница", "Page").replace("договора", "of the agreement"));
    let expected = PAGE_OF.replace("Страница", "Page").replace("договора", "of the agreement");
    assert!(doc(&p).contains(&expected), "{}", doc(&p));
}

#[test]
fn a_field_lost_by_the_translator_is_still_there_and_its_code_is_not_visible() {
    let plain = "<w:p><w:r><w:t>Page 1 of the agreement</w:t></w:r></w:p>";
    let p = back(PAGE_OF, |t| t.replace(PAGE_OF, plain));
    let expected = PAGE_OF.replace("Страница", "Page").replace("договора", "of the agreement");
    assert!(doc(&p).contains(&expected), "{}", doc(&p));
}

#[test]
fn inserted_text_does_not_get_into_deleted_text() {
    let body = "<w:p><w:del w:id=\"1\"><w:r><w:delText>год</w:delText></w:r></w:del><w:ins w:id=\"2\"><w:r><w:t>месяц</w:t></w:r></w:ins></w:p>";
    let p = back(body, |t| t.replace("год", "year ").replace("месяц", "month"));
    let (deleted, inserted) = doc(&p).split_once("</w:del>").unwrap();
    assert!(deleted.contains("year") && !deleted.contains("month"), "{deleted}");
    assert!(inserted.contains("month") && !inserted.contains("year"), "{inserted}");
}

#[test]
fn a_number_with_non_breaking_hyphens_is_hidden_and_comes_back() {
    let body =
        "<w:p><w:r><w:t>тел. 700</w:t><w:noBreakHyphen/><w:t>11</w:t><w:noBreakHyphen/><w:t>22 днём</w:t></w:r></w:p>";
    let p = package(body);
    let ps = p.paragraphs().unwrap();
    let at = ps[0].text.find("700-11-22").unwrap();
    let findings = vec![vec![Finding::new(at..at + 9, Kind::Phone)]];
    let h = hide::hide(&p, &ps, &findings, 1).unwrap();
    assert!(h.leaks.is_empty());
    let out = Package::read(&h.file).unwrap();
    assert_eq!(out.paragraphs().unwrap()[0].text, format!("тел. {} днём", h.replacements[0].mock));
    // A hyphen that is not replaced stays as it was.
    let mut p = package(body);
    edit(&mut p, 0, "днём", "утром");
    assert_eq!(doc(&p).matches("<w:noBreakHyphen/>").count(), 2);
}

#[test]
fn a_formula_between_paragraphs_and_text_cut_by_a_comment_are_seen() {
    let mut p = package("");
    let xml = format!(
        "<w:document xmlns:w='{W}' xmlns:m='http://schemas.openxmlformats.org/officeDocument/2006/math'><w:body><m:oMathPara><m:oMath><m:r><m:t>Зуев</m:t></m:r></m:oMath></m:oMathPara><w:p><w:r><w:t>Зу<!-- x -->ев <![CDATA[А&Б]]></w:t></w:r></w:p></w:body></w:document>"
    );
    p.set("word/document.xml", xml.into_bytes());
    let texts: Vec<String> = p.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
    assert_eq!(texts, ["Зуев", "Зуев А&Б"]);
}

#[test]
fn a_main_part_with_a_number_and_a_byte_order_mark_are_read() {
    let mut p = package("<w:p><w:r><w:t>да</w:t></w:r></w:p>");
    p.entries[1].name = "word/document2.xml".into();
    p.entries[1].data.splice(0..0, "\u{feff}".bytes());
    let back = Package::read(&p.write().unwrap()).unwrap();
    let texts: Vec<String> = back.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
    assert_eq!(texts, ["да"]);
}

#[test]
fn macros_and_templates_become_an_ordinary_document() {
    let mut p = package("<w:p/>");
    let main = "application/vnd.ms-word.document.macroEnabled.main+xml";
    p.set("[Content_Types].xml", format!("<Types><Override PartName=\"/word/document.xml\" ContentType=\"{main}\"/><Default Extension=\"bin\" ContentType=\"x\"/></Types>").into_bytes());
    p.add("word/vbaProject.bin", b"x".to_vec());
    p.add(
        "word/_rels/document.xml.rels",
        b"<Relationships><Relationship Id=\"r1\" Target=\"vbaProject.bin\"/></Relationships>".to_vec(),
    );
    let p = Package::read(&p.write().unwrap()).unwrap();
    assert!(p.part_str("[Content_Types].xml").unwrap().contains("wordprocessingml.document.main+xml"));
    assert!(p.get("word/vbaProject.bin").is_none());
    assert!(!p.part_str("word/_rels/document.xml.rels").unwrap().contains("vba"));
}

#[test]
fn an_old_doc_is_not_called_password_protected() {
    let mut file = vec![0xD0, 0xCF, 0x11, 0xE0];
    file.extend("WordDocument".encode_utf16().flat_map(u16::to_le_bytes));
    assert!(matches!(Package::read(&file), Err(DocxError::NotDocx)));
}

#[test]
fn a_reference_cleaned_for_the_translator_comes_back_as_it_was() {
    let code = " REF Ivanov_place \\h ";
    let body = PAGE_OF.replace(" PAGE ", code);
    let p = package(&format!("<w:p><w:bookmarkStart w:id=\"1\" w:name=\"Ivanov_place\"/></w:p>{body}"));
    let ps = p.paragraphs().unwrap();
    let h = hide::hide(&p, &ps, &vec![vec![]; ps.len()], 1).unwrap();
    let mut sent = Package::read(&h.file).unwrap();
    assert!(!doc(&sent).contains("Ivanov"));
    let text = doc(&sent).replace("Страница", "Page").replace("договора", "of the agreement");
    sent.set("word/document.xml", text.into_bytes());
    let source = Source { package: &p, paragraphs: &ps, replacements: &[], lang: Lang::Ru };
    let r = restore::restore(&source, &sent, Lang::En, &[]).unwrap();
    let back = Package::read(&r.file).unwrap();
    let expected = body.replace("Страница", "Page").replace("договора", "of the agreement");
    assert!(doc(&back).contains(&expected), "{}", doc(&back));
}

#[test]
fn codes_cut_for_the_translator_come_back_as_they_were() {
    let run = |x: &str| format!("<w:r>{x}</w:r>");
    let mark = |k: &str| run(&format!("<w:fldChar w:fldCharType=\"{k}\"/>"));
    let code = |t: &str| run(&format!("<w:instrText xml:space=\"preserve\">{t}</w:instrText>"));
    let body = format!(
        "<w:p>{}{}</w:p><w:p>{}</w:p><w:p>{}{}</w:p>",
        mark("begin"),
        code(" INCLUDETEXT Ivanov "),
        code(" Ivanov \\Ivanov "),
        mark("end"),
        run("<w:t>да</w:t>")
    );
    let p = package(&body);
    let ps = p.paragraphs().unwrap();
    let h = hide::hide(&p, &ps, &vec![vec![]; ps.len()], 1).unwrap();
    let sent = Package::read(&h.file).unwrap();
    assert!(!doc(&sent).contains("Ivanov"), "{}", doc(&sent));
    let source = Source { package: &p, paragraphs: &ps, replacements: &[], lang: Lang::Ru };
    let r = restore::restore(&source, &sent, Lang::Ru, &[]).unwrap();
    assert_eq!(r.mode, restore::Mode::Frame);
    assert_eq!(doc(&Package::read(&r.file).unwrap()), doc(&p));
}

#[test]
fn a_waiting_person_hears_how_much_is_restored() {
    let p = package("<w:p><w:r><w:t>Зуев Игорь, договор 482913</w:t></w:r></w:p><w:p><w:r><w:t>Лида</w:t></w:r></w:p>");
    let ps = p.paragraphs().unwrap();
    let mark = |i: usize, word: &str, kind| {
        let at = ps[i].text.find(word).unwrap();
        Finding::new(at..at + word.len(), kind)
    };
    let found = [
        vec![mark(0, "Зуев Игорь", Kind::Person), mark(0, "482913", Kind::DocNumber)],
        vec![mark(1, "Лида", Kind::City)],
    ];
    let h = hide::hide(&p, &ps, &found, 7).unwrap();
    let sent = Package::read(&h.file).unwrap();
    let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: h.lang };
    let heard = std::cell::RefCell::new(vec![]);
    restore::restore_telling(&source, &sent, h.lang, &[], &|percent| heard.borrow_mut().push(percent)).unwrap();
    let heard = heard.into_inner();
    assert!(heard.is_sorted() && heard.first() == Some(&5) && heard.last() == Some(&90), "{heard:?}");
}

fn run(look: &str, text: &str) -> String {
    let look = if look.is_empty() { String::new() } else { format!("<w:rPr>{look}</w:rPr>") };
    format!("<w:r>{look}<w:t xml:space=\"preserve\">{text}</w:t></w:r>")
}

/// The words of the finished document that are bold, one string for each run.
fn bold(p: &Package) -> Vec<String> {
    let runs = doc(p).split("<w:r>").filter(|r| r.contains("<w:b/>"));
    runs.filter_map(|r| r.split_once("preserve\">")?.1.split_once("</w:t>")).map(|(t, _)| t.to_string()).collect()
}

#[test]
fn bold_words_in_another_order_stay_bold_where_the_translator_put_them() {
    let body = format!("<w:p>{}{}{}</w:p>", run("", "Право имеет "), run("<w:b/>", "покупатель"), run("", " товара"));
    let sent = format!("{}{}", run("<w:b/>", "The buyer"), run("", " of the goods has the right"));
    let p = back(&body, |t| t.replace(&body, &format!("<w:p>{sent}</w:p>")));
    assert_eq!(bold(&p), ["The buyer"]);
    assert_eq!(p.paragraphs().unwrap()[0].text, "The buyer of the goods has the right");
}

#[test]
fn text_put_into_one_run_does_not_become_bold_as_a_whole() {
    let body = format!(
        "<w:p>{}{}{}</w:p>",
        run("<w:b/>", "Продавец:"),
        run("", " фирма, именуемая «"),
        run("<w:b/>", "Сторона") + &run("", "», обязуется передать товар")
    );
    let flat = "Seller: a company referred to as the “Party”, undertakes to hand over the goods";
    let sent = format!("<w:p>{}{}</w:p>", run("<w:b/>", flat), run("", ""));
    let p = back(&body, |t| t.replace(&body, &sent));
    assert_eq!(bold(&p), ["Seller:", "Party"]);
    assert_eq!(p.paragraphs().unwrap()[0].text, flat);
}

#[test]
fn a_hidden_name_takes_its_bold_type_to_its_new_place() {
    let body =
        format!("<w:p>{}{}{}</w:p>", run("", "Ключи получил "), run("<w:b/>", "Зуев Игорь"), run("", " вчера днём"));
    let p = package(&body);
    let ps = p.paragraphs().unwrap();
    let at = ps[0].text.find("Зуев").unwrap();
    let findings = vec![vec![Finding::new(at..at + "Зуев Игорь".len(), Kind::Person)]];
    let h = hide::hide(&p, &ps, &findings, 1).unwrap();
    let mut sent = p.clone();
    let text = format!("<w:p>{}</w:p>", run("", &format!("{} отримав ключі вчора вдень", h.replacements[0].mock)));
    sent.set("word/document.xml", doc(&p).replace(&body, &text).into_bytes());
    let source = Source { package: &p, paragraphs: &ps, replacements: &h.replacements, lang: Lang::Ru };
    let r = restore::restore(&source, &sent, Lang::Ru, &[]).unwrap();
    let out = Package::read(&r.file).unwrap();
    assert_eq!(bold(&out), ["Зуев Игорь"]);
    assert_eq!(out.paragraphs().unwrap()[0].text, "Зуев Игорь отримав ключі вчора вдень");
}

#[test]
fn a_new_paragraph_stands_beside_its_neighbour_without_a_number() {
    let item = |t: &str| {
        format!(
            "<w:p><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr><w:jc w:val=\"both\"/></w:pPr>{}</w:p>",
            run("", t)
        )
    };
    let first = item("Стороны подписали договор аренды помещения в двух экземплярах");
    let second = item("Арендная плата вносится до 5 числа каждого месяца");
    let p = back(&format!("{first}{second}"), |_| {
        let lines = [
            "The parties signed the lease agreement for the premises in two copies",
            "The rent is paid before the 5 day of every month",
            "Translator’s remark",
        ];
        format!("<w:document xmlns:w=\"{W}\"><w:body>{}</w:body></w:document>", lines.map(item).concat())
    });
    let xml = doc(&p);
    assert_eq!(xml.matches("<w:numPr>").count(), 2);
    assert!(
        xml.contains("<w:p><w:pPr><w:jc w:val=\"both\"/></w:pPr><w:r><w:t xml:space=\"preserve\">Translator’s remark")
    );
}

#[test]
fn pictures_that_the_translator_dropped_are_still_there() {
    let picture = "<w:p><w:r><w:drawing><q:x xmlns:q=\"urn:q\"/></w:drawing></w:r></w:p>";
    let body = format!("<w:p>{}</w:p>{picture}<w:p>{}</w:p>", run("", "Справка о здоровье"), run("", "Подпись врача"));
    let p = back(&body, |t| {
        t.replace(picture, "").replace("Справка о здоровье", "Health certificate").replace("Подпись врача", "Signature")
    });
    let expected = body.replace("Справка о здоровье", "Health certificate").replace("Подпись врача", "Signature");
    assert!(doc(&p).contains(&expected), "{}", doc(&p));
}

#[test]
fn a_row_with_an_exact_height_grows_only_when_its_text_is_cut() {
    let row = |t: &str| {
        format!(
            "<w:tr><w:trPr><w:trHeight w:val=\"300\" w:hRule=\"exact\"/></w:trPr><w:tc><w:tcPr><w:tcW w:w=\"1800\" w:type=\"dxa\"/></w:tcPr><w:p>{}</w:p></w:tc></w:tr>",
            run("", t)
        )
    };
    let body = format!("<w:tbl>{}{}</w:tbl>", row("Подпись"), row("Дата"));
    let p = back(&body, |t| t.replace("Подпись", "Signature of the authorised person").replace("Дата", "Date"));
    assert_eq!(doc(&p).matches("w:hRule=\"exact\"").count(), 1);
    assert_eq!(doc(&p).matches("w:hRule=\"atLeast\"").count(), 1);
}

#[test]
fn a_formula_is_never_rewritten() {
    let formula = "<m:oMath xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"><m:r><m:t>S=a·b</m:t></m:r></m:oMath>";
    let body = format!("<w:p>{formula}{}</w:p>", run("", " — формула площади"));
    let p = back(&body, |t| t.replace("формула площади", "the formula of the area"));
    assert!(doc(&p).contains(formula));
    assert_eq!(p.paragraphs().unwrap()[0].text, "S=a·b — the formula of the area");
}

#[test]
fn a_script_that_reads_only_plain_runs_sees_links_and_controls() {
    let link = format!("<w:hyperlink w:anchor=\"a\">{}</w:hyperlink>", run("<w:u w:val=\"single\"/>", "сайте"));
    let control = format!(
        "<w:sdt><w:sdtPr><w:id w:val=\"7\"/></w:sdtPr><w:sdtContent><w:p>{}</w:p></w:sdtContent></w:sdt>",
        run("", "Город Лида")
    );
    let body = format!("<w:p>{}{link}{}</w:p>{control}", run("", "Опубликовано на "), run("", " вчера"));
    let p = package(&body);
    let ps = p.paragraphs().unwrap();
    let h = hide::hide(&p, &ps, &vec![vec![]; ps.len()], 1).unwrap();
    let mut sent = Package::read(&h.file).unwrap();
    for tag in ["w:hyperlink", "w:sdt"] {
        assert!(!doc(&sent).contains(tag), "{}", doc(&sent));
    }
    let to = |t: &str| {
        t.replace("Опубликовано на", "Published on")
            .replace("сайте", "the site")
            .replace("вчера", "yesterday")
            .replace("Город Лида", "City of Lida")
    };
    let text = to(doc(&sent));
    sent.set("word/document.xml", text.into_bytes());
    let source = Source { package: &p, paragraphs: &ps, replacements: &[], lang: Lang::Ru };
    let r = restore::restore(&source, &sent, Lang::En, &[]).unwrap();
    assert!(doc(&Package::read(&r.file).unwrap()).contains(&to(&body)));
}

#[test]
fn text_without_a_place_between_tabs_is_neither_lost_nor_doubled() {
    let body =
        "<w:p><w:r><w:tab/><w:t>Гринько Артём</w:t><w:tab/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r></w:p>";
    for text in ["one\ttwo\tthree", "\t\tone two three", "one two three\t\t", "one\t\t two three\t\t"] {
        let new = back(body, |t| {
            let start = t.find("<w:tab/>").unwrap();
            let end = t.rfind("</w:p>").unwrap();
            let runs = text.replace('\t', "</w:t><w:tab/><w:t xml:space=\"preserve\">");
            format!("{}<w:t xml:space=\"preserve\">{runs}</w:t></w:r>{}", &t[..start], &t[end..])
        });
        let found = new.paragraphs().unwrap()[0].text.clone();
        assert_eq!(found.split_whitespace().collect::<Vec<_>>(), ["one", "two", "three"], "{text:?} {found:?}");
    }
}

#[test]
fn a_file_made_anew_gets_the_original_pictures() {
    let mut p = package(&format!("<w:p>{}</w:p>", run("", "Справка о здоровье пациента")));
    p.add("word/media/image1.png", b"first".to_vec());
    p.add("word/media/image2.png", b"second".to_vec());
    let ps = p.paragraphs().unwrap();
    let h = hide::hide(&p, &ps, &vec![vec![]; ps.len()], 1).unwrap();
    let grey = Package::read(&h.file).unwrap();
    let grey = &grey.entries.iter().find(|e| e.name.contains("media/")).unwrap().data;
    let foreign = "A long story that has nothing to do with the certificate at all, not a single word. ";
    let mut sent = package(&format!("<w:p>{}</w:p>", run("", foreign)).repeat(20));
    sent.add("word/media/image2.png", grey.clone());
    let source = Source { package: &p, paragraphs: &ps, replacements: &[], lang: Lang::Ru };
    let r = restore::restore(&source, &sent, Lang::En, &[]).unwrap();
    assert_eq!(r.mode, restore::Mode::AsSent);
    let file = Package::read(&r.file).unwrap();
    assert!(file.entries.iter().any(|e| e.name == "word/media/image2.png" && e.data == b"second"));
}

#[test]
fn a_text_that_unpacks_beyond_measure_is_refused() {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
    for _ in 0..65 {
        std::io::Write::write_all(&mut zip, &vec![b' '; 1 << 20]).unwrap();
    }
    let file = zip.finish().unwrap().into_inner();
    assert!(file.len() < 1 << 20);
    assert!(matches!(Package::read(&file), Err(shirma_core::docx::DocxError::TooLarge)));
}
