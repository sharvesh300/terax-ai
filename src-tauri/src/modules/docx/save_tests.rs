//! Round-trip tests for saving edits: unchanged content keeps its bytes,
//! edits touch only what changed, and the result is valid WordprocessingML.

use std::io::{Cursor, Read};

use zip::ZipArchive;

use super::model::{marks, Block, Document, Inline, ListRef, Paragraph};
use super::package::Package;
use super::save::{
    add_content_types, add_relationships, model_inlines, rewrite, save_path, DocxSave, Expected,
    Media, NewPicture, Pictures, SaveBlock, SaveCell, SaveDoc, SaveInline, SavePara, SaveRow,
    SaveTable,
};
use super::tests::{package, DOC_RELS, NUMBERING, PKG_RELS, STYLES, W};
use super::{open_path, read_document, read_parts, DocxOpen, Parts};

fn body() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document {W} xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>
<w:p w14:paraId="0A1B2C3D" w:rsidR="00AA"><w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/></w:pPr><w:bookmarkStart w:id="0" w:name="_Toc1"/><w:r><w:t>Title text</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>
<w:p w14:paraId="1A1B2C3D"><w:pPr><w:spacing w:after="120"/><w:jc w:val="both"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Georgia"/><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve">Hello </w:t></w:r><w:r><w:rPr><w:b/><w:lang w:val="en-GB"/></w:rPr><w:t>world</w:t></w:r><w:hyperlink r:id="rIdLink" w:history="1"><w:r><w:rPr><w:u w:val="double"/></w:rPr><w:t xml:space="preserve"> link</w:t></w:r></w:hyperlink></w:p>
<w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>Item one</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>Item two</w:t></w:r></w:p>
<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="2000"/></w:tblGrid>
<w:tr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>Cell A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Cell B</w:t></w:r></w:p></w:tc></w:tr>
</w:tbl>
<w:p><w:r><w:drawing><wp:inline><wp:extent cx="12700" cy="12700"/><wp:docPr id="7" name="Picture 7"/><a:graphic><a:graphicData><pic:pic><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r><w:r><w:t xml:space="preserve"> caption</w:t></w:r></w:p>
<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr>
</w:body></w:document>"#
    )
}

fn sample() -> Vec<u8> {
    let body = body();
    package(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("_rels/.rels", PKG_RELS.as_bytes()),
        ("word/_rels/document.xml.rels", DOC_RELS.as_bytes()),
        ("word/document.xml", body.as_bytes()),
        ("word/styles.xml", STYLES.as_bytes()),
        ("word/numbering.xml", NUMBERING.as_bytes()),
        ("word/media/image1.png", b"\x89PNG fake"),
    ])
}

struct Fixture {
    bytes: Vec<u8>,
    parts: Parts,
    doc: Document,
    entries: std::collections::HashSet<String>,
}

fn fixture() -> Fixture {
    let zip = sample();
    let doc = read_document(Cursor::new(zip.clone())).unwrap().unwrap();
    let mut pkg = Package::open(Cursor::new(zip)).unwrap();
    let parts = read_parts(&mut pkg).unwrap().unwrap();
    let bytes = pkg.read_bytes(&parts.main, u64::MAX).unwrap();
    let entries = pkg.names();
    Fixture {
        bytes,
        parts,
        doc,
        entries,
    }
}

/// What the editor sends for an untouched document.
fn to_save(blocks: &[Block]) -> Vec<SaveBlock> {
    blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(p) if p.locked => SaveBlock::Locked {
                src: p.src.unwrap(),
            },
            Block::Paragraph(p) => SaveBlock::Paragraph(para(p)),
            Block::Table(t) if t.locked => SaveBlock::Locked {
                src: t.src.unwrap(),
            },
            Block::Table(t) => SaveBlock::Table(SaveTable {
                src: t.src.unwrap(),
                rows: t
                    .rows
                    .iter()
                    .map(|r| SaveRow {
                        cells: r
                            .cells
                            .iter()
                            .map(|c| SaveCell {
                                src: c.src.unwrap(),
                                blocks: to_save(&c.blocks),
                            })
                            .collect(),
                    })
                    .collect(),
            }),
            Block::Group(g) => SaveBlock::Locked {
                src: g.src.unwrap(),
            },
        })
        .collect()
}

