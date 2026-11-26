//! WordprocessingML elements to the model. Pure: it sees one body element at
//! a time plus the resolved styles, numbering and relationships, and keeps
//! only running state (open fields, note marks, the size budget) between
//! elements.
//!
//! In the body pass (`editing`), every paragraph, table, cell and wrapper
//! that sits directly in the body or in a cell of a body-level table gets a
//! `src` (its offset), and `paragraph_editable` decides whether the editor
//! may rewrite it. Everything the editor cannot represent exactly is locked:
//! it can be moved or deleted as a whole but is otherwise saved verbatim.

use std::collections::{BTreeSet, HashMap};

use super::model::{
    marks, Block, Cell, Group, Image, Inline, Link, Note, Page, Paragraph, Row, Run, Table,
};
use super::package::Rels;
use super::styles::{
    bullet, draws_border, format_number, hex_color, twips, Numbering, ParaProps, RunProps, Styles,
};
use super::xml::{El, Node};

/// Inline items across the document; past this the rest is cut off.
pub(crate) const MAX_INLINES: usize = 400_000;
/// Characters of text across the document.
pub(crate) const MAX_TEXT: usize = 16 * 1024 * 1024;
/// Text kept from a text box or equation shown as a chip.
const MAX_CHIP_TEXT: usize = 2_000;
/// Link ids for content outside `document.xml` (notes), which is never
/// edited, start here so they cannot collide with offsets.
const FOREIGN_LINK_BASE: u32 = 0x8000_0000;

const EMU_PER_PT: f32 = 12_700.0;

/// Image formats a webview can draw, by part name.
pub(crate) fn image_mime(part: &str) -> Option<&'static str> {
    let ext = part.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "tif" | "tiff" => "image/tiff",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

fn safe_link(target: &str) -> bool {
    let lower = target.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// Where a block sits, which decides whether it gets an editing identity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Place {
    Body,
    /// Directly in a cell of an editable body-level table.
    Cell,
    /// Anywhere else (wrappers, nested or locked tables, notes).
    Nested,
}

/// Run children the editor reproduces from the model.
const TEXT_RUN_KIDS: [&str; 8] = [
    "rPr",
    "t",
    "tab",
    "br",
    "cr",
    "noBreakHyphen",
    "lastRenderedPageBreak",
    "softHyphen",
];
/// Run children kept verbatim as a single atomic inline.
const RAW_RUN_KIDS: [&str; 5] = [
    "drawing",
    "pict",
    "object",
    "footnoteReference",
    "endnoteReference",
];
/// Revision and formatting-change markup anywhere in properties.
const REVISIONS: [&str; 8] = [
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "rPrChange",
    "pPrChange",
    "numberingChange",
    "sectPrChange",
];

fn has_revision(el: &El) -> bool {
    el.descendants()
        .iter()
        .any(|d| REVISIONS.contains(&&*d.name))
}

/// What kind of run this is for the editor, `None` when it cannot be edited.
#[derive(PartialEq, Eq, Debug)]
pub(crate) enum RunKind {
    Text,
    Raw,
}

pub(crate) fn run_kind(r: &El) -> Option<RunKind> {
    let mut raw = 0;
    let mut text = 0;
    for kid in r.children() {
        let name = &*kid.name;
        match name {
            "rPr" => {
                let props = RunProps::parse(kid);
                if props.hidden == Some(true) || has_revision(kid) {
                    return None;
                }
            }
            "lastRenderedPageBreak" => {}
            // Soft hyphens are invisible in the model; rewriting the run would drop them.
            "softHyphen" => return None,
            "br" => {
                if kid.attr("clear").is_some()
                    || !matches!(kid.attr("type"), None | Some("page" | "textWrapping"))
                {
                    return None;
                }
                text += 1;
            }
            _ if TEXT_RUN_KIDS.contains(&name) => text += 1,
            _ if RAW_RUN_KIDS.contains(&name) => raw += 1,
            _ => return None,
        }
    }
    match (text, raw) {
        (_, 0) => Some(RunKind::Text),
        (0, 1) => Some(RunKind::Raw),
        _ => None,
    }
}

