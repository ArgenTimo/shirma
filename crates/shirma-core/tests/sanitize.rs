use shirma_core::docx::{Entry, Package};
use shirma_core::sanitize::sanitize;

fn package() -> Package {
    let e = |n: &str, d: &str| Entry { name: n.into(), data: d.as_bytes().to_vec() };
    let w = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
    Package {
        apart: false,
        entries: vec![
            e(
                "[Content_Types].xml",
                "<Types><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/><Override PartName=\"/customXml/item1.xml\" ContentType=\"x\"/><Override PartName=\"/word/document.xml\" ContentType=\"y\"/></Types>",
            ),
            e(
                "word/document.xml",
                &format!(
                    "<w:document {w}><w:body><w:sdt><w:sdtPr><w:alias w:val=\"СЕКРЕТ\"/><w:dataBinding w:xpath=\"СЕКРЕТ\"/></w:sdtPr></w:sdt><w:bookmarkStart w:name=\"СЕКРЕТ\"/><w:comboBox><w:listItem w:displayText=\"СЕКРЕТ\" w:value=\"СЕКРЕТ\"/></w:comboBox><v:textpath string=\"СЕКРЕТ\"/><w:altChunk r:id=\"r9\"/><w:date w:fullDate=\"1984-05-06T00:00:00Z\"/><w:p><w:fldSimple w:instr=\"DOCPROPERTY СЕКРЕТ\"/><w:hyperlink w:anchor=\"СЕКРЕТ\"/><w:ins w:id=\"1\" w:author=\"СЕКРЕТ\"><w:r><w:t>текст</w:t></w:r></w:ins><wp:docPr id=\"1\" name=\"СЕКРЕТ\" descr=\"СЕКРЕТ &quot;x&quot;\"/></w:p></w:body></w:document>"
                ),
            ),
            e(
                "word/_rels/document.xml.rels",
                "<Relationships><Relationship Id=\"r1\" Target=\"media/СЕКРЕТ.jpeg\"/><Relationship Id=\"r2\" Target=\"mailto:СЕКРЕТ@x.by\" TargetMode=\"External\"/><Relationship Id=\"r3\" Target=\"../customXml/item1.xml\"/><Relationship Id=\"r4\" Target=\"styles.xml\"/></Relationships>",
            ),
            e("word/media/СЕКРЕТ.jpeg", "СЕКРЕТ"),
            e("word/embeddings/ole1.bin", "СЕКРЕТ"),
            e(
                "word/settings.xml",
                "<w:settings><w:docVars><w:docVar w:name=\"a\" w:val=\"СЕКРЕТ\"/></w:docVars></w:settings>",
            ),
            e("word/people.xml", "СЕКРЕТ"),
            e("word/afchunk.docx", "СЕКРЕТ"),
            e("word/glossary/document.xml", "<a>СЕКРЕТ</a>"),
            e("word/glossary/media/image1.png", "СЕКРЕТ"),
            e("word/glossary/embeddings/ole1.bin", "СЕКРЕТ"),
            e("word/charts/table.xlsx", "СЕКРЕТ"),
            e("word/charts/chart2.XML", "<a>СЕКРЕТ</a>"),
            e("word/ink/ink2.XML", "<a>СЕКРЕТ</a>"),
            e("word/numbering.xml", "<w:numbering><w:lvlText w:val=\"СЕКРЕТ %1.\"/></w:numbering>"),
            e("word/unknownPart7.xml", "<a>СЕКРЕТ</a>"),
            e("word/ink/ink1.xml", "<ink>СЕКРЕТ</ink>"),
            e(
                "word/styles.xml",
                "<w:styles><!-- СЕКРЕТ --><w:style w:styleId=\"a1\"><w:name w:val=\"СЕКРЕТ\"/></w:style></w:styles>",
            ),
            e(
                "word/charts/chart1.xml",
                "<c:chart xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:f><!-- x -->СЕКРЕТ!$A$1</c:f></c:chart>",
            ),
            e("customXml/item1.xml", "<a>СЕКРЕТ</a>"),
            e("docProps/core.xml", "<c>СЕКРЕТ</c>"),
            e("docProps/custom.xml", "<c>СЕКРЕТ</c>"),
        ],
    }
}

#[test]
fn nothing_hidden_is_left_in_any_part_or_name() {
    let mut p = package();
    let r = sanitize(&mut p).unwrap();
    assert_eq!((r.images, r.links, r.embedded), (1, 1, 2));
    let doc = p.part_str("word/document.xml").unwrap();
    assert!(!doc.contains("altChunk") && !doc.contains("1984"));
    for e in &p.entries {
        assert!(!e.name.contains("СЕКРЕТ"), "{}", e.name);
        assert!(!String::from_utf8_lossy(&e.data).contains("СЕКРЕТ"), "{}", e.name);
    }
}