fn para(p: &Paragraph) -> SavePara {
    SavePara {
        src: p.src,
        style: p.style.clone(),
        align: p.look.align,
        num: p.num.clone(),
        inlines: model_inlines(p),
    }
}

fn para_mut(blocks: &mut [SaveBlock], i: usize) -> &mut SavePara {
    match &mut blocks[i] {
        SaveBlock::Paragraph(p) => p,
        other => panic!("block {i} is not an editable paragraph: {other:?}"),
    }
}

fn reread(f: &Fixture, xml: &[u8]) -> Document {
    // Rebuild the package with the new main part and parse it like a load.
    let mut zip = ZipArchive::new(Cursor::new(sample())).unwrap();
    let mut entries = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == f.parts.main {
            data = xml.to_vec();
        }
        entries.push((name, data));
    }
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_slice()))
        .collect();
    read_document(Cursor::new(package(&refs))).unwrap().unwrap()
}

fn texts(doc: &Document) -> Vec<String> {
    fn walk(blocks: &[Block], out: &mut Vec<String>) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => out.push(
                    p.inlines
                        .iter()
                        .filter_map(|i| match i {
                            Inline::Text(r) => Some(r.text.as_str()),
                            _ => None,
                        })
                        .collect(),
                ),
                Block::Table(t) => {
                    for r in &t.rows {
                        for c in &r.cells {
                            walk(&c.blocks, out);
                        }
                    }
                }
                Block::Group(g) => walk(&g.blocks, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(&doc.blocks, &mut out);
    out
}

fn as_str(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

/// The single changed region between two byte strings.
fn diff_region<'a>(old: &'a [u8], new: &'a [u8]) -> (&'a str, &'a str) {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (
        as_str(&old[prefix..old.len() - suffix]),
        as_str(&new[prefix..new.len() - suffix]),
    )
}

#[test]
fn an_untouched_document_saves_byte_for_byte() {
    let f = fixture();
    let doc = SaveDoc {
        blocks: to_save(&f.doc.blocks),
    };
    assert_eq!(
        rewrite(&f.bytes, &f.parts, &doc, &Pictures::new(), &f.entries)
            .map(|r| r.document)
            .unwrap(),
        f.bytes
    );
}