/// Whether the editor can rewrite this paragraph without losing anything it
/// does not model: plain and raw runs, hyperlinks around runs, bookmarks.
/// Fields, content controls, tracked changes, comments, equations and hidden
/// text lock it.
pub(crate) fn paragraph_editable(p: &El) -> bool {
    p.children().all(|kid| match &*kid.name {
        "pPr" => !has_revision(kid) && kid.child("sectPr").is_none_or(|s| !has_revision(s)),
        "r" => run_kind(kid).is_some(),
        "hyperlink" => kid
            .children()
            .all(|r| &*r.name == "r" && run_kind(r).is_some()),
        "bookmarkStart" | "bookmarkEnd" | "proofErr" => true,
        _ => false,
    })
}

/// Whether a body-level table's rows and cells are plain enough to edit in
/// place (no wrappers between table, rows and cells).
fn table_structure_editable(tbl: &El) -> bool {
    !has_revision(tbl)
        && tbl.children().all(|kid| match &*kid.name {
            "tblPr" | "tblGrid" | "bookmarkStart" | "bookmarkEnd" => true,
            "tr" => kid.children().all(|c| {
                matches!(
                    &*c.name,
                    "trPr" | "tblPrEx" | "tc" | "bookmarkStart" | "bookmarkEnd"
                )
            }),
            _ => false,
        })
}

#[derive(Clone, Default)]
struct Ctx {
    /// The paragraph style's run properties (hidden text detection).
    base: RunProps,
    marks: u16,
    link: Option<u32>,
    note_mark: Option<String>,
}

pub(crate) struct Converter<'a> {
    styles: &'a Styles,
    numbering: &'a Numbering,
    rels: &'a Rels,
    pub page: Page,
    /// Assign editing identities (the body of `document.xml`).
    pub editing: bool,
    links: Vec<Link>,
    link_seen: HashMap<u32, ()>,
    foreign_links: u32,
    /// One entry per open complex field: `true` while in its instruction.
    fields: Vec<bool>,
    /// `(note id, endnote, mark)` in reference order.
    note_refs: Vec<(String, bool, String)>,
    footnotes: u32,
    endnotes: u32,
    inlines: usize,
    text: usize,
    /// `rPr` of the previous run, so only runs that differ in nothing merge.
    last_rpr: Option<Option<El>>,
    merge_ok: bool,
    /// Set while converting a paragraph whose content did not map exactly.
    lock: bool,
    pub used_styles: BTreeSet<String>,
    pub truncated: bool,
}

impl<'a> Converter<'a> {
    pub fn new(styles: &'a Styles, numbering: &'a Numbering, rels: &'a Rels) -> Self {
        Self {
            styles,
            numbering,
            rels,
            page: Page::default(),
            editing: true,
            links: Vec::new(),
            link_seen: HashMap::new(),
            foreign_links: 0,
            fields: Vec::new(),
            note_refs: Vec::new(),
            footnotes: 0,
            endnotes: 0,
            inlines: 0,
            text: 0,
            last_rpr: None,
            merge_ok: false,
            lock: false,
            used_styles: BTreeSet::new(),
            truncated: false,
        }
    }

    pub fn into_links(self) -> Vec<Link> {
        self.links
    }

    pub fn note_refs(&self) -> &[(String, bool, String)] {
        &self.note_refs
    }

    fn spend(&mut self, chars: usize) -> bool {
        if self.truncated {
            return false;
        }
        self.inlines += 1;
        self.text += chars;
        if self.inlines > MAX_INLINES || self.text > MAX_TEXT {
            self.truncated = true;
            return false;
        }
        true
    }

    fn src_of(&self, el: &El, place: Place) -> Option<u32> {
        (self.editing && place != Place::Nested).then_some(el.span.start)
    }

