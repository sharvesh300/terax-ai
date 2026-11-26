use std::io::{Cursor, Write};

use serde_json::json;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::model::{marks, Block, Inline};
use super::*;

pub(crate) const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;

pub(crate) const PKG_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

pub(crate) const DOC_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
<Relationship Id="rIdN" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>
<Relationship Id="rIdF" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>
<Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
<Relationship Id="rIdEmf" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image2.emf"/>
<Relationship Id="rIdExtImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="https://tracker.example/pixel.png" TargetMode="External"/>
<Relationship Id="rIdLink" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://terax.app/docs" TargetMode="External"/>
<Relationship Id="rIdJs" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="javascript:alert(1)" TargetMode="External"/>
</Relationships>"#;

pub(crate) const STYLES: &str = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults>
<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>
<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:tblPr><w:tblBorders><w:top w:val="single" w:sz="4"/></w:tblBorders></w:tblPr></w:style>
</w:styles>"#;

pub(crate) const NUMBERING: &str = r#"<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
</w:numbering>"#;

const FOOTNOTES: &str = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
<w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> Source.</w:t></w:r></w:p></w:footnote>
<w:footnote w:id="3"><w:p><w:r><w:t>Never referenced.</w:t></w:r></w:p></w:footnote>
</w:footnotes>"#;

fn body() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document {W}><w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Quarterly</w:t></w:r><w:r w:rsidR="00A1"><w:t xml:space="preserve"> report</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">Plain </w:t></w:r><w:r><w:rPr><w:b/><w:i/><w:color w:val="FF0000"/></w:rPr><w:t>bold</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>hidden</w:t></w:r><w:hyperlink r:id="rIdLink"><w:r><w:t xml:space="preserve"> docs</w:t></w:r></w:hyperlink><w:hyperlink r:id="rIdJs"><w:r><w:t xml:space="preserve"> js</w:t></w:r></w:hyperlink><w:r><w:footnoteReference w:id="2"/></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="ListParagraph"/><w:jc w:val="center"/></w:pPr><w:r><w:t>Two</w:t></w:r><w:del w:id="9" w:author="a"><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Contents result</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="3000"/></w:tblGrid>
<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:vMerge w:val="restart"/><w:shd w:fill="D9E2F3"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>D</w:t></w:r></w:p></w:tc></w:tr>
</w:tbl>
<w:p><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="635000"/><wp:docPr id="1" name="Picture 1" descr="Chart of sales"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1" cy="1"/><wp:docPr id="2" name="x"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdEmf"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1" cy="1"/><wp:docPr id="3" name="y"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdExtImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r><m:oMath><m:r><m:t>x=1</m:t></m:r></m:oMath><w:r><w:br w:type="page"/><w:tab/></w:r></w:p>
<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1134" w:bottom="1440" w:left="1134"/></w:sectPr>
</w:body></w:document>"#
    )
}

pub(crate) fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in parts {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

pub(crate) fn sample() -> Vec<u8> {
    let body = body();
    package(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("_rels/.rels", PKG_RELS.as_bytes()),
        ("word/_rels/document.xml.rels", DOC_RELS.as_bytes()),
        ("word/document.xml", body.as_bytes()),
        ("word/styles.xml", STYLES.as_bytes()),
        ("word/numbering.xml", NUMBERING.as_bytes()),
        ("word/footnotes.xml", FOOTNOTES.as_bytes()),
        ("word/media/image1.png", b"\x89PNG fake"),
    ])
}

fn read(bytes: Vec<u8>) -> Document {
    read_document(Cursor::new(bytes)).unwrap().unwrap()
}

fn paragraph(doc: &Document, i: usize) -> &super::model::Paragraph {
    match &doc.blocks[i] {
        Block::Paragraph(p) => p,
        other => panic!("block {i} is not a paragraph: {other:?}"),
    }
}

fn texts(p: &super::model::Paragraph) -> Vec<&str> {
    p.inlines
        .iter()
        .filter_map(|i| match i {
            Inline::Text(run) => Some(run.text.as_str()),
            _ => None,
        })
        .collect()
}

fn run(p: &super::model::Paragraph, i: usize) -> &super::model::Run {
    match &p.inlines[i] {
        Inline::Text(run) => run,
        other => panic!("inline {i} is not text: {other:?}"),
    }
}