#[test]
fn editing_text_rewrites_only_that_paragraph_and_keeps_run_properties() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    let p = para_mut(&mut blocks, 1);
    match &mut p.inlines[1] {
        SaveInline::Text { text, .. } => *text = "there & <you>".into(),
        other => panic!("{other:?}"),
    }
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let (old, new) = diff_region(&f.bytes, &out);
    assert!(old.contains("world") && !old.contains("Title text") && !old.contains("Item one"));
    assert!(new.contains("there &amp; &lt;you&gt;"), "{new}");
    let new_p = &as_str(&out)[as_str(&out).find("w14:paraId=\"1A1B2C3D\"").unwrap()..];
    // The paragraph keeps its id, properties, fonts, language, link and underline style.
    assert!(new_p.contains(r#"<w:pPr><w:spacing w:after="120"/><w:jc w:val="both"/></w:pPr>"#));
    assert!(
        new_p.contains(r#"<w:rPr><w:rFonts w:ascii="Georgia"/><w:lang w:val="en-GB"/></w:rPr>"#)
    );
    assert!(new_p.contains(r#"<w:rPr><w:b/><w:lang w:val="en-GB"/></w:rPr>"#));
    assert!(new_p.contains(r#"<w:hyperlink r:id="rIdLink" w:history="1">"#));
    assert!(new_p.contains(r#"<w:u w:val="double"/>"#));
    let doc = reread(&f, &out);
    assert_eq!(texts(&doc)[1], "Hello there & <you> link");
}

#[test]
fn toggles_are_written_against_the_paragraph_style_in_schema_order() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    // Un-bold the heading (bold comes from Heading1) and italicise it.
    match &mut para_mut(&mut blocks, 0).inlines[0] {
        SaveInline::Text { on, off, .. } => {
            *off = marks::BOLD;
            *on = marks::ITALIC | marks::SUPERSCRIPT;
        }
        other => panic!("{other:?}"),
    }
    // Bold that the run already had directly is kept as it was.
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let (_, new) = diff_region(&f.bytes, &out);
    assert!(
        new.contains(r#"<w:rPr><w:b w:val="0"/><w:i/><w:vertAlign w:val="superscript"/></w:rPr>"#),
        "{new}"
    );
    let doc = reread(&f, &out);
    let Block::Paragraph(h) = &doc.blocks[0] else {
        panic!()
    };
    let Inline::Text(run) = &h.inlines[0] else {
        panic!()
    };
    assert_eq!(
        (run.on, run.off),
        (marks::ITALIC | marks::SUPERSCRIPT, marks::BOLD)
    );
}

#[test]
fn splitting_a_paragraph_copies_properties_but_not_ids_or_bookmarks() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    let SaveBlock::Paragraph(mut second) = to_save(&f.doc.blocks).remove(0) else {
        panic!()
    };
    match &mut second.inlines[0] {
        SaveInline::Text { text, .. } => *text = "second half".into(),
        other => panic!("{other:?}"),
    }
    match &mut para_mut(&mut blocks, 0).inlines[0] {
        SaveInline::Text { text, .. } => *text = "Title".into(),
        other => panic!("{other:?}"),
    }
    blocks.insert(1, SaveBlock::Paragraph(second));
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let xml = as_str(&out);
    assert_eq!(xml.matches("0A1B2C3D").count(), 1);
    assert_eq!(xml.matches("bookmarkStart").count(), 1);
    assert!(xml.contains(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/></w:pPr><w:r><w:t>second half</w:t></w:r></w:p>"#), "{xml}");
    let doc = reread(&f, &out);
    assert_eq!(
        &texts(&doc)[..3],
        ["Title", "second half", "Hello world link"]
    );
}

#[test]
fn moves_deletes_and_restyles_blocks() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    // Drop "Item two", move "Item one" after the table, and turn the body
    // paragraph into a heading taken out of any list.
    let item_one = blocks.remove(2);
    blocks.remove(2);
    let table_at = blocks
        .iter()
        .position(|b| matches!(b, SaveBlock::Table(_)))
        .unwrap();
    blocks.insert(table_at + 1, item_one);
    let p = para_mut(&mut blocks, 1);
    p.style = "Heading1".into();
    p.align = None;
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let doc = reread(&f, &out);
    assert_eq!(
        texts(&doc),
        [
            "Title text",
            "Hello world link",
            "Cell A",
            "Cell B",
            "Item one",
            " caption",
            "1"
        ]
    );
    let Block::Paragraph(p) = &doc.blocks[1] else {
        panic!()
    };
    assert_eq!((p.style.as_str(), p.look.align), ("Heading1", None));
    let xml = as_str(&out);
    // pStyle goes first in pPr; the moved list item kept its original bytes.
    assert!(
        xml.contains(r#"<w:pPr><w:pStyle w:val="Heading1"/><w:spacing w:after="120"/></w:pPr>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"</w:tbl>
<w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>Item one</w:t></w:r></w:p>"#) || xml.contains(r#"</w:tbl><w:p><w:pPr><w:pStyle w:val="ListParagraph"/></w:pPr><w:r><w:t>Item one</w:t></w:r></w:p>"#), "{xml}");
}

#[test]
fn lists_are_turned_off_and_on_against_the_style() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    para_mut(&mut blocks, 2).num = None;
    para_mut(&mut blocks, 0).num = Some(ListRef {
        id: "1".into(),
        level: 1,
    });
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let xml = as_str(&out);
    assert!(xml.contains(r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="0"/></w:numPr>"#));
    assert!(xml.contains(r#"<w:pStyle w:val="Heading1"/><w:keepNext/><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr>"#), "{xml}");
    let doc = reread(&f, &out);
    let num = |i: usize| match &doc.blocks[i] {
        Block::Paragraph(p) => p.num.clone(),
        _ => panic!(),
    };
    assert_eq!(num(2), None);
    assert_eq!(num(0).map(|n| n.level), Some(1));
}

#[test]
fn edits_table_cells_in_place_and_refuses_structure_changes() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    let table_at = blocks
        .iter()
        .position(|b| matches!(b, SaveBlock::Table(_)))
        .unwrap();
    let SaveBlock::Table(t) = &mut blocks[table_at] else {
        panic!()
    };
    match &mut t.rows[0].cells[0].blocks[0] {
        SaveBlock::Paragraph(p) => match &mut p.inlines[0] {
            SaveInline::Text { text, .. } => *text = "Edited A".into(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let (old, new) = diff_region(&f.bytes, &out);
    assert_eq!((old, new), ("Cell", "Edited"));

    let mut blocks = to_save(&f.doc.blocks);
    let SaveBlock::Table(t) = &mut blocks[table_at] else {
        panic!()
    };
    t.rows[0].cells.pop();
    let err = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap_err();
    assert!(err.contains("not supported"), "{err}");
}

#[test]
fn pictures_are_kept_verbatim_once_and_locked_content_cannot_be_rewritten() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    let pic = blocks
        .iter()
        .position(|b| matches!(b, SaveBlock::Paragraph(p) if p.inlines.iter().any(|i| matches!(i, SaveInline::Raw { .. }))))
        .unwrap();
    let p = para_mut(&mut blocks, pic);
    let raw = p.inlines[0].clone();
    p.inlines.push(raw);
    p.inlines.push(SaveInline::Text {
        text: "!".into(),
        src: None,
        on: 0,
        off: 0,
        link: None,
        size: None,
    });
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .map(|r| r.document)
    .unwrap();
    let xml = as_str(&out);
    // The duplicate picture is dropped (two drawings with one id corrupt a file).
    assert_eq!(xml.matches("<w:drawing>").count(), 1);
    assert!(xml.contains("<wp:docPr id=\"7\" name=\"Picture 7\"/>"));
    assert_eq!(texts(&reread(&f, &out))[6], " caption!");

    // The field paragraph is locked: sending it as text is refused.
    let mut blocks = to_save(&f.doc.blocks);
    let last = blocks.len() - 1;
    let SaveBlock::Locked { src } = blocks[last] else {
        panic!()
    };
    blocks[last] = SaveBlock::Paragraph(SavePara {
        src: Some(src),
        style: "Normal".into(),
        align: None,
        num: None,
        inlines: vec![],
    });
    assert!(rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries
    )
    .map(|r| r.document)
    .is_err());

    // Unknown sources are refused rather than guessed.
    let mut blocks = to_save(&f.doc.blocks);
    blocks.push(SaveBlock::Locked { src: 3 });
    assert!(rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries
    )
    .map(|r| r.document)
    .is_err());
}

#[test]
fn saves_the_package_atomically_and_detects_conflicts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Plan.docx");
    std::fs::write(&path, sample()).unwrap();
    let DocxOpen::Ready {
        document,
        mtime,
        size,
        hash,
        editable,
    } = open_path(&path).unwrap()
    else {
        panic!()
    };
    assert!(editable);
    let expected = Expected { mtime, size, hash };
    let mut blocks = to_save(&document.blocks);
    match &mut para_mut(&mut blocks, 0).inlines[0] {
        SaveInline::Text { text, .. } => *text = "Saved title".into(),
        other => panic!("{other:?}"),
    }
    let doc = SaveDoc { blocks };

    // Only the timestamp moved: a conflict that may be overwritten.
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(10))
        .unwrap();
    drop(file);
    assert!(matches!(
        save_path(&path, &expected, &doc, &Pictures::new(), false).unwrap(),
        DocxSave::Conflict { overwrite: true }
    ));
    let DocxSave::Saved { open } =
        save_path(&path, &expected, &doc, &Pictures::new(), true).unwrap()
    else {
        panic!()
    };
    let DocxOpen::Ready { document, .. } = *open else {
        panic!()
    };
    assert_eq!(texts(&document)[0], "Saved title");

    // Every other part is copied as it was.
    let mut before = ZipArchive::new(Cursor::new(sample())).unwrap();
    let mut after = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(before.len(), after.len());
    for i in 0..before.len() {
        let (mut a, mut b) = (before.by_index(i).unwrap(), after.by_index(i).unwrap());
        let name = a.name().unwrap().to_string();
        assert_eq!(name, b.name().unwrap());
        if name != "word/document.xml" {
            let (mut x, mut y) = (Vec::new(), Vec::new());
            a.read_to_end(&mut x).unwrap();
            b.read_to_end(&mut y).unwrap();
            assert_eq!(x, y, "{name}");
            assert_eq!(a.compression(), b.compression());
        }
    }

    // The text the edits point into changed: they cannot be applied.
    assert!(matches!(
        save_path(&path, &expected, &doc, &Pictures::new(), true).unwrap(),
        DocxSave::Conflict { overwrite: false }
    ));
}

fn png_file(dir: &std::path::Path) -> std::path::PathBuf {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend_from_slice(&[0, 0, 0, 2, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
    let path = dir.join("staged");
    std::fs::write(&path, &png).unwrap();
    path
}

fn picture(staged: &str, alt: &str) -> SaveInline {
    SaveInline::Image {
        staged: staged.into(),
        width: 72.0,
        height: 36.0,
        alt: alt.into(),
    }
}

#[test]
fn inserts_pictures_with_new_relationships_and_unique_drawing_ids() {
    let f = fixture();
    let dir = tempfile::tempdir().unwrap();
    let mut pictures = Pictures::new();
    pictures.insert(
        "abc".into(),
        NewPicture {
            ext: "png",
            mime: "image/png",
            path: png_file(dir.path()),
        },
    );
    let mut blocks = to_save(&f.doc.blocks);
    let p = para_mut(&mut blocks, 1);
    p.inlines.push(picture("abc", "Logo & mark"));
    p.inlines.push(picture("abc", ""));
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &pictures,
        &f.entries,
    )
    .unwrap();
    let xml = as_str(&out.document);
    // Both drawings share one media part; each gets its own id after the
    // highest one in the document (7).
    assert_eq!(xml.matches(r#"r:embed="rIdTerax1""#).count(), 2);
    assert!(
        xml.contains(r#"<wp:docPr id="8" name="Picture 8" descr="Logo &amp; mark"/>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<wp:docPr id="9" name="Picture 9" descr=""/>"#));
    assert!(xml.contains(r#"<wp:extent cx="914400" cy="457200"/>"#));
    assert_eq!(out.media.len(), 1);
    assert_eq!(out.media[0].part, "word/media/terax-image1.png");
    assert_eq!(out.media[0].target, "media/terax-image1.png");

    // A picture that is no longer staged is refused, not silently dropped.
    let mut blocks = to_save(&f.doc.blocks);
    para_mut(&mut blocks, 1).inlines.push(picture("gone", ""));
    let err = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &pictures,
        &f.entries,
    )
    .err()
    .unwrap();
    assert!(err.contains("no longer available"), "{err}");
}

#[test]
fn declares_content_types_and_relationships_once() {
    let media = vec![Media {
        part: "word/media/terax-image1.png".into(),
        rel_id: "rIdTerax1".into(),
        target: "media/terax-image1.png".into(),
        staged: "abc".into(),
        ext: "png",
        mime: "image/png",
    }];
    assert_eq!(
        add_content_types("<Types/>", &media).unwrap(),
        r#"<Types><Default Extension="png" ContentType="image/png"/></Types>"#
    );
    let declared = r#"<Types xmlns="x"><Default Extension="PNG" ContentType="image/png"/></Types>"#;
    assert_eq!(add_content_types(declared, &media).unwrap(), declared);
    let rels = add_relationships(Some(DOC_RELS), &media).unwrap();
    assert!(rels.ends_with(r#"<Relationship Id="rIdTerax1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/terax-image1.png"/></Relationships>"#));
    assert!(add_relationships(None, &media)
        .unwrap()
        .contains("rIdTerax1"));
}

#[test]
fn font_sizes_are_written_against_the_style() {
    let f = fixture();
    let mut blocks = to_save(&f.doc.blocks);
    let set =
        |blocks: &mut Vec<SaveBlock>, i: usize, j: usize, pt: Option<f32>| match &mut para_mut(
            blocks, i,
        )
        .inlines[j]
        {
            SaveInline::Text { size, .. } => *size = pt,
            other => panic!("{other:?}"),
        };
    // Heading1 is 16pt: 20 is written, 16 is not.
    set(&mut blocks, 0, 0, Some(20.0));
    set(&mut blocks, 1, 0, Some(10.5));
    let out = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .unwrap();
    let xml = as_str(&out.document);
    assert!(xml.contains(r#"<w:r><w:rPr><w:sz w:val="40"/><w:szCs w:val="40"/></w:rPr><w:t>Title text</w:t></w:r>"#), "{xml}");
    assert!(xml.contains(r#"<w:rPr><w:rFonts w:ascii="Georgia"/><w:sz w:val="21"/><w:szCs w:val="21"/><w:lang w:val="en-GB"/></w:rPr>"#), "{xml}");
    let doc = reread(&f, &out.document);
    let Block::Paragraph(h) = &doc.blocks[0] else {
        panic!()
    };
    let Inline::Text(run) = &h.inlines[0] else {
        panic!()
    };
    assert_eq!(run.size, Some(20.0));

    let mut blocks = to_save(&f.doc.blocks);
    set(&mut blocks, 0, 0, Some(16.0));
    let same = rewrite(
        &f.bytes,
        &f.parts,
        &SaveDoc { blocks },
        &Pictures::new(),
        &f.entries,
    )
    .unwrap();
    assert!(!as_str(&same.document).contains("w:sz "));
}

#[test]
fn saves_a_picture_into_the_package() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Plan.docx");
    std::fs::write(&path, sample()).unwrap();
    let DocxOpen::Ready {
        document,
        mtime,
        size,
        hash,
        ..
    } = open_path(&path).unwrap()
    else {
        panic!()
    };
    let mut pictures = Pictures::new();
    pictures.insert(
        "abc".into(),
        NewPicture {
            ext: "png",
            mime: "image/png",
            path: png_file(dir.path()),
        },
    );
    let mut blocks = to_save(&document.blocks);
    para_mut(&mut blocks, 0)
        .inlines
        .push(picture("abc", "Logo"));
    let expected = Expected { mtime, size, hash };
    let DocxSave::Saved { open } =
        save_path(&path, &expected, &SaveDoc { blocks }, &pictures, false).unwrap()
    else {
        panic!()
    };
    let DocxOpen::Ready { document, .. } = *open else {
        panic!()
    };
    let Block::Paragraph(p) = &document.blocks[0] else {
        panic!()
    };
    let Some(Inline::Image(img)) = p.inlines.last() else {
        panic!("{:?}", p.inlines)
    };
    assert_eq!(
        (img.part.as_str(), img.alt.as_str()),
        ("word/media/terax-image1.png", "Logo")
    );
    assert_eq!((img.width, img.height), (72.0, 36.0));

    let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    let mut read = |name: &str| {
        let mut out = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
        out
    };
    assert!(read("[Content_Types].xml").contains(r#"Extension="png""#));
    assert!(read("word/_rels/document.xml.rels").contains(r#"Target="media/terax-image1.png""#));
    let media = zip.by_name("word/media/terax-image1.png").unwrap();
    assert_eq!(media.compression(), zip::CompressionMethod::Stored);
}