    /// Converts one block-level element.
    pub fn block(&mut self, el: &El, place: Place, out: &mut Vec<Block>) {
        if self.truncated {
            return;
        }
        match &*el.name {
            "p" => out.push(Block::Paragraph(self.paragraph(el, place, None))),
            "tbl" => out.push(Block::Table(self.table(el, place))),
            "sdt" | "customXml" | "ins" | "moveTo" | "AlternateContent" => {
                let content = match &*el.name {
                    "sdt" => el.child("sdtContent"),
                    "AlternateContent" => alternate(el),
                    _ => Some(el),
                };
                let mut blocks = Vec::new();
                if let Some(content) = content {
                    for child in content.children() {
                        self.block(child, Place::Nested, &mut blocks);
                    }
                }
                match self.src_of(el, place) {
                    Some(src) => out.push(Block::Group(Group {
                        src: Some(src),
                        blocks,
                    })),
                    None => out.extend(blocks),
                }
            }
            "sectPr" => self.section(el),
            _ => {}
        }
    }

    fn section(&mut self, sect: &El) {
        let width = sect
            .child("pgSz")
            .and_then(|s| s.attr("w"))
            .and_then(twips)
            .filter(|w| (72.0..=2000.0).contains(w));
        let margins = sect.child("pgMar");
        let margin = |name: &str| {
            margins
                .and_then(|m| m.attr(name))
                .and_then(twips)
                .filter(|m| (0.0..=600.0).contains(m))
        };
        let mut page = self.page;
        if let Some(width) = width {
            page.width = width;
        }
        if let Some(left) = margin("left").or(margin("start")) {
            page.margin_left = left;
        }
        if let Some(right) = margin("right").or(margin("end")) {
            page.margin_right = right;
        }
        if page.margin_left + page.margin_right < page.width - 72.0 {
            self.page = page;
        }
    }

    /// The paragraph style a paragraph uses (its own if it names a known one).
    pub fn style_of(&self, direct: &ParaProps) -> String {
        direct
            .style
            .clone()
            .filter(|id| self.styles.is_paragraph_style(id))
            .unwrap_or_else(|| self.styles.default_id())
    }

    pub fn paragraph(&mut self, p: &El, place: Place, note_mark: Option<&str>) -> Paragraph {
        let direct = p.child("pPr").map(ParaProps::parse).unwrap_or_default();
        let style_id = self.style_of(&direct);
        let style = self.styles.para_style(Some(&style_id));
        self.used_styles.insert(style_id.clone());

        let mut merged = style.para.clone();
        merged.over(&direct);
        let num = merged
            .list()
            .flatten()
            .filter(|n| self.numbering.has(&n.id));

        let ctx = Ctx {
            base: style.run.clone(),
            note_mark: note_mark.map(str::to_string),
            ..Default::default()
        };
        let src = self.src_of(p, place);
        self.lock = src.is_some() && !paragraph_editable(p);
        self.last_rpr = None;
        let mut inlines = Vec::new();
        self.inlines(p, &ctx, &mut inlines);

        Paragraph {
            src,
            locked: src.is_some() && self.lock,
            style: style_id,
            num,
            look: direct.look(),
            inlines,
        }
    }

    fn inlines(&mut self, parent: &El, ctx: &Ctx, out: &mut Vec<Inline>) {
        for child in parent.children() {
            if self.truncated {
                return;
            }
            match &*child.name {
                "r" => self.run(child, ctx, out),
                "hyperlink" => {
                    let link = self.link(child);
                    let ctx = Ctx {
                        link: Some(link),
                        ..ctx.clone()
                    };
                    self.inlines(child, &ctx, out);
                }
                "ins" | "moveTo" => {
                    let ctx = Ctx {
                        marks: ctx.marks | marks::INSERTED,
                        ..ctx.clone()
                    };
                    self.inlines(child, &ctx, out);
                }
                "del" | "moveFrom" => {
                    let ctx = Ctx {
                        marks: ctx.marks | marks::DELETED,
                        ..ctx.clone()
                    };
                    self.inlines(child, &ctx, out);
                }
                "smartTag" | "customXml" | "bdo" | "dir" | "fldSimple" => {
                    self.inlines(child, ctx, out)
                }
                "sdt" => {
                    if let Some(content) = child.child("sdtContent") {
                        self.inlines(content, ctx, out);
                    }
                }
                "AlternateContent" => {
                    if let Some(branch) = alternate(child) {
                        self.inlines(branch, ctx, out);
                    }
                }
                "oMath" | "oMathPara" => {
                    self.chip("Equation", collect_text(child), None, out);
                }
                _ => {}
            }
        }
    }