#[test]
fn links_between_parts_stay_valid() {
    let mut p = package();
    sanitize(&mut p).unwrap();
    let rels = p.part_str("word/_rels/document.xml.rels").unwrap();
    assert!(rels.contains("/word/media/image1.png") && p.get("word/media/image1.png").is_some());
    assert!(rels.contains("styles.xml") && !rels.contains("customXml"));
    let types = p.part_str("[Content_Types].xml").unwrap();
    assert!(
        types.contains("Extension=\"png\"") && !types.contains("customXml") && types.contains("/word/document.xml")
    );
    assert_eq!(p.paragraphs().unwrap()[0].text, "текст");
}

fn with(parts: &[(&str, String)]) -> Package {
    let mut p = Package::plain(&["текст"]);
    if parts.iter().any(|(name, _)| *name == "word/document2.xml") {
        p.entries.retain(|e| e.name != "word/document.xml");
    }
    for (name, data) in parts {
        p.entries.retain(|e| e.name != *name);
        p.add(name, data.clone().into_bytes());
    }
    p
}

const NS: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\"";

#[test]
fn latin_names_are_removed_from_every_attribute_too() {
    let body = "<w:smartTag><w:smartTagPr><w:attr w:name=\"ProductID\" w:val=\"SECRET\"/></w:smartTagPr></w:smartTag><w:dropDownList w:lastValue=\"SECRET\"/><w:tblCaption w:val=\"SECRET\"/><w:tblDescription w:val=\"SECRET\"/><w:permStart w:ed=\"SECRET\"/><v:rect alt=\"SECRET\" title=\"SECRET\" href=\"file:///SECRET\"/><o:signatureline o:suggestedsigner=\"SECRET\" o:suggestedsigner2=\"SECRET\" o:suggestedsigneremail=\"SECRET\"/><a:hlinkClick tooltip=\"SECRET\"/><w:control w:name=\"SECRET\"/><w:ffData><w:name w:val=\"SECRET\"/><w:ddList><w:listEntry w:val=\"SECRET\"/></w:ddList></w:ffData><w:bookmarkStart w:name=\"SECRET\"/><w:p><w:pPr><w:pStyle w:val=\"SECRET\"/></w:pPr><w:r><w:fldChar><w:fldData>SECRET</w:fldData></w:fldChar></w:r><w:r><w:instrText> REF SEC</w:instrText></w:r><w:r><w:instrText>RET \\h </w:instrText></w:r></w:p>";
    let mut p = with(&[
        ("word/document2.xml", format!("<w:document {NS}><w:body>{body}</w:body></w:document>")),
        (
            "word/styles2.xml",
            format!(
                "<w:styles {NS}><w:style w:customStyle=\"1\" w:styleId=\"SECRET\"><w:name w:val=\"SECRET\"/></w:style><w:style w:styleId=\"H1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"SECRET\"/></w:style></w:styles>"
            ),
        ),
        (
            "word/numbering2.xml",
            format!("<w:numbering {NS}><w:name w:val=\"SECRET\"/><w:pStyle w:val=\"SECRET\"/></w:numbering>"),
        ),
        ("word/settings2.xml", format!("<w:settings {NS}><w:attachedSchema w:val=\"SECRET\"/></w:settings>")),
        ("word/theme/theme1.xml", "<a:theme name=\"SECRET\"><a:clrScheme name=\"SECRET\"/></a:theme>".into()),
        ("word/activeX/activeX1.xml", "<ax:ocx ax:value=\"SECRET\"/>".into()),
    ]);
    sanitize(&mut p).unwrap();
    for e in &p.entries {
        assert!(
            !String::from_utf8_lossy(&e.data).contains("SECRET"),
            "{}: {}",
            e.name,
            String::from_utf8_lossy(&e.data)
        );
    }
    let value = |part: &str, from: &str| {
        let text = p.part_str(part).unwrap();
        let at = text.find(from).unwrap() + from.len();
        text[at..].split('"').next().unwrap().to_string()
    };
    // The paragraph still has its style, and the reference still points to its bookmark.
    assert_eq!(value("word/document2.xml", "pStyle w:val=\""), value("word/styles2.xml", "styleId=\""));
    let bookmark = value("word/document2.xml", "bookmarkStart w:name=\"");
    assert!(p.paragraphs().unwrap().iter().any(|p| p.text == format!(" REF {bookmark} \\h ")));
    assert!(p.part_str("word/styles2.xml").unwrap().contains("heading 1"));
    assert!(!p.get("word/activeX/activeX1.xml").unwrap().is_empty());
}

