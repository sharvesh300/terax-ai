//! Saving edits without losing what the editor does not model.
//!
//! The frontend sends the edited body as a tree of blocks that point back at
//! the elements they came from by offset (`src`). The save re-reads
//! `word/document.xml`, checks it is byte-for-byte the version the editor
//! opened (by hash), re-runs the same conversion to know what each element
//! looked like, and turns the difference into splices:
//!
//! * an element whose content is unchanged is not touched (its bytes stay);
//! * an edited paragraph is rewritten from its own XML: the start tag,
//!   `w:pPr` and each run's `w:rPr` are copied and only the properties the
//!   editor changed are replaced, in schema order; bookmarks are kept;
//! * a moved element is re-emitted from its original bytes, a deleted one is
//!   cut, a new paragraph takes its properties from the one it was split from
//!   (without its ids, bookmarks or section break);
//! * locked content (fields, content controls, tracked changes, ...) and
//!   pictures are only ever kept verbatim, moved or deleted.
//!
//! Every other part of the package is copied without being decompressed,
//! the new `document.xml` is parsed again before anything is written, and the
//! file is replaced atomically.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::convert::{run_kind, Converter, Place, RunKind};
use super::model::{marks, Align, Block, Inline, ListRef, Paragraph, Table};
use super::package::{Package, MAX_DOCUMENT_BYTES};
use super::styles::{RunProps, Styles};
use super::xml::{self, El};
use super::{open_file, open_path, read_parts, DocxOpen, Parts};

// ---------------------------------------------------------------- hashing

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

pub(crate) fn digest(bytes: &[u8]) -> u64 {
    fnv(FNV_OFFSET, bytes)
}

/// Hashes everything read through it (FNV-1a, same as `digest`).
pub(crate) struct Hashing<R> {
    inner: R,
    hash: u64,
}

impl<R: BufRead> Hashing<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            hash: FNV_OFFSET,
        }
    }

    /// Reads whatever is left, then returns the digest of the whole stream.
    pub fn finish(mut self) -> u64 {
        loop {
            let n = match self.inner.fill_buf() {
                Ok([]) | Err(_) => break,
                Ok(buf) => {
                    self.hash = fnv(self.hash, buf);
                    buf.len()
                }
            };
            self.inner.consume(n);
        }
        self.hash
    }
}

impl<R: BufRead> Read for Hashing<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let buf = self.inner.fill_buf()?;
        let n = buf.len().min(out.len());
        out[..n].copy_from_slice(&buf[..n]);
        self.hash = fnv(self.hash, &buf[..n]);
        self.inner.consume(n);
        Ok(n)
    }
}

impl<R: BufRead> BufRead for Hashing<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amt: usize) {
        if let Ok(buf) = self.inner.fill_buf() {
            let n = amt.min(buf.len());
            self.hash = fnv(self.hash, &buf[..n]);
        }
        self.inner.consume(amt);
    }
}