    fn link(&mut self, hyperlink: &El) -> u32 {
        let id = if self.editing {
            hyperlink.span.start
        } else {
            self.foreign_links += 1;
            FOREIGN_LINK_BASE + self.foreign_links
        };
        if self.link_seen.insert(id, ()).is_none() {
            let href = hyperlink
                .attr("id")
                .and_then(|rid| self.rels.get(rid))
                .filter(|rel| rel.external && safe_link(&rel.target))
                .map(|rel| rel.target.clone());
            self.links.push(Link { id, href });
        }
        id
    }

    fn run(&mut self, r: &El, ctx: &Ctx, out: &mut Vec<Inline>) {
        let rpr = r.child("rPr");
        let direct = rpr.map(RunProps::parse).unwrap_or_default();
        let mut over = RunProps::default();
        if let Some(id) = &direct.style {
            over.over(&self.styles.char_style(id));
        }
        over.over(&direct);
        let mut effective = ctx.base.clone();
        effective.over(&over);
        if effective.hidden == Some(true) {
            return;
        }
        let (on, off) = over.toggles();
        let template = Run {
            text: String::new(),
            on: on | ctx.marks,
            off: off & !(on | ctx.marks),
            size: over.size,
            color: over.color.clone().flatten(),
            highlight: over.highlight.clone().flatten(),
            font: over.font.clone(),
            link: ctx.link,
            src: self.editing.then_some(r.span.start),
        };
        let this_rpr = rpr.cloned();
        self.merge_ok = match &self.last_rpr {
            Some(prev) => match (prev, &this_rpr) {
                (None, None) => true,
                (Some(a), Some(b)) => a.same_content(b),
                _ => false,
            },
            None => false,
        };
        let raw = self.editing && run_kind(r) == Some(RunKind::Raw);
        let before = out.len();
        for child in r.children() {
            self.run_child(child, &template, raw.then_some(r.span.start), ctx, out);
        }
        if raw && out.len() != before + 1 {
            self.lock = true;
        }
        self.last_rpr = Some(this_rpr);
    }

    fn run_child(
        &mut self,
        child: &El,
        template: &Run,
        raw: Option<u32>,
        ctx: &Ctx,
        out: &mut Vec<Inline>,
    ) {
        if self.truncated {
            return;
        }
        match &*child.name {
            "t" | "delText" => self.text(&child.text(), template, out),
            "tab" | "ptab" => self.push(Inline::Tab, out),
            "br" => {
                let page = child.attr("type") == Some("page");
                self.push(Inline::Break { page }, out);
            }
            "cr" => self.push(Inline::Break { page: false }, out),
            "noBreakHyphen" => self.text("\u{2011}", template, out),
            "sym" => {
                let ch = child
                    .attr("char")
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .and_then(char::from_u32);
                if let Some(ch) = ch {
                    let text = if ('\u{F000}'..='\u{F0FF}').contains(&ch) {
                        bullet(ch.encode_utf8(&mut [0; 4]))
                    } else {
                        ch.to_string()
                    };
                    self.text(&text, template, out);
                }
            }
            "fldChar" => match child.attr("fldCharType") {
                Some("begin") => {
                    if self.fields.len() < 64 {
                        self.fields.push(true);
                    }
                }
                Some("separate") => {
                    if let Some(last) = self.fields.last_mut() {
                        *last = false;
                    }
                }
                Some("end") => {
                    self.fields.pop();
                }
                _ => {}
            },
            "drawing" => {
                if !self.in_instruction() {
                    self.drawing(child, raw, out);
                }
            }
            "pict" | "object" => {
                if !self.in_instruction() {
                    self.vml(child, raw, out);
                }
            }
            "footnoteReference" | "endnoteReference" => {
                let endnote = &*child.name == "endnoteReference";
                if let Some(id) = child.attr("id") {
                    let mark = if endnote {
                        self.endnotes += 1;
                        format_number(self.endnotes, "lowerRoman")
                    } else {
                        self.footnotes += 1;
                        self.footnotes.to_string()
                    };
                    self.note_refs.push((id.to_string(), endnote, mark.clone()));
                    self.push(Inline::NoteRef { mark, src: raw }, out);
                }
            }
            "footnoteRef" | "endnoteRef" => {
                if let Some(mark) = &ctx.note_mark {
                    let mut run = template.clone();
                    run.on |= marks::SUPERSCRIPT;
                    let mark = mark.clone();
                    self.text(&mark, &run, out);
                }
            }
            "AlternateContent" => {
                if let Some(branch) = alternate(child) {
                    for inner in branch.children() {
                        self.run_child(inner, template, raw, ctx, out);
                    }
                }
            }
            _ => {}
        }
    }