#[test]
fn the_cleaned_document_is_not_damaged() {
    let mut p = with(&[
        ("word/document.xml", format!("<w:document {NS}><m:chr m:val=\"∑\"/><m:begChr m:val=\"⟨\"/></w:document>")),
        ("word/numbering.xml", format!("<w:numbering {NS}><w:lvlText w:val=\"A&amp;B %1\"/></w:numbering>")),
        ("media/image.jpg", "x".into()),
        ("customXml/item1.xml", "x".into()),
        ("word/charts/chart1.xml", "<c:chart><c:userShapes r:id=\"r1\"/></c:chart>".into()),
        (
            "word/_rels/document.xml.rels",
            "<Relationships><Relationship Id=\"r1\" Target=\"/media/image.jpg\"/><Relationship Id=\"r2\" Target=\"../customXml/item1.xml\"></Relationship></Relationships>".into(),
        ),
    ]);
    sanitize(&mut p).unwrap();
    let doc = p.part_str("word/document.xml").unwrap();
    assert!(doc.contains("\"∑\"") && doc.contains("\"⟨\""));
    assert!(p.part_str("word/numbering.xml").unwrap().contains("\"A&amp;B %1\""));
    assert!(!p.part_str("word/charts/chart1.xml").unwrap().contains("userShapes"));
    let rels = p.part_str("word/_rels/document.xml.rels").unwrap();
    assert!(rels.contains("/word/media/image1.png") && !rels.contains("customXml"), "{rels}");
    assert!(p.get("word/media/image1.png").is_some());
}

#[test]
fn links_of_drawings_are_removed_and_relationships_stay() {
    let body = "<v:image src=\"file:///SECRET\"/><v:imagedata r:id=\"r1\" o:href=\"file:///SECRET\" src=\"SECRET\"/><v:imagedata r:href=\"r2\"/><v:fill src=\"SECRET\" o:althref=\"SECRET\"/><v:rect id=\"SECRET\" ID=\"SECRET\" href=\"SECRET\"/><x:any href=\"SECRET\"/><o:OLEObject ShapeID=\"SECRET\"/>";
    let mut p = with(&[("word/document.xml", format!("<w:document {NS}>{body}</w:document>"))]);
    sanitize(&mut p).unwrap();
    let doc = p.part_str("word/document.xml").unwrap();
    assert!(!doc.contains("SECRET"), "{doc}");
    assert!(doc.contains("r:id=\"r1\"") && doc.contains("r:href=\"r2\""), "{doc}");
    let id = doc.split("<v:rect id=\"").nth(1).unwrap().split('"').next().unwrap();
    assert!(doc.contains(&format!("ShapeID=\"{id}\"")), "{doc}");
}

fn field(code: &str) -> String {
    format!(
        "<w:p><w:r><w:fldChar w:fldCharType=\"begin\"/></w:r><w:r><w:instrText>{code}</w:instrText></w:r><w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>x</w:t></w:r><w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p>"
    )
}