// ---------------------------------------------------------------- input

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveDoc {
    pub blocks: Vec<SaveBlock>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SaveBlock {
    Paragraph(SavePara),
    Table(SaveTable),
    /// A locked paragraph, a locked table or a group, kept whole.
    Locked {
        src: u32,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavePara {
    #[serde(default)]
    pub src: Option<u32>,
    pub style: String,
    #[serde(default)]
    pub align: Option<Align>,
    #[serde(default)]
    pub num: Option<ListRef>,
    pub inlines: Vec<SaveInline>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTable {
    pub src: u32,
    pub rows: Vec<SaveRow>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRow {
    pub cells: Vec<SaveCell>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveCell {
    pub src: u32,
    pub blocks: Vec<SaveBlock>,
}

#[derive(Debug, Deserialize, Clone, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SaveInline {
    Text {
        text: String,
        #[serde(default)]
        src: Option<u32>,
        #[serde(default)]
        on: u16,
        #[serde(default)]
        off: u16,
        #[serde(default)]
        link: Option<u32>,
        /// Font size in points; `None` inherits the style's.
        #[serde(default)]
        size: Option<f32>,
    },
    Tab,
    Break {
        #[serde(default)]
        page: bool,
    },
    Raw {
        src: u32,
    },
    /// A picture inserted in the editor (`staged` is its staging id), in points.
    Image {
        staged: String,
        width: f32,
        height: f32,
        #[serde(default)]
        alt: String,
    },
}

/// A picture waiting to be written into the package.
#[derive(Debug, Clone)]
pub(crate) struct NewPicture {
    pub ext: &'static str,
    pub mime: &'static str,
    pub path: std::path::PathBuf,
}

/// Staged pictures the save may use, by staging id.
pub(crate) type Pictures = HashMap<String, NewPicture>;

/// A media part a save adds, with the relationship that points at it.
#[derive(Debug, Clone)]
pub(crate) struct Media {
    pub part: String,
    pub rel_id: String,
    pub target: String,
    pub staged: String,
    pub ext: &'static str,
    pub mime: &'static str,
}

pub(crate) struct Rewritten {
    pub document: Vec<u8>,
    pub media: Vec<Media>,
}

/// Staging ids of the pictures a document inserts.
pub(crate) fn staged_ids(doc: &SaveDoc) -> Vec<String> {
    fn walk(blocks: &[SaveBlock], out: &mut Vec<String>) {
        for block in blocks {
            match block {
                SaveBlock::Paragraph(p) => {
                    for inline in &p.inlines {
                        if let SaveInline::Image { staged, .. } = inline {
                            if !out.contains(staged) {
                                out.push(staged.clone());
                            }
                        }
                    }
                }
                SaveBlock::Table(t) => {
                    for row in &t.rows {
                        for cell in &row.cells {
                            walk(&cell.blocks, out);
                        }
                    }
                }
                SaveBlock::Locked { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&doc.blocks, &mut out);
    out
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Expected {
    pub mtime: u64,
    pub size: u64,
    pub hash: String,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocxSave {
    /// Written; the document as it now is on disk (new offsets).
    Saved { open: Box<DocxOpen> },
    /// The file changed since it was opened. `overwrite` says whether the
    /// edits can still be applied (only its timestamp or size moved, not the
    /// document text they point into).
    Conflict { overwrite: bool },
}

// ---------------------------------------------------------------- pictures

const EMU_PER_PT: f32 = 12_700.0;
const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const IMAGE_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// The element name prefix (with colon) of a part's root, from its last
/// closing tag, so added elements match (`""` for a default namespace).
fn root_prefix(xml: &str, local: &str) -> Option<String> {
    let at = xml
        .rfind(&format!("{local}>"))
        .or_else(|| xml.find(local))?;
    let before = &xml[..at];
    let start = before.rfind(['<', '/'])? + 1;
    Some(before[start..].to_string())
}

/// Inserts `items` as the last children of the part's root element.
fn append_to_root(xml: &str, local: &str, items: &str) -> Result<String, String> {
    let prefix = root_prefix(xml, local).ok_or("unexpected package part layout")?;
    let close = format!("</{prefix}{local}>");
    if let Some(at) = xml.rfind(&close) {
        return Ok(format!("{}{items}{}", &xml[..at], &xml[at..]));
    }
    // A root with no children: `<Types .../>`.
    let open = format!("<{prefix}{local}");
    let start = xml.find(&open).ok_or("unexpected package part layout")?;
    let end = start
        + xml[start..]
            .find("/>")
            .ok_or("unexpected package part layout")?;
    Ok(format!("{}>{items}{close}{}", &xml[..end], &xml[end + 2..]))
}

/// Adds the relationships for new media to a part's `.rels`.
pub(crate) fn add_relationships(xml: Option<&str>, media: &[Media]) -> Result<String, String> {
    const EMPTY: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#;
    let xml = xml.unwrap_or(EMPTY);
    let prefix = root_prefix(xml, "Relationships").unwrap_or_default();
    let items: String = media
        .iter()
        .map(|m| {
            format!(
                r#"<{prefix}Relationship Id="{}" Type="{IMAGE_REL}" Target="{}"/>"#,
                escape_attr(&m.rel_id),
                escape_attr(&m.target)
            )
        })
        .collect();
    append_to_root(xml, "Relationships", &items)
}

/// Declares a content type for each new media extension that lacks one.
pub(crate) fn add_content_types(xml: &str, media: &[Media]) -> Result<String, String> {
    let declared: HashSet<String> = xml::children_of_root(xml.as_bytes())?
        .iter()
        .filter(|el| &*el.name == "Default")
        .filter_map(|el| el.attr("Extension").map(|e| e.to_ascii_lowercase()))
        .collect();
    let prefix = root_prefix(xml, "Types").unwrap_or_default();
    let mut added = HashSet::new();
    let mut items = String::new();
    for m in media {
        if !declared.contains(m.ext) && added.insert(m.ext) {
            items.push_str(&format!(
                r#"<{prefix}Default Extension="{}" ContentType="{}"/>"#,
                m.ext, m.mime
            ));
        }
    }
    if items.is_empty() {
        return Ok(xml.to_string());
    }
    append_to_root(xml, "Types", &items)
}

// ---------------------------------------------------------------- schema order

const PPR_ORDER: &[&str] = &[
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "rPr",
    "sectPr",
    "pPrChange",
];

const RPR_ORDER: &[&str] = &[
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
];

fn rank(order: &[&str], name: &str) -> usize {
    order.iter().position(|n| *n == name).unwrap_or(order.len())
}

/// A properties element rebuilt from the original's children (kept as raw
/// bytes) and new ones, ordered as the schema requires.
struct Props<'b> {
    order: &'static [&'static str],
    kids: Vec<(usize, Vec<u8>)>,
    open: Option<&'b [u8]>,
    close: Option<&'b [u8]>,
}

impl<'b> Props<'b> {
    fn from(
        order: &'static [&'static str],
        el: Option<&El>,
        bytes: &'b [u8],
        keep: impl Fn(&El) -> bool,
    ) -> Self {
        let mut kids = Vec::new();
        let (mut open, mut close) = (None, None);
        if let Some(el) = el {
            if el.span.open_end != el.span.end {
                open = Some(&bytes[el.span.start as usize..el.span.open_end as usize]);
                close = Some(&bytes[el.span.close_start as usize..el.span.end as usize]);
            }
            for kid in el.children() {
                if keep(kid) {
                    kids.push((
                        rank(order, &kid.name),
                        bytes[kid.span.start as usize..kid.span.end as usize].to_vec(),
                    ));
                }
            }
        }
        Props {
            order,
            kids,
            open,
            close,
        }
    }

    fn insert(&mut self, name: &str, xml: String) {
        let r = rank(self.order, name);
        let at = self
            .kids
            .iter()
            .position(|(other, _)| *other > r)
            .unwrap_or(self.kids.len());
        self.kids.insert(at, (r, xml.into_bytes()));
    }

    fn write(self, w: &str, tag: &str, out: &mut Vec<u8>) {
        if self.kids.is_empty() {
            return;
        }
        match self.open {
            Some(open) => out.extend_from_slice(open),
            None => out.extend_from_slice(format!("<{w}:{tag}>").as_bytes()),
        }
        for (_, kid) in self.kids {
            out.extend_from_slice(&kid);
        }
        match self.close {
            Some(close) => out.extend_from_slice(close),
            None => out.extend_from_slice(format!("</{w}:{tag}>").as_bytes()),
        }
    }
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if xml_char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// Characters XML 1.0 allows in content.
fn xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && c != '\u{FFFE}' && c != '\u{FFFF}')
}

fn escape_text(value: &str, out: &mut Vec<u8>) {
    for c in value.chars() {
        match c {
            '&' => out.extend_from_slice(b"&amp;"),
            '<' => out.extend_from_slice(b"&lt;"),
            '>' => out.extend_from_slice(b"&gt;"),
            c if xml_char(c) && c != '\t' && c != '\n' && c != '\r' => {
                out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes())
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- planning

struct Edit {
    start: u32,
    end: u32,
    text: Vec<u8>,
}

fn apply(bytes: &[u8], base: u32, mut edits: Vec<Edit>) -> Result<Vec<u8>, String> {
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = base;
    for edit in edits {
        if edit.start < at {
            return Err("internal error: overlapping document edits".into());
        }
        out.extend_from_slice(&bytes[(at - base) as usize..(edit.start - base) as usize]);
        out.extend_from_slice(&edit.text);
        at = edit.end;
    }
    out.extend_from_slice(&bytes[(at - base) as usize..]);
    Ok(out)
}

/// What the conversion made of an element, by offset.
enum Seen<'m> {
    Para(&'m Paragraph),
    Table(&'m Table),
    Group,
}

fn index_model<'m>(blocks: &'m [Block], out: &mut HashMap<u32, Seen<'m>>) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                if let Some(src) = p.src {
                    out.insert(src, Seen::Para(p));
                }
            }
            Block::Table(t) => {
                if let Some(src) = t.src {
                    out.insert(src, Seen::Table(t));
                }
                for row in &t.rows {
                    for cell in &row.cells {
                        index_model(&cell.blocks, out);
                    }
                }
            }
            Block::Group(g) => {
                if let Some(src) = g.src {
                    out.insert(src, Seen::Group);
                }
            }
        }
    }
}

fn block_src(block: &Block) -> Option<u32> {
    match block {
        Block::Paragraph(p) => p.src,
        Block::Table(t) => t.src,
        Block::Group(g) => g.src,
    }
}

/// The model's inlines in the form the editor sends, for "unchanged" checks.
pub(crate) fn model_inlines(p: &Paragraph) -> Vec<SaveInline> {
    let mut out = Vec::new();
    for inline in &p.inlines {
        if let Some(src) = inline.raw_src() {
            out.push(SaveInline::Raw { src });
            continue;
        }
        match inline {
            Inline::Text(run) => out.push(SaveInline::Text {
                text: run.text.clone(),
                src: run.src,
                on: run.on & marks::EDITABLE,
                off: run.off & marks::EDITABLE,
                link: run.link,
                size: run.size,
            }),
            Inline::Tab => out.push(SaveInline::Tab),
            Inline::Break { page } => out.push(SaveInline::Break { page: *page }),
            _ => {}
        }
    }
    normalize(out)
}

/// Joins adjacent text with the same attributes and drops empty text.
fn normalize(inlines: Vec<SaveInline>) -> Vec<SaveInline> {
    let mut out: Vec<SaveInline> = Vec::with_capacity(inlines.len());
    for inline in inlines {
        if let SaveInline::Text {
            text,
            src,
            on,
            off,
            link,
            size,
        } = &inline
        {
            if text.is_empty() {
                continue;
            }
            if let Some(SaveInline::Text {
                text: prev,
                src: psrc,
                on: pon,
                off: poff,
                link: plink,
                size: psize,
            }) = out.last_mut()
            {
                if psrc == src && pon == on && poff == off && plink == link && psize == size {
                    prev.push_str(text);
                    continue;
                }
            }
        }
        out.push(inline);
    }
    out
}

struct Planner<'a> {
    bytes: &'a [u8],
    w: String,
    els: HashMap<u32, &'a El>,
    model: HashMap<u32, Seen<'a>>,
    styles: &'a Styles,
    parts: &'a Parts,
    /// Sources already placed once; a second appearance is a copy.
    used: HashSet<u32>,
    pictures: &'a Pictures,
    /// Package parts that exist or are being added.
    part_names: HashSet<String>,
    rel_ids: HashSet<String>,
    media: Vec<Media>,
    next_drawing_id: u64,
    /// Folder of the main part (`word`), where media goes.
    dir: String,
}

#[derive(PartialEq)]
enum Role {
    /// Stays where it is in the file.
    Anchored,
    /// First appearance, but out of its original order or container.
    Moved,
    /// Appears again, or is new.
    Copy,
}

impl<'a> Planner<'a> {
    fn raw(&self, el: &El) -> &'a [u8] {
        &self.bytes[el.span.start as usize..el.span.end as usize]
    }

    fn el(&self, src: u32, names: &[&str]) -> Result<&'a El, String> {
        self.els
            .get(&src)
            .copied()
            .filter(|el| names.contains(&&*el.name))
            .ok_or_else(|| {
                format!("the edit refers to content that is not in the document ({src})")
            })
    }

    fn src(block: &SaveBlock) -> Option<u32> {
        match block {
            SaveBlock::Paragraph(p) => p.src,
            SaveBlock::Table(t) => Some(t.src),
            SaveBlock::Locked { src } => Some(*src),
        }
    }

    /// Edits for one container (the body, or a cell): `originals` are the
    /// offsets of the blocks it showed, in order.
    fn container(
        &mut self,
        items: &[SaveBlock],
        originals: &[u32],
        fallback: u32,
        edits: &mut Vec<Edit>,
    ) -> Result<(), String> {
        let original_set: HashSet<u32> = originals.iter().copied().collect();
        let mut roles = Vec::with_capacity(items.len());
        let mut last: Option<u32> = None;
        let mut anchored = HashSet::new();
        for item in items {
            if let Some(src) = Self::src(item) {
                if !self.els.contains_key(&src) {
                    return Err(format!(
                        "the edit refers to content that is not in the document ({src})"
                    ));
                }
            }
            let role = match Self::src(item) {
                Some(src) if self.used.contains(&src) => Role::Copy,
                Some(src) if original_set.contains(&src) && last.is_none_or(|l| src > l) => {
                    last = Some(src);
                    anchored.insert(src);
                    self.used.insert(src);
                    Role::Anchored
                }
                Some(src) if self.els.contains_key(&src) => {
                    self.used.insert(src);
                    Role::Moved
                }
                _ => Role::Copy,
            };
            roles.push(role);
        }

        for &src in originals {
            if !anchored.contains(&src) {
                let el = self.el(
                    src,
                    &[
                        "p",
                        "tbl",
                        "sdt",
                        "customXml",
                        "ins",
                        "moveTo",
                        "AlternateContent",
                    ],
                )?;
                edits.push(Edit {
                    start: el.span.start,
                    end: el.span.end,
                    text: Vec::new(),
                });
            }
        }

        let mut insert_at = originals
            .first()
            .and_then(|src| self.els.get(src))
            .map(|el| el.span.start)
            .unwrap_or(fallback);
        let mut pending = Vec::new();
        for (item, role) in items.iter().zip(roles) {
            if role == Role::Anchored {
                if !pending.is_empty() {
                    edits.push(Edit {
                        start: insert_at,
                        end: insert_at,
                        text: std::mem::take(&mut pending),
                    });
                }
                let src = Self::src(item).expect("anchored items have a source");
                let el = *self.els.get(&src).expect("anchored items exist");
                self.in_place(item, el, edits)?;
                insert_at = el.span.end;
            } else {
                self.render(item, role, &mut pending)?;
            }
        }
        if !pending.is_empty() {
            edits.push(Edit {
                start: insert_at,
                end: insert_at,
                text: pending,
            });
        }
        Ok(())
    }

    fn model_para(&self, src: u32) -> Option<&'a Paragraph> {
        match self.model.get(&src) {
            Some(Seen::Para(p)) => Some(p),
            _ => None,
        }
    }

    fn unchanged(&self, model: &Paragraph, save: &SavePara) -> bool {
        model.style == save.style
            && model.look.align == save.align
            && model.num == save.num
            && model_inlines(model) == normalize(save.inlines.clone())
    }

    fn in_place(
        &mut self,
        item: &SaveBlock,
        el: &'a El,
        edits: &mut Vec<Edit>,
    ) -> Result<(), String> {
        match item {
            SaveBlock::Paragraph(save) => {
                let model = self
                    .model_para(el.span.start)
                    .filter(|m| !m.locked && &*el.name == "p")
                    .ok_or("a locked paragraph was edited")?;
                if !self.unchanged(model, save) {
                    let mut text = Vec::new();
                    self.paragraph(save, Some((el, model)), true, &mut text)?;
                    edits.push(Edit {
                        start: el.span.start,
                        end: el.span.end,
                        text,
                    });
                }
            }
            SaveBlock::Table(save) => self.table_edits(save, el, edits)?,
            SaveBlock::Locked { .. } => {}
        }
        Ok(())
    }

    fn render(&mut self, item: &SaveBlock, role: Role, out: &mut Vec<u8>) -> Result<(), String> {
        match item {
            SaveBlock::Paragraph(save) => {
                let template = save
                    .src
                    .and_then(|src| self.els.get(&src).copied())
                    .filter(|el| &*el.name == "p")
                    .and_then(|el| Some((el, self.model_para(el.span.start)?)))
                    .filter(|(_, m)| !m.locked);
                match (role, template) {
                    (Role::Moved, Some((el, model))) if self.unchanged(model, save) => {
                        out.extend_from_slice(self.raw(el))
                    }
                    (Role::Moved, Some(t)) => self.paragraph(save, Some(t), true, out)?,
                    (Role::Moved, None) if save.src.is_some() => {
                        return Err("a locked paragraph was edited".into())
                    }
                    (_, t) => self.paragraph(save, t, false, out)?,
                }
            }
            SaveBlock::Table(save) => {
                if role == Role::Moved {
                    let el = self.el(save.src, &["tbl"])?;
                    let mut inner = Vec::new();
                    self.table_edits(save, el, &mut inner)?;
                    out.extend(apply(self.raw(el), el.span.start, inner)?);
                }
                // A second copy of a table is not supported; it is dropped.
            }
            SaveBlock::Locked { src } => {
                if role == Role::Moved {
                    let el = self.el(
                        *src,
                        &[
                            "p",
                            "tbl",
                            "sdt",
                            "customXml",
                            "ins",
                            "moveTo",
                            "AlternateContent",
                        ],
                    )?;
                    out.extend_from_slice(self.raw(el));
                }
            }
        }
        Ok(())
    }

    fn table_edits(
        &mut self,
        save: &SaveTable,
        el: &'a El,
        edits: &mut Vec<Edit>,
    ) -> Result<(), String> {
        let model = match self.model.get(&el.span.start) {
            Some(Seen::Table(t)) if !t.locked => *t,
            _ => return Err("a locked table was edited".into()),
        };
        let expected: Vec<Vec<Option<u32>>> = model
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| c.src).collect())
            .collect();
        let got: Vec<Vec<Option<u32>>> = save
            .rows
            .iter()
            .map(|r| r.cells.iter().map(|c| Some(c.src)).collect())
            .collect();
        if expected != got {
            return Err("adding or removing table rows and cells is not supported yet".into());
        }
        for (row, save_row) in model.rows.iter().zip(&save.rows) {
            for (cell, save_cell) in row.cells.iter().zip(&save_row.cells) {
                let tc = self.el(save_cell.src, &["tc"])?;
                let originals: Vec<u32> = cell.blocks.iter().filter_map(block_src).collect();
                if save_cell.blocks.is_empty() {
                    return Err("a table cell needs a paragraph".into());
                }
                self.container(&save_cell.blocks, &originals, tc.span.close_start, edits)?;
            }
        }
        Ok(())
    }

    /// Writes a paragraph. `template` is the paragraph it comes from (kept
    /// properties); `keep_ids` keeps its start tag and bookmarks, which only
    /// the paragraph's first appearance may do.
    fn paragraph(
        &mut self,
        save: &SavePara,
        template: Option<(&'a El, &'a Paragraph)>,
        keep_ids: bool,
        out: &mut Vec<u8>,
    ) -> Result<(), String> {
        let w = self.w.clone();
        let style = if self.styles.is_paragraph_style(&save.style) {
            save.style.clone()
        } else {
            self.styles.default_id()
        };
        let num = save.num.clone().filter(|n| self.parts.numbering.has(&n.id));
        let p_el = template.map(|(el, _)| el);
        let model = template.map(|(_, m)| m);

        // Start tag.
        match p_el {
            Some(el) if keep_ids => {
                let tag = &self.bytes[el.span.start as usize..el.span.open_end as usize];
                if tag.ends_with(b"/>") {
                    out.extend_from_slice(&tag[..tag.len() - 2]);
                    out.push(b'>');
                } else {
                    out.extend_from_slice(tag);
                }
            }
            _ => out.extend_from_slice(format!("<{w}:p>").as_bytes()),
        }

        // Properties: copied, with only what changed replaced.
        let style_changed = model.is_none_or(|m| m.style != style);
        let align_changed = model.is_none_or(|m| m.look.align != save.align);
        let num_changed = model.is_none_or(|m| m.num != num);
        let ppr = p_el.and_then(|el| el.child("pPr"));
        let mut props = Props::from(PPR_ORDER, ppr, self.bytes, |kid| match &*kid.name {
            "pStyle" => !style_changed,
            "jc" => !align_changed,
            "numPr" => !(num_changed || style_changed),
            "sectPr" | "pPrChange" => keep_ids,
            _ => true,
        });
        if style_changed && style != self.styles.default_id() {
            props.insert(
                "pStyle",
                format!(r#"<{w}:pStyle {w}:val="{}"/>"#, escape_attr(&style)),
            );
        }
        if align_changed {
            if let Some(align) = save.align {
                props.insert("jc", format!(r#"<{w}:jc {w}:val="{}"/>"#, align.word()));
            }
        }
        if num_changed || style_changed {
            let from_style = self.styles.info(&style).num;
            if num != from_style {
                let (id, level) = match &num {
                    Some(n) => (n.id.as_str(), n.level.min(8)),
                    None => ("0", 0),
                };
                props.insert(
                    "numPr",
                    format!(
                        r#"<{w}:numPr><{w}:ilvl {w}:val="{level}"/><{w}:numId {w}:val="{}"/></{w}:numPr>"#,
                        escape_attr(id)
                    ),
                );
            }
        }
        props.write(&w, "pPr", out);

        // Bookmarks stay with the paragraph's first appearance.
        if let (Some(el), true) = (p_el, keep_ids) {
            for kid in el.children() {
                if matches!(&*kid.name, "bookmarkStart" | "bookmarkEnd") {
                    out.extend_from_slice(self.raw(kid));
                }
            }
        }

        // Runs, grouped into their hyperlinks.
        let para_run = self.styles.para_style(Some(&style)).run;
        let inlines = normalize(save.inlines.clone());
        let mut i = 0;
        let mut last_template: Option<u32> = None;
        while i < inlines.len() {
            let link = match &inlines[i] {
                SaveInline::Text { link, .. } => *link,
                _ => None,
            };
            let wrapper = link
                .and_then(|id| self.els.get(&id).copied())
                .filter(|el| &*el.name == "hyperlink");
            if let Some(h) = wrapper {
                let tag = &self.bytes[h.span.start as usize..h.span.open_end as usize];
                if tag.ends_with(b"/>") {
                    out.extend_from_slice(&tag[..tag.len() - 2]);
                    out.push(b'>');
                } else {
                    out.extend_from_slice(tag);
                }
            }
            while i < inlines.len() {
                let this_link = match &inlines[i] {
                    SaveInline::Text { link, .. } => *link,
                    _ => None,
                };
                if this_link != link {
                    break;
                }
                self.inline(&inlines[i], &para_run, &mut last_template, out)?;
                i += 1;
            }
            if let Some(h) = wrapper {
                if h.span.close_start != h.span.end {
                    out.extend_from_slice(
                        &self.bytes[h.span.close_start as usize..h.span.end as usize],
                    );
                } else {
                    out.extend_from_slice(format!("</{w}:hyperlink>").as_bytes());
                }
            }
        }
        out.extend_from_slice(format!("</{w}:p>").as_bytes());
        Ok(())
    }

    fn inline(
        &mut self,
        inline: &SaveInline,
        para_run: &RunProps,
        last_template: &mut Option<u32>,
        out: &mut Vec<u8>,
    ) -> Result<(), String> {
        let w = self.w.clone();
        match inline {
            SaveInline::Raw { src } => {
                if self.used.insert(*src) {
                    let el = self.el(*src, &["r"])?;
                    if run_kind(el) != Some(RunKind::Raw) {
                        return Err("the edit refers to a run that is not a picture or note".into());
                    }
                    out.extend_from_slice(self.raw(el));
                }
                // A second copy of a picture or note reference is dropped:
                // duplicate drawing ids and note references corrupt the file.
            }
            SaveInline::Image {
                staged,
                width,
                height,
                alt,
            } => {
                let rel = self.picture_rel(staged)?;
                let id = self.next_drawing_id;
                self.next_drawing_id += 1;
                let cx = (width.clamp(1.0, 2000.0) * EMU_PER_PT).round() as u64;
                let cy = (height.clamp(1.0, 4000.0) * EMU_PER_PT).round() as u64;
                let alt = escape_attr(alt);
                out.extend_from_slice(
                    format!(
                        concat!(
                            r#"<{w}:r><{w}:drawing><wp:inline distT="0" distB="0" distL="0" distR="0" xmlns:wp="{wp}">"#,
                            r#"<wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>"#,
                            r#"<wp:docPr id="{id}" name="Picture {id}" descr="{alt}"/>"#,
                            r#"<wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a="{a}" noChangeAspect="1"/></wp:cNvGraphicFramePr>"#,
                            r#"<a:graphic xmlns:a="{a}"><a:graphicData uri="{pic}"><pic:pic xmlns:pic="{pic}">"#,
                            r#"<pic:nvPicPr><pic:cNvPr id="0" name="Picture {id}" descr="{alt}"/><pic:cNvPicPr/></pic:nvPicPr>"#,
                            r#"<pic:blipFill><a:blip r:embed="{rel}" xmlns:r="{r}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
                            r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr>"#,
                            r#"</pic:pic></a:graphicData></a:graphic></wp:inline></{w}:drawing></{w}:r>"#,
                        ),
                        w = w,
                        wp = NS_WP,
                        a = NS_A,
                        pic = NS_PIC,
                        r = NS_R,
                        cx = cx,
                        cy = cy,
                        id = id,
                        alt = alt,
                        rel = rel,
                    )
                    .as_bytes(),
                );
            }
            SaveInline::Text {
                text,
                src,
                on,
                off,
                size,
                ..
            } => {
                *last_template = *src;
                out.extend_from_slice(format!("<{w}:r>").as_bytes());
                self.run_props(*src, Some((*on, *off, *size)), para_run, out);
                let mut piece = String::new();
                let flush = |piece: &mut String, out: &mut Vec<u8>| {
                    if !piece.is_empty() {
                        // Word marks only text whose spaces would otherwise collapse.
                        let preserve =
                            piece.starts_with(' ') || piece.ends_with(' ') || piece.contains("  ");
                        if preserve {
                            out.extend_from_slice(
                                format!(r#"<{w}:t xml:space="preserve">"#).as_bytes(),
                            );
                        } else {
                            out.extend_from_slice(format!("<{w}:t>").as_bytes());
                        }
                        escape_text(piece, out);
                        out.extend_from_slice(format!("</{w}:t>").as_bytes());
                        piece.clear();
                    }
                };
                for c in text.chars() {
                    match c {
                        '\t' => {
                            flush(&mut piece, out);
                            out.extend_from_slice(format!("<{w}:tab/>").as_bytes());
                        }
                        '\n' => {
                            flush(&mut piece, out);
                            out.extend_from_slice(format!("<{w}:br/>").as_bytes());
                        }
                        c => piece.push(c),
                    }
                }
                flush(&mut piece, out);
                out.extend_from_slice(format!("</{w}:r>").as_bytes());
            }
            SaveInline::Tab | SaveInline::Break { .. } => {
                out.extend_from_slice(format!("<{w}:r>").as_bytes());
                self.run_props(*last_template, None, para_run, out);
                match inline {
                    SaveInline::Tab => out.extend_from_slice(format!("<{w}:tab/>").as_bytes()),
                    SaveInline::Break { page: true } => {
                        out.extend_from_slice(format!(r#"<{w}:br {w}:type="page"/>"#).as_bytes())
                    }
                    _ => out.extend_from_slice(format!("<{w}:br/>").as_bytes()),
                }
                out.extend_from_slice(format!("</{w}:r>").as_bytes());
            }
        }
        Ok(())
    }

    /// The relationship id of a staged picture, adding its media part on
    /// first use (later uses share it).
    fn picture_rel(&mut self, staged: &str) -> Result<String, String> {
        if let Some(m) = self.media.iter().find(|m| m.staged == staged) {
            return Ok(m.rel_id.clone());
        }
        let pic = self
            .pictures
            .get(staged)
            .ok_or("a picture added to the document is no longer available; insert it again")?;
        let mut n = self.media.len() + 1;
        let (part, rel_id) = loop {
            let part = format!("{}/media/terax-image{n}.{}", self.dir, pic.ext);
            let rel_id = format!("rIdTerax{n}");
            if !self.part_names.contains(&part) && !self.rel_ids.contains(&rel_id) {
                break (part, rel_id);
            }
            n += 1;
        };
        self.part_names.insert(part.clone());
        self.rel_ids.insert(rel_id.clone());
        let target = match part.strip_prefix(&format!("{}/", self.dir)) {
            Some(rel) if !self.dir.is_empty() => rel.to_string(),
            _ => format!("/{part}"),
        };
        self.media.push(Media {
            part,
            rel_id: rel_id.clone(),
            target,
            staged: staged.to_string(),
            ext: pic.ext,
            mime: pic.mime,
        });
        Ok(rel_id)
    }

    /// A run's properties: the template run's, with the editor's toggles and
    /// size written only where they differ from what the styles give.
    fn run_props(
        &self,
        template: Option<u32>,
        toggles: Option<(u16, u16, Option<f32>)>,
        para_run: &RunProps,
        out: &mut Vec<u8>,
    ) {
        let w = &self.w;
        let rpr = template
            .and_then(|src| self.els.get(&src).copied())
            .filter(|el| &*el.name == "r")
            .and_then(|r| r.child("rPr"));
        let Some((on, off, size)) = toggles else {
            Props::from(RPR_ORDER, rpr, self.bytes, |_| true).write(w, "rPr", out);
            return;
        };
        let direct = rpr.map(RunProps::parse).unwrap_or_default();
        let mut inherited = para_run.clone();
        if let Some(id) = &direct.style {
            inherited.over(&self.styles.char_style(id));
        }
        let half_points = |pt: f32| (pt * 2.0).round().clamp(2.0, 3276.0) as u32;
        let size_want = size
            .map(half_points)
            .filter(|&h| Some(h) != inherited.size.map(half_points));
        let size_had = direct.size.map(half_points);
        let keep_size = size_want == size_had;
        let inherited = inherited.marks();
        let (old_on, old_off) = direct.toggles();

        // Desired direct value per toggle, `None` to inherit.
        let want = |bit: u16| -> Option<bool> {
            let desired = if on & bit != 0 {
                Some(true)
            } else if off & bit != 0 {
                Some(false)
            } else {
                None
            };
            desired.filter(|&d| d != (inherited & bit != 0))
        };
        let had = |bit: u16| -> Option<bool> {
            if old_on & bit != 0 {
                Some(true)
            } else if old_off & bit != 0 {
                Some(false)
            } else {
                None
            }
        };
        let simple = [
            (marks::BOLD, "b"),
            (marks::ITALIC, "i"),
            (marks::UNDERLINE, "u"),
            (marks::STRIKE, "strike"),
        ];
        let vert_want = {
            let sup = want(marks::SUPERSCRIPT);
            let sub = want(marks::SUBSCRIPT);
            match (sup, sub) {
                (Some(true), _) => Some("superscript"),
                (_, Some(true)) => Some("subscript"),
                (Some(false), _) | (_, Some(false)) => Some("baseline"),
                _ => None,
            }
        };
        let vert_had = match direct.vert {
            Some(marks::SUPERSCRIPT) => Some("superscript"),
            Some(marks::SUBSCRIPT) => Some("subscript"),
            Some(_) => Some("baseline"),
            None => None,
        };
        let keep_vert = vert_want == vert_had;
        let changed: Vec<(u16, &str)> = simple
            .iter()
            .copied()
            .filter(|(bit, _)| want(*bit) != had(*bit))
            .collect();
        let mut props = Props::from(RPR_ORDER, rpr, self.bytes, |kid| {
            let name = &*kid.name;
            if name == "vertAlign" {
                return keep_vert;
            }
            if name == "sz" || name == "szCs" {
                return keep_size;
            }
            let toggle = match name {
                "b" => marks::BOLD,
                "i" => marks::ITALIC,
                "u" => marks::UNDERLINE,
                "strike" | "dstrike" => marks::STRIKE,
                _ => return true,
            };
            !changed.iter().any(|(bit, _)| *bit == toggle)
        });
        for (bit, name) in changed {
            if let Some(value) = want(bit) {
                let xml = match (name, value) {
                    ("u", true) => format!(r#"<{w}:u {w}:val="single"/>"#),
                    ("u", false) => format!(r#"<{w}:u {w}:val="none"/>"#),
                    (name, true) => format!("<{w}:{name}/>"),
                    (name, false) => format!(r#"<{w}:{name} {w}:val="0"/>"#),
                };
                props.insert(name, xml);
            }
        }
        if !keep_vert {
            if let Some(v) = vert_want {
                props.insert("vertAlign", format!(r#"<{w}:vertAlign {w}:val="{v}"/>"#));
            }
        }
        if !keep_size {
            if let Some(h) = size_want {
                props.insert("sz", format!(r#"<{w}:sz {w}:val="{h}"/>"#));
                props.insert("szCs", format!(r#"<{w}:szCs {w}:val="{h}"/>"#));
            }
        }
        props.write(w, "rPr", out);
    }
}

/// The namespace prefix the main document uses for WordprocessingML.
fn main_prefix(bytes: &[u8], body: &El) -> Result<String, String> {
    let tag = &bytes[body.span.start as usize..body.span.open_end as usize];
    let name = tag
        .get(1..)
        .and_then(|t| {
            t.split(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/')
                .next()
        })
        .unwrap_or_default();
    match std::str::from_utf8(name)
        .ok()
        .and_then(|n| n.split_once(':'))
    {
        Some((prefix, "body")) if !prefix.is_empty() => Ok(prefix.to_string()),
        _ => Err("this document's XML layout is not supported for saving".into()),
    }
}

/// Applies `doc` to `document.xml` (as opened, `bytes`) and returns the new
/// part plus the media parts it now refers to. Pure: no file access.
/// `entries` are the package's part names (new parts must not collide).
pub(crate) fn rewrite(
    bytes: &[u8],
    parts: &Parts,
    doc: &SaveDoc,
    pictures: &Pictures,
    entries: &HashSet<String>,
) -> Result<Rewritten, String> {
    let mut body = None;
    xml::stream(bytes, 1, |_, el| {
        if &*el.name == "body" {
            body = Some(el);
            return Ok(std::ops::ControlFlow::Break(()));
        }
        Ok(std::ops::ControlFlow::Continue(()))
    })?;
    let body = body.ok_or("the document has no body")?;
    let w = main_prefix(bytes, &body)?;

    let mut conv = Converter::new(&parts.styles, &parts.numbering, &parts.rels);
    let mut blocks = Vec::new();
    for child in body.children() {
        conv.block(child, Place::Body, &mut blocks);
    }
    if conv.truncated {
        return Err("this document is too long to edit".into());
    }

    let mut els = HashMap::new();
    let mut max_drawing_id = 0u64;
    for el in body.descendants() {
        els.insert(el.span.start, el);
        if &*el.name == "docPr" {
            if let Some(id) = el.attr("id").and_then(|v| v.parse::<u64>().ok()) {
                max_drawing_id = max_drawing_id.max(id);
            }
        }
    }
    let mut model = HashMap::new();
    index_model(&blocks, &mut model);

    let originals: Vec<u32> = blocks.iter().filter_map(block_src).collect();
    let fallback = body
        .children()
        .filter(|c| &*c.name == "sectPr")
        .last()
        .map(|s| s.span.start)
        .unwrap_or(body.span.close_start);
    let mut planner = Planner {
        bytes,
        w,
        els,
        model,
        styles: &parts.styles,
        parts,
        used: HashSet::new(),
        pictures,
        part_names: entries.clone(),
        rel_ids: parts.rels.keys().cloned().collect(),
        media: Vec::new(),
        next_drawing_id: max_drawing_id.saturating_add(1).min(u32::MAX as u64),
        dir: parts
            .main
            .rsplit_once('/')
            .map(|(d, _)| d.to_string())
            .unwrap_or_default(),
    };
    let mut edits = Vec::new();
    planner.container(&doc.blocks, &originals, fallback, &mut edits)?;
    let media = std::mem::take(&mut planner.media);
    let out = apply(bytes, 0, edits)?;

    // The result must parse, and every paragraph it now has must convert.
    xml::stream(out.as_slice(), 2, |_, _| {
        Ok(std::ops::ControlFlow::Continue(()))
    })?;
    Ok(Rewritten {
        document: out,
        media,
    })
}

/// Writes the package at `path` with `document` as its main part and the new
/// `media` (with their relationships and content types), copying every other
/// entry without recompressing it, and replaces the file atomically.
fn write_package(
    path: &Path,
    main: &str,
    document: &[u8],
    media: &[Media],
    pictures: &Pictures,
) -> Result<(), String> {
    let source = open_file(path)?;
    let mut archive = ZipArchive::new(source).map_err(|e| e.to_string())?;
    let rels = super::package::rels_part(main);
    let parent = path.parent().ok_or("the document has no parent folder")?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    let read_text = |archive: &mut ZipArchive<File>, i: usize| -> Result<String, String> {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let mut text = String::new();
        super::xml::Bounded::new(entry, super::package::MAX_AUX_BYTES)
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Ok(text)
    };
    {
        let mut writer = ZipWriter::new(tmp.as_file_mut());
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut wrote_rels = false;
        for i in 0..archive.len() {
            let (name, time) = {
                let entry = archive.by_index_raw(i).map_err(|e| e.to_string())?;
                (
                    String::from_utf8_lossy(entry.name_raw()).into_owned(),
                    entry.last_modified(),
                )
            };
            let options = match time {
                Some(time) => deflated.last_modified_time(time),
                None => deflated,
            };
            let replacement = if name == main {
                Some(document.to_vec())
            } else if !media.is_empty() && name == rels {
                wrote_rels = true;
                Some(add_relationships(Some(&read_text(&mut archive, i)?), media)?.into_bytes())
            } else if !media.is_empty() && name == "[Content_Types].xml" {
                Some(add_content_types(&read_text(&mut archive, i)?, media)?.into_bytes())
            } else {
                None
            };
            match replacement {
                Some(bytes) => {
                    writer
                        .start_file(name.as_str(), options)
                        .map_err(|e| e.to_string())?;
                    writer.write_all(&bytes).map_err(|e| e.to_string())?;
                }
                None => {
                    let entry = archive.by_index_raw(i).map_err(|e| e.to_string())?;
                    writer.raw_copy_file(entry).map_err(|e| e.to_string())?;
                }
            }
        }
        if !media.is_empty() && !wrote_rels {
            writer
                .start_file(rels.as_str(), deflated)
                .map_err(|e| e.to_string())?;
            writer
                .write_all(add_relationships(None, media)?.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        // Pictures are already compressed: stored as they are.
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for m in media {
            let pic = pictures
                .get(&m.staged)
                .ok_or("a picture added to the document is no longer available")?;
            let mut file = File::open(&pic.path).map_err(|e| e.to_string())?;
            writer
                .start_file(m.part.as_str(), stored)
                .map_err(|e| e.to_string())?;
            std::io::copy(&mut file, &mut writer).map_err(|e| e.to_string())?;
        }
        writer.finish().map_err(|e| e.to_string())?;
    }
    tmp.as_file_mut().sync_all().map_err(|e| e.to_string())?;
    let permissions = std::fs::metadata(path).map(|m| m.permissions()).ok();
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    if let Some(permissions) = permissions {
        let _ = std::fs::set_permissions(path, permissions);
    }
    Ok(())
}

fn stamp(file: &File) -> Result<(u64, u64), String> {
    let meta = file.metadata().map_err(|e| e.to_string())?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Ok((mtime, meta.len()))
}

pub(crate) fn save_path(
    path: &Path,
    expected: &Expected,
    doc: &SaveDoc,
    pictures: &Pictures,
    force: bool,
) -> Result<DocxSave, String> {
    let file = open_file(path)?;
    let (mtime, size) = stamp(&file)?;
    let mut pkg = Package::open(file)?;
    let parts = read_parts(&mut pkg)?.map_err(|_| "not a Word document".to_string())?;
    let bytes = pkg.read_bytes(&parts.main, MAX_DOCUMENT_BYTES)?;
    if format!("{:016x}", digest(&bytes)) != expected.hash {
        return Ok(DocxSave::Conflict { overwrite: false });
    }
    if !force && (mtime != expected.mtime || size != expected.size) {
        return Ok(DocxSave::Conflict { overwrite: true });
    }
    let entries = pkg.names();
    let rewritten = rewrite(&bytes, &parts, doc, pictures, &entries)?;
    drop(pkg);
    write_package(
        path,
        &parts.main,
        &rewritten.document,
        &rewritten.media,
        pictures,
    )?;
    Ok(DocxSave::Saved {
        open: Box::new(open_path(path)?),
    })
}