#[test]
fn resolves_styles_runs_links_and_page_setup() {
    let doc = read(sample());
    assert_eq!(doc.default_size, 11.0);
    assert_eq!(doc.default_style, "Normal");
    // A4 with 2 cm margins.
    assert!((doc.page.width - 595.3).abs() < 0.1, "{:?}", doc.page);
    assert!((doc.page.margin_left - 56.7).abs() < 0.1);

    let h1 = doc.styles.iter().find(|s| s.id == "Heading1").unwrap();
    assert_eq!(h1.heading, Some(1));
    assert_eq!((h1.run.marks, h1.run.size), (marks::BOLD, Some(16.0)));
    assert_eq!(h1.run.font.as_deref(), Some("Calibri"));

    let h = paragraph(&doc, 0);
    assert_eq!(h.style, "Heading1");
    assert!(h.src.is_some() && !h.locked);
    // Runs split only by revision ids merge into one span, with no overrides.
    assert_eq!(texts(h), ["Quarterly report"]);
    assert_eq!((run(h, 0).on, run(h, 0).off, run(h, 0).size), (0, 0, None));

    let p = paragraph(&doc, 1);
    // Hidden text is dropped (and locks the paragraph, which would lose it).
    assert!(p.locked);
    assert_eq!(texts(p), ["Plain ", "bold", " docs", " js"]);
    assert_eq!(run(p, 1).on, marks::BOLD | marks::ITALIC);
    assert_eq!(run(p, 1).color.as_deref(), Some("#ff0000"));
    // Both links keep an id; only the web one is followed.
    let link = run(p, 2).link.unwrap();
    let js = run(p, 3).link.unwrap();
    assert_ne!(link, js);
    let href = |id| doc.links.iter().find(|l| l.id == id).unwrap().href.clone();
    assert_eq!(href(link).as_deref(), Some("https://terax.app/docs"));
    assert_eq!(href(js), None);
    assert!(matches!(&p.inlines[4], Inline::NoteRef { mark, src: Some(_) } if mark == "1"));
}

#[test]
fn reports_lists_and_locks_tracked_changes_and_fields() {
    let doc = read(sample());
    let one = paragraph(&doc, 2);
    let two = paragraph(&doc, 3);
    let list = Some(super::model::ListRef {
        id: "1".into(),
        level: 0,
    });
    assert_eq!((&one.num, &two.num), (&list, &list));
    assert!(!one.locked);
    assert_eq!(two.look.align, Some(super::model::Align::Center));
    assert!(two.locked, "a tracked deletion locks the paragraph");
    assert_eq!(run(two, 1).text, "gone");
    assert_eq!(run(two, 1).on, marks::DELETED);
    // Field instructions are hidden, the cached result shows, and it is locked.
    let field = paragraph(&doc, 4);
    assert_eq!(texts(field), ["Contents result"]);
    assert!(field.locked);
    let defs = &doc.numbering;
    assert_eq!(defs[0].levels[0].text, "%1.");
}

#[test]
fn merges_table_cells() {
    let doc = read(sample());
    let Block::Table(table) = &doc.blocks[5] else {
        panic!()
    };
    assert!(table.src.is_some() && !table.locked);
    assert!(table.bordered);
    assert_eq!(table.col_widths, [100.0, 150.0]);
    assert!(table.rows[0].header);
    assert_eq!(table.rows[0].cells[0].row_span, 2);
    assert!(table.rows[0].cells[0].src.is_some());
    assert_eq!(table.rows[0].cells[0].shade.as_deref(), Some("#d9e2f3"));
    // The continued cell is absorbed by the span.
    assert_eq!(table.rows[1].cells.len(), 1);
    assert_eq!(table.rows[2].cells[0].col_span, 2);
    let Block::Paragraph(cell_p) = &table.rows[0].cells[0].blocks[0] else {
        panic!()
    };
    assert!(cell_p.src.is_some() && !cell_p.locked);
}

#[test]
fn shows_images_and_never_links_out() {
    let doc = read(sample());
    let p = paragraph(&doc, 6);
    let Inline::Image(img) = &p.inlines[0] else {
        panic!("{:?}", p.inlines)
    };
    assert_eq!(img.part, "word/media/image1.png");
    assert_eq!((img.width, img.height), (100.0, 50.0));
    assert_eq!(img.alt, "Chart of sales");
    assert!(img.src.is_some());
    assert!(matches!(&p.inlines[1], Inline::Opaque { label, .. } if label == "Image"));
    assert!(matches!(&p.inlines[2], Inline::Opaque { label, .. } if label == "Linked image"));
    assert!(
        matches!(&p.inlines[3], Inline::Opaque { label, text, src: None } if label == "Equation" && text == "x=1")
    );
    assert_eq!(p.inlines[4], Inline::Break { page: true });
    assert_eq!(p.inlines[5], Inline::Tab);
    assert!(p.locked, "an equation locks the paragraph");
}