/// The names after cleaning: numbers in the order of appearance, which say nothing about the old names.
#[test]
fn bookmarks_change_in_every_field_code_and_other_text_is_cut() {
    let codes = [
        (" REF SECRET \\h ", " REF n1 \\h "),
        (" ref secret \\h ", " ref n1 \\h "),
        (" PAGEREF\"SECRET\" \\h ", " PAGEREF\"n1\" \\h "),
        (" SECRET ", " n1 "),
        (" TOC \\o \"1-3\" \\b SECRET \\t \"SECRET Style,1\" ", " TOC \\o \"1-3\" \\b n1 \\t \"n3,1\" "),
        (" TOC \\b\"SECRET\" ", " TOC \\b\"n1\" "),
        (" INDEX \\b SECRET ", " INDEX \\b n1 "),
        (" =SUM(SECRET)*2 \\# \"0,00\" ", " =SUM(n1)*2 \\# \"0,00\" "),
        (" HYPERLINK \\l \"SECRET\" ", " HYPERLINK \\l \"n1\" "),
        (" SEQ SECRET_Table \\* ARABIC ", " SEQ n4 \\* ARABIC "),
        (" TOC \\c \"SECRET_Table\" ", " TOC \\c \"n4\" "),
        (" INCLUDEPICTURE \"C:\\\\SECRET\\\\a.png\" ", " INCLUDEPICTURE "),
        (" AUTHOR SECRET ", " AUTHOR "),
        (" NOSUCHFIELD SECRET2 ", " PAGE "),
        (" PAGEREF _Toc12345 \\h ", " PAGEREF _Toc12345 \\h "),
        (" TOC \\o \"1-3\" \\h \\z \\u ", " TOC \\o \"1-3\" \\h \\z \\u "),
    ];
    let body: String = codes.iter().map(|(code, _)| field(&code.replace('"', "&quot;"))).collect();
    let simple = "<w:p><w:fldSimple w:instr=\" REF SECRET \\h \"/><w:fldSimple w:instr=\" TITLE SECRET \"/></w:p>";
    let mut p = with(&[
        (
            "word/document.xml",
            format!(
                "<w:document {NS}><w:bookmarkStart w:name=\"SECRET\"/><w:bookmarkStart w:name=\"_Toc12345\"/>{body}{simple}</w:document>"
            ),
        ),
        (
            "word/styles.xml",
            format!(
                "<w:styles {NS}><w:style w:customStyle=\"1\" w:styleId=\"SECRETStyle\"><w:name w:val=\"SECRET Style\"/></w:style></w:styles>"
            ),
        ),
    ]);
    sanitize(&mut p).unwrap();
    let texts: Vec<String> = p.paragraphs().unwrap().into_iter().map(|p| p.text).collect();
    for ((_, expected), text) in codes.iter().zip(&texts) {
        assert_eq!(text, &format!("{expected}x"));
    }
    let doc = p.part_str("word/document.xml").unwrap();
    assert!(doc.contains("bookmarkStart w:name=\"n1\"") && doc.contains("bookmarkStart w:name=\"_Toc12345\""));
    assert!(doc.contains("instr=\" REF n1 \\h \"") && doc.contains("instr=\" PAGE \""), "{doc}");
    assert!(!doc.to_uppercase().contains("SECRET"));
}

fn mark(kind: &str) -> String {
    format!("<w:r><w:fldChar w:fldCharType=\"{kind}\"/></w:r>")
}

fn code(text: &str) -> String {
    format!("<w:r><w:instrText xml:space=\"preserve\">{text}</w:instrText></w:r>")
}

/// A document with these codes, and its paragraphs after cleaning.
fn cleaned(body: &str) -> Vec<String> {
    let bookmark = "<w:bookmarkStart w:name=\"Place\"/>";
    let mut p = with(&[("word/document.xml", format!("<w:document {NS}>{bookmark}{body}</w:document>"))]);
    sanitize(&mut p).unwrap();
    let doc = p.part_str("word/document.xml").unwrap();
    assert!(!doc.contains("SECRET"), "{doc}");
    p.paragraphs().unwrap().into_iter().map(|p| p.text).collect()
}

#[test]
fn the_rest_of_a_cut_field_is_cut_after_a_field_inside_it() {
    let (begin, end, separate) = (mark("begin"), mark("end"), mark("separate"));
    let page = format!("{begin}{}{separate}<w:r><w:t>7</w:t></w:r>{end}", code(" PAGE "));
    for command in ["INCLUDEPICTURE", "INCLUDETEXT", "IF", "NOSUCHFIELD", "MERGEFIELD"] {
        for rest in [" SECRET ", " C:\\\\SECRET\\\\a.png \\SECRET ", " = 1 \"SECRET\" SECRET ", "SECRET"] {
            let body = format!(
                "<w:p>{begin}{}{page}{}{page}{}{end}</w:p>",
                code(&format!(" {command} ")),
                code(rest),
                code(rest)
            );
            let texts = cleaned(&body);
            assert_eq!(texts[0].matches(" PAGE 7").count(), 2, "{texts:?}");
            // The command itself may also be cut into runs.
            let (a, b) = command.split_at(2);
            cleaned(&format!("<w:p>{begin}{}{}{page}{}{end}</w:p>", code(a), code(b), code(rest)));
        }
    }
}

#[test]
fn the_rest_of_a_cut_field_is_cut_in_the_next_paragraphs() {
    let (begin, end) = (mark("begin"), mark("end"));
    let rest = format!("<w:p>{}</w:p>", code(" SECRET \\SECRET "));
    for close in [end.as_str(), ""] {
        let body = format!(
            "<w:p>{begin}{}</w:p>{rest}{rest}<w:p>{close}<w:r><w:t>да</w:t></w:r></w:p>",
            code(" INCLUDETEXT SECRET ")
        );
        let texts = cleaned(&body);
        // No paragraph becomes empty: each one needs its pair in the translation.
        assert_eq!(texts.len(), 4);
        assert!(texts.iter().all(|t| !t.trim().is_empty()), "{texts:?}");
    }
}

