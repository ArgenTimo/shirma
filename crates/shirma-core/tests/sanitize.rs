use shirma_core::docx::{Entry, Package};
use shirma_core::sanitize::sanitize;

fn package() -> Package {
    let e = |n: &str, d: &str| Entry { name: n.into(), data: d.as_bytes().to_vec() };
    let w = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
    Package {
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