    fn in_instruction(&self) -> bool {
        self.fields.iter().any(|&instr| instr)
    }

    fn push(&mut self, inline: Inline, out: &mut Vec<Inline>) {
        if !self.in_instruction() && self.spend(0) {
            out.push(inline);
        }
    }

    fn text(&mut self, text: &str, template: &Run, out: &mut Vec<Inline>) {
        if text.is_empty() || self.in_instruction() {
            return;
        }
        if let Some(Inline::Text(last)) = out.last_mut() {
            let same_run = last.src == template.src && last.same_format(template);
            if same_run || (self.merge_ok && last.same_format(template)) {
                self.text += text.len();
                if self.text > MAX_TEXT {
                    self.truncated = true;
                    return;
                }
                last.text.push_str(text);
                return;
            }
        }
        if !self.spend(text.len()) {
            return;
        }
        let mut run = template.clone();
        run.text = text.to_string();
        out.push(Inline::Text(run));
    }

    fn chip(&mut self, label: &str, text: String, src: Option<u32>, out: &mut Vec<Inline>) {
        if self.in_instruction() || !self.spend(text.len()) {
            return;
        }
        out.push(Inline::Opaque {
            label: label.into(),
            text,
            src,
        });
    }

    fn image(
        &mut self,
        id: Option<&str>,
        size: Option<(f32, f32)>,
        alt: String,
        src: Option<u32>,
        out: &mut Vec<Inline>,
    ) {
        let Some(rel) = id.and_then(|id| self.rels.get(id)) else {
            return self.chip("Image", alt, src, out);
        };
        if rel.external {
            // Linked pictures are never fetched.
            return self.chip("Linked image", alt, src, out);
        }
        if image_mime(&rel.target).is_none() {
            return self.chip("Image", alt, src, out);
        }
        let (width, height) = size.unwrap_or((96.0, 96.0));
        let part = rel.target.clone();
        if self.spend(part.len()) {
            out.push(Inline::Image(Image {
                part,
                width: width.clamp(1.0, 2000.0),
                height: height.clamp(1.0, 4000.0),
                alt,
                src,
            }));
        }
    }