#[test]
fn fields_that_stay_work_after_a_field_inside_them() {
    let (begin, end) = (mark("begin"), mark("end"));
    let inner = format!("{begin}{}{end}", code(" PAGE "));
    let body = format!(
        "<w:p>{begin}{}{inner}{}{end}</w:p><w:p>{begin}{}</w:p><w:p>{}{end}</w:p><w:p>{begin}{}{inner}{}{end}</w:p>",
        code(" = "),
        code(" + Place "),
        code(" TOC \\o \"1-3\" "),
        code(" \\h \\b Place "),
        code(" REF Place "),
        code(" \\h "),
    );
    let texts = cleaned(&body);
    assert_eq!(texts, [" =  PAGE  + n1 ", " TOC \\o \"1-3\" ", " \\h \\b n1 ", " REF n1  PAGE  \\h "]);
}

#[test]
fn packed_copies_of_shapes_and_formulas_are_removed() {
    let shape = "<w:p><w:r><w:pict><v:shape id=\"_x0000_s1\" o:gfxdata=\"UEsDBPRIVATE\" style=\"x\"/><v:rect equationxml='PRIVATE' o:gfxdata = \"PRI&#xA;VATE\"/></w:pict></w:r><w:r><w:t>text</w:t></w:r></w:p>";
    let mut pkg = with(&[("word/document.xml", format!("<w:document {NS}><w:body>{shape}</w:body></w:document>"))]);
    sanitize(&mut pkg).unwrap();
    let doc = pkg.part_str("word/document.xml").unwrap();
    assert!(!doc.contains("PRI") && !doc.contains("VATE") && !doc.contains("gfxdata"), "{doc}");
    assert!(doc.contains("style=\"x\"") && doc.contains("<w:t>text</w:t>"), "{doc}");
}

#[test]
fn word_loads_nothing_from_outside_by_itself() {
    let e = |n: &str, d: &str| Entry { name: n.into(), data: d.as_bytes().to_vec() };
    let link = |id: &str, kind: &str, to: &str| {
        format!(
            "<Relationship Id=\"{id}\" Type=\"http://x/relationships/{kind}\" Target=\"{to}\" TargetMode=\"External\"/>"
        )
    };
    let links = [
        link("r1", "hyperlink", "https://a.example/page"),
        link("r2", "image", "https://a.example/a.png"),
        link("r3", "image", "file:///C:/pictures/a.png"),
        link("r4", "image", r"\\evil\share\a.png"),
        link("r5", "image", "file://evil/share/a.png"),
        link("r6", "oleObject", "https://evil/a.xlsx"),
        link("r7", "frame", "https://evil/a.html"),
    ];
    let rels =
        format!("<Relationships>{}<Relationship Id=\"r8\" Target=\"styles.xml\"/></Relationships>", links.concat());
    let template = link("r1", "attachedTemplate", "https://evil/a.dotm");
    let made = Package {
        apart: false,
        entries: vec![
            e("[Content_Types].xml", "<Types/>"),
            e(
                "_rels/.rels",
                "<Relationships><Relationship Id=\"r1\" Type=\"http://x/officeDocument\" Target=\"word/document.xml\"/></Relationships>",
            ),
            e("word/document.xml", "<w:document><w:body><w:p><w:r><w:t>a</w:t></w:r></w:p></w:body></w:document>"),
            e("word/_rels/document.xml.rels", &rels),
            e(
                "word/settings.xml",
                "<w:settings><w:zoom w:percent=\"100\"/><w:attachedTemplate r:id=\"r1\"/></w:settings>",
            ),
            e("word/_rels/settings.xml.rels", &format!("<Relationships>{template}</Relationships>")),
        ],
    };
    let read = Package::read(&made.write().unwrap()).unwrap();
    let part = |n: &str| String::from_utf8(read.entries.iter().find(|e| e.name == n).unwrap().data.clone()).unwrap();
    assert_eq!(part("word/settings.xml"), "<w:settings><w:zoom w:percent=\"100\"/></w:settings>");
    assert_eq!(part("word/_rels/settings.xml.rels"), "<Relationships></Relationships>");
    let now = part("word/_rels/document.xml.rels");
    assert!(!now.contains("evil"), "{now}");
    for kept in ["https://a.example/page", "https://a.example/a.png", "file:///C:/pictures/a.png", "styles.xml"] {
        assert!(now.contains(kept), "{kept}: {now}");
    }
    assert_eq!(now.matches("<Relationship ").count(), 8, "every reference in the text still has its target");
}