#[test]
fn keeps_only_referenced_notes() {
    let doc = read(sample());
    assert_eq!(doc.notes.len(), 1);
    let note = &doc.notes[0];
    assert_eq!(note.mark, "1");
    let Block::Paragraph(p) = &note.blocks[0] else {
        panic!()
    };
    assert_eq!(texts(p), ["1", " Source."]);
    assert!(p.src.is_none(), "notes are not edited");
}

#[test]
fn serializes_compactly() {
    let doc = read(sample());
    let value = serde_json::to_value(&doc.blocks[0]).unwrap();
    let src = paragraph(&doc, 0).src.unwrap();
    let run_src = run(paragraph(&doc, 0), 0).src.unwrap();
    assert_eq!(
        value,
        json!({"type": "paragraph", "src": src, "style": "Heading1", "inlines": [
            {"type": "text", "text": "Quarterly report", "src": run_src}
        ]})
    );
}

#[test]
fn refuses_what_is_not_a_word_package() {
    let ole = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1, 0, 0];
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("old.doc.docx");
    std::fs::write(&legacy, ole).unwrap();
    assert!(matches!(
        open_path(&legacy).unwrap(),
        DocxOpen::Unsupported { reason: "legacy" }
    ));
    let text = dir.path().join("notes.docx");
    std::fs::write(&text, "hello").unwrap();
    assert!(matches!(
        open_path(&text).unwrap(),
        DocxOpen::Unsupported { reason: "notWord" }
    ));
    // A zip without a main document relationship.
    let zip = package(&[("hello.txt", b"hi")]);
    assert!(matches!(
        read_document(Cursor::new(zip)).unwrap(),
        Err(NotAPackage::NotWord)
    ));
    let ok = dir.path().join("ok.docx");
    std::fs::write(&ok, sample()).unwrap();
    assert!(matches!(open_path(&ok).unwrap(), DocxOpen::Ready { .. }));
}

#[test]
fn refuses_entity_declarations() {
    let evil = format!(
        r#"<?xml version="1.0"?><!DOCTYPE w:document [<!ENTITY x SYSTEM "file:///etc/passwd">]><w:document {W}><w:body><w:p><w:r><w:t>&x;</w:t></w:r></w:p></w:body></w:document>"#
    );
    let zip = package(&[
        ("_rels/.rels", PKG_RELS.as_bytes()),
        ("word/document.xml", evil.as_bytes()),
    ]);
    let err = read_document(Cursor::new(zip)).unwrap_err();
    assert!(err.contains("document type"), "{err}");
}

#[test]
fn serves_only_image_parts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.docx");
    std::fs::write(&path, sample()).unwrap();
    let (bytes, mime) = read_media(&path, "word/media/image1.png").unwrap();
    assert_eq!(
        (bytes.as_slice(), mime),
        (&b"\x89PNG fake"[..], "image/png")
    );
    assert!(read_media(&path, "word/document.xml").is_err());
    assert!(read_media(&path, "word/media/missing.png").is_err());
    assert!(read_media(&path, "word/../word/media/image1.png").is_err());
    assert!(is_document_path(Path::new("/x/Report.DOCX")));
    assert!(!is_document_path(Path::new("/x/report.doc")));
}

#[test]
fn stops_at_the_inline_budget() {
    let mut body = format!("<w:document {W}><w:body>");
    let paragraph = "<w:p><w:r><w:t>x</w:t></w:r><w:r><w:tab/></w:r></w:p>";
    for _ in 0..(convert::MAX_INLINES / 2 + 10) {
        body.push_str(paragraph);
    }
    body.push_str("</w:body></w:document>");
    let zip = package(&[
        ("_rels/.rels", PKG_RELS.as_bytes()),
        ("word/document.xml", body.as_bytes()),
    ]);
    let doc = read(zip);
    assert!(doc.truncated);
    assert!(doc.blocks.len() <= convert::MAX_INLINES / 2 + 1);
}