    fn drawing(&mut self, drawing: &El, src: Option<u32>, out: &mut Vec<Inline>) {
        let Some(frame) = drawing.child("inline").or(drawing.child("anchor")) else {
            return;
        };
        let size = frame.child("extent").and_then(|e| {
            let cx = e.attr("cx")?.parse::<f32>().ok()?;
            let cy = e.attr("cy")?.parse::<f32>().ok()?;
            (cx > 0.0 && cy > 0.0).then(|| (cx / EMU_PER_PT, cy / EMU_PER_PT))
        });
        let alt = frame
            .child("docPr")
            .and_then(|d| {
                d.attr("descr")
                    .filter(|s| !s.is_empty())
                    .or(d.attr("title"))
            })
            .unwrap_or("")
            .chars()
            .take(500)
            .collect::<String>();
        if let Some(blip) = frame.find("blip") {
            if let Some(embed) = blip.attr("embed") {
                return self.image(Some(embed), size, alt, src, out);
            }
            if blip.attr("link").is_some() {
                return self.chip("Linked image", alt, src, out);
            }
        }
        if let Some(text_box) = frame.find("txbxContent") {
            let text = collect_text(text_box);
            if !text.is_empty() || src.is_some() {
                self.chip("Text box", text, src, out);
            }
            return;
        }
        if frame.find("chart").is_some() {
            return self.chip("Chart", alt, src, out);
        }
        if frame.find("relIds").is_some() {
            return self.chip("Diagram", collect_text(frame), src, out);
        }
        // A plain shape shows nothing, but in an editable paragraph it still
        // needs a handle so it is kept where it is.
        if src.is_some() {
            self.chip("Shape", alt, src, out);
        }
    }

    /// Legacy VML pictures and embedded-object previews.
    fn vml(&mut self, pict: &El, src: Option<u32>, out: &mut Vec<Inline>) {
        if let Some(data) = pict.find("imagedata") {
            let size = pict
                .find("shape")
                .and_then(|s| s.attr("style"))
                .and_then(vml_size);
            let alt = data.attr("title").unwrap_or("").chars().take(500).collect();
            return self.image(data.attr("id"), size, alt, src, out);
        }
        if let Some(text_box) = pict.find("txbxContent") {
            let text = collect_text(text_box);
            if !text.is_empty() || src.is_some() {
                self.chip("Text box", text, src, out);
            }
            return;
        }
        if &*pict.name == "object" || src.is_some() {
            self.chip("Embedded object", String::new(), src, out);
        }
    }

    fn table(&mut self, tbl: &El, place: Place) -> Table {
        let src = self.src_of(tbl, place);
        let editable = src.is_some() && place == Place::Body && table_structure_editable(tbl);
        let cell_place = if editable { Place::Cell } else { Place::Nested };
        let props = tbl.child("tblPr");
        let bordered = props
            .and_then(|p| p.child("tblBorders"))
            .map(draws_border)
            .or_else(|| {
                props
                    .and_then(|p| p.val("tblStyle"))
                    .and_then(|id| self.styles.table_bordered(id))
            })
            .unwrap_or(false);
        let col_widths = tbl
            .child("tblGrid")
            .map(|g| {
                g.children()
                    .filter(|c| &*c.name == "gridCol")
                    .map(|c| {
                        c.attr("w")
                            .and_then(twips)
                            .unwrap_or(0.0)
                            .clamp(0.0, 2000.0)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut rows_el = Vec::new();
        collect_named(tbl, "tr", &mut rows_el);
        let mut table = Table {
            src,
            locked: src.is_some() && !editable,
            col_widths,
            bordered,
            rows: Vec::with_capacity(rows_el.len()),
        };
        // Grid column -> (row, cell) of the vertical merge that covers it.
        let mut origin: Vec<Option<(usize, usize)>> = Vec::new();
        for tr in rows_el {
            if self.truncated {
                break;
            }
            let row_index = table.rows.len();
            let tr_pr = tr.child("trPr");
            let mut row = Row {
                header: tr_pr.and_then(|p| p.child("tblHeader")).is_some(),
                cells: Vec::new(),
            };
            let mut col = tr_pr
                .and_then(|p| p.val("gridBefore"))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(0)
                .min(64);
            let mut cells = Vec::new();
            collect_named(tr, "tc", &mut cells);
            for tc in cells {
                let tc_pr = tc.child("tcPr");
                let span = tc_pr
                    .and_then(|p| p.val("gridSpan"))
                    .and_then(|v| v.parse::<u16>().ok())
                    .unwrap_or(1)
                    .clamp(1, 64);
                let merge = tc_pr.and_then(|p| p.child("vMerge"));
                let restart = merge.is_some_and(|m| m.attr("val") == Some("restart"));
                let cont = merge.is_some() && !restart;
                if origin.len() < col + span as usize {
                    origin.resize(col + span as usize, None);
                }
                if cont {
                    if let Some((r, c)) = origin[col] {
                        if let Some(cell) =
                            table.rows.get_mut(r).and_then(|row| row.cells.get_mut(c))
                        {
                            cell.row_span = cell.row_span.saturating_add(1);
                            col += span as usize;
                            continue;
                        }
                    }
                }
                let mut blocks = Vec::new();
                for child in tc.children() {
                    self.block(child, cell_place, &mut blocks);
                }
                let cell_index = row.cells.len();
                row.cells.push(Cell {
                    src: editable.then_some(tc.span.start),
                    col_span: span,
                    row_span: 1,
                    shade: tc_pr
                        .and_then(|p| p.child("shd"))
                        .and_then(|s| s.attr("fill"))
                        .and_then(hex_color),
                    blocks,
                });
                let covered = restart.then_some((row_index, cell_index));
                for slot in &mut origin[col..col + span as usize] {
                    *slot = covered;
                }
                col += span as usize;
            }
            table.rows.push(row);
        }
        table
    }

    /// Converts the bodies of the notes referenced so far, in reference order.
    pub fn notes(&mut self, footnotes: &[El], endnotes: &[El]) -> Vec<Note> {
        self.editing = false;
        let index = |els: &'_ [El]| -> HashMap<String, usize> {
            els.iter()
                .enumerate()
                .filter(|(_, el)| {
                    !matches!(
                        el.attr("type"),
                        Some("separator" | "continuationSeparator" | "continuationNotice")
                    )
                })
                .filter_map(|(i, el)| Some((el.attr("id")?.to_string(), i)))
                .collect()
        };
        let foot = index(footnotes);
        let end = index(endnotes);
        let refs = self.note_refs.clone();
        let mut notes = Vec::new();
        for (id, endnote, mark) in refs {
            let (els, map) = if endnote {
                (endnotes, &end)
            } else {
                (footnotes, &foot)
            };
            let Some(&i) = map.get(&id) else { continue };
            let mut blocks = Vec::new();
            self.fields.clear();
            for child in els[i].children() {
                match &*child.name {
                    "p" => blocks.push(Block::Paragraph(self.paragraph(
                        child,
                        Place::Nested,
                        Some(&mark),
                    ))),
                    _ => self.block(child, Place::Nested, &mut blocks),
                }
            }
            notes.push(Note {
                mark,
                endnote,
                blocks,
            });
        }
        notes
    }
}

/// The branch of `mc:AlternateContent` to read: the first choice (the modern
/// markup the converter understands), else the fallback.
fn alternate(el: &El) -> Option<&El> {
    el.child("Choice").or(el.child("Fallback"))
}

/// Elements named `name` among the children, looking through the content
/// control and custom XML wrappers Word puts around rows and cells.
fn collect_named<'e>(parent: &'e El, name: &str, out: &mut Vec<&'e El>) {
    for child in parent.children() {
        if &*child.name == name {
            out.push(child);
        } else if matches!(&*child.name, "sdt" | "sdtContent" | "customXml") {
            collect_named(child, name, out);
        }
    }
}

/// Plain text below `el`, a space between paragraphs, capped for a chip.
fn collect_text(el: &El) -> String {
    fn walk(el: &El, out: &mut String) {
        for node in &el.kids {
            if out.len() >= MAX_CHIP_TEXT {
                return;
            }
            if let Node::El(child) = node {
                match &*child.name {
                    "t" => out.push_str(&child.text()),
                    "instrText" | "delText" => {}
                    "p" => {
                        if !out.is_empty() && !out.ends_with(' ') {
                            out.push(' ');
                        }
                        walk(child, out);
                    }
                    _ => walk(child, out),
                }
            }
        }
    }
    let mut out = String::new();
    walk(el, &mut out);
    let mut out = out.trim().to_string();
    if out.len() > MAX_CHIP_TEXT {
        let mut end = MAX_CHIP_TEXT;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    out
}

/// Width and height from a VML `style` (`width:120pt;height:3in`).
fn vml_size(style: &str) -> Option<(f32, f32)> {
    let mut width = None;
    let mut height = None;
    for decl in style.split(';') {
        let Some((key, value)) = decl.split_once(':') else {
            continue;
        };
        let value = value.trim();
        let (num, unit) = value.split_at(
            value
                .find(|c: char| c.is_ascii_alphabetic())
                .unwrap_or(value.len()),
        );
        let Ok(num) = num.trim().parse::<f32>() else {
            continue;
        };
        let pt = match unit {
            "pt" | "" => num,
            "in" => num * 72.0,
            "cm" => num * 72.0 / 2.54,
            "mm" => num * 72.0 / 25.4,
            "px" => num * 0.75,
            _ => continue,
        };
        match key.trim() {
            "width" => width = Some(pt),
            "height" => height = Some(pt),
            _ => {}
        }
    }
    Some((width?, height?))
}

#[cfg(test)]
mod tests {
    use super::super::xml::children_of_root;
    use super::*;

    fn p(xml: &str) -> El {
        children_of_root(format!("<w:root>{xml}</w:root>").as_bytes())
            .unwrap()
            .remove(0)
    }

    #[test]
    fn reads_vml_sizes_and_image_types() {
        assert_eq!(
            vml_size("position:absolute;width:72pt;height:1in"),
            Some((72.0, 72.0))
        );
        assert_eq!(vml_size("width:10px"), None);
        assert_eq!(image_mime("word/media/a.PNG"), Some("image/png"));
        assert_eq!(image_mime("word/media/a.emf"), None);
        assert!(safe_link("https://x.dev") && safe_link("mailto:a@b.c"));
        assert!(!safe_link("javascript:alert(1)") && !safe_link("file:///etc/passwd"));
    }

    #[test]
    fn decides_which_paragraphs_the_editor_may_rewrite() {
        let editable = [
            "<w:p><w:pPr><w:jc w:val='center'/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>a</w:t><w:tab/><w:br/></w:r></w:p>",
            "<w:p><w:bookmarkStart w:id='0' w:name='_Toc1'/><w:hyperlink r:id='rId1'><w:r><w:t>x</w:t></w:r></w:hyperlink><w:bookmarkEnd w:id='0'/></w:p>",
            "<w:p><w:r><w:drawing><wp:inline/></w:drawing></w:r><w:r><w:footnoteReference w:id='2'/></w:r></w:p>",
            "<w:p/>",
        ];
        for xml in editable {
            assert!(paragraph_editable(&p(xml)), "{xml}");
        }
        let locked = [
            // A field, a content control, a tracked change, a comment, an equation.
            "<w:p><w:r><w:fldChar w:fldCharType='begin'/></w:r></w:p>",
            "<w:p><w:sdt><w:sdtContent><w:r><w:t>a</w:t></w:r></w:sdtContent></w:sdt></w:p>",
            "<w:p><w:ins w:id='1'><w:r><w:t>a</w:t></w:r></w:ins></w:p>",
            "<w:p><w:commentRangeStart w:id='1'/><w:r><w:t>a</w:t></w:r></w:p>",
            "<w:p><m:oMath/></w:p>",
            // Hidden text, mixed text and picture, a column break, a property change.
            "<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>a</w:t></w:r></w:p>",
            "<w:p><w:r><w:t>a</w:t><w:drawing/></w:r></w:p>",
            "<w:p><w:r><w:br w:type='column'/></w:r></w:p>",
            "<w:p><w:pPr><w:pPrChange w:id='1'/></w:pPr></w:p>",
            "<w:p><w:r><w:sym w:char='F0E0'/></w:r></w:p>",
        ];
        for xml in locked {
            assert!(!paragraph_editable(&p(xml)), "{xml}");
        }
    }
}
